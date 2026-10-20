mod autostart;
mod backend;
mod markdown;
mod observer_view;
mod ui;

use backend::*;
use dioxus::desktop::trayicon::{init_tray_icon, menu::{Menu, MenuItem}, MouseButton, MouseButtonState, TrayIconEvent};
use dioxus::desktop::{use_tray_icon_event_handler, use_tray_menu_event_handler, use_window, use_wry_event_handler, WindowCloseBehaviour};
use dioxus::prelude::*;
use pp_core::model::Clock as _;
use pp_core::runner::ComposeOutcome;
use pp_daemon::clock::SystemClock;
use pp_daemon::service::{ArmRequest, ArmTarget, Handle};
use std::time::Duration;
use ui::{Pane, Rail, View};

const POLL_HOSTED: Duration = Duration::from_secs(3);
const POLL_MIRROR: Duration = Duration::from_secs(10);

async fn show_hosted(
    room_id: &str,
    mut pane: Signal<Pane>,
    mut observer: Signal<Option<observer_view::ObserverView>>,
    mut handle: Signal<Option<Handle>>,
) {
    let h = match ensure_service(room_id).await {
        Ok(h) => h,
        Err(e) => return pane.set(Pane::Failed(e)),
    };
    handle.set(Some(h.clone()));
    let mut tail = HostedTail::new(room_id);
    if let Err(e) = tail.advance().await {
        return pane.set(Pane::Failed(e));
    }
    pane.set(Pane::Ready { lines: tail.lines.clone(), omitted: None });
    let mut rx = h.status.clone();
    observer.set(Some(observer_view::from_status(&rx.borrow_and_update())));
    loop {
        tokio::select! {
            _ = tokio::time::sleep(POLL_HOSTED) => {
                // a transient read failure keeps the last good transcript on screen
                if let Ok(true) = tail.advance().await {
                    pane.set(Pane::Ready { lines: tail.lines.clone(), omitted: None });
                }
            }
            changed = rx.changed() => {
                if changed.is_err() { break; }
                observer.set(Some(observer_view::from_status(&rx.borrow_and_update())));
            }
        }
    }
}

async fn show_mirror(key: &str, mut pane: Signal<Pane>) {
    let mut last: Option<(Vec<pp_contracts::Line>, Option<u64>)> = None;
    loop {
        match load_mirror(key).await {
            Ok(cur) => {
                if last.as_ref() != Some(&cur) {
                    pane.set(Pane::Ready { lines: cur.0.clone(), omitted: cur.1 });
                    last = Some(cur);
                }
            }
            Err(e) if last.is_none() => return pane.set(Pane::Failed(e)),
            Err(_) => {}
        }
        tokio::time::sleep(POLL_MIRROR).await;
    }
}

#[component]
fn App() -> Element {
    let mut selected = use_signal(|| None::<String>);
    let catalog = use_resource(|| async {
        let c = load_catalog().await;
        // observation must outlive selection: re-attach to every room armed before the last exit
        if c.is_ok() {
            resume_armed().await;
        }
        c
    });
    let mut pane = use_signal(|| Pane::Idle);
    let mut observer = use_signal(|| None::<observer_view::ObserverView>);
    let mut handle = use_signal(|| None::<Handle>);
    let mut draft = use_signal(String::new);
    let mut notice = use_signal(|| None::<String>);
    // (text, client id) of a send whose reply was lost: retrying the same text reuses the id (idempotent).
    let mut pending_send = use_signal(|| None::<(String, String)>);

    use_resource(move || async move {
        observer.set(None);
        handle.set(None);
        notice.set(None);
        match selected() {
            None => pane.set(Pane::Idle),
            Some(key) => {
                pane.set(Pane::Loading);
                if let Some(room) = key.strip_prefix("hosted:") {
                    show_hosted(room, pane, observer, handle).await;
                } else if let Some(k) = key.strip_prefix("mirror:") {
                    show_mirror(k, pane).await;
                }
            }
        }
    });

    let rail = match &*catalog.read_unchecked() {
        None => Rail::Starting,
        Some(Err(e)) => Rail::Failed(e.clone()),
        Some(Ok(c)) => Rail::Ready(c.groups.clone()),
    };
    let members = match (selected(), &*catalog.read_unchecked()) {
        (Some(k), Some(Ok(c))) => k.strip_prefix("hosted:").and_then(|r| c.members.get(r)).cloned().unwrap_or_default(),
        _ => vec![],
    };

    // Tray: closing the window only hides it, so the app and its observers keep running.
    let window = use_window();
    let show_id = use_hook(|| {
        let show = MenuItem::new("Show Patch Parliament", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        let _ = menu.append_items(&[&show, &quit]);
        let ids = (show.id().clone(), quit.id().clone());
        init_tray_icon(menu, None);
        ids
    });
    {
        let window = window.clone();
        let (show_id, quit_id) = show_id.clone();
        use_tray_menu_event_handler(move |ev| {
            if ev.id == show_id {
                window.set_visible(true);
                window.set_focus();
            } else if ev.id == quit_id {
                kill_backend();
                std::process::exit(0);
            }
        });
    }
    {
        let window = window.clone();
        use_tray_icon_event_handler(move |ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                window.set_visible(true);
                window.set_focus();
            }
        });
    }
    use_wry_event_handler(|event, _| {
        if matches!(event, dioxus::desktop::tao::event::Event::LoopDestroyed) {
            kill_backend();
        }
    });

    rsx! {
        View {
            rail,
            selected: selected(),
            pane: pane(),
            observer: observer(),
            members,
            boards: match &*catalog.read_unchecked() { Some(Ok(c)) => c.boards.clone(), _ => vec![] },
            draft: draft(),
            notice: notice(),
            on_draft: move |t| draft.set(t),
            on_send: move |text: String| {
                let Some(h) = handle() else { return };
                let id = match pending_send() {
                    Some((t, id)) if t == text => id,
                    _ => format!("pp-compose-{}", SystemClock.uuid()),
                };
                spawn(async move {
                    match h.compose(&id, &text).await {
                        Ok(ComposeOutcome::Sent(_)) => {
                            draft.set(String::new());
                            pending_send.set(None);
                            notice.set(Some("Sent.".into()));
                        }
                        Ok(ComposeOutcome::Uncertain(m)) => {
                            pending_send.set(Some((text, id)));
                            notice.set(Some(format!("Not confirmed ({m}). Sending the same text again will not duplicate it.")));
                        }
                        Ok(ComposeOutcome::Disabled) => notice.set(Some("Refused: this room is not allowed to send.".into())),
                        Ok(ComposeOutcome::Rejected(m)) => notice.set(Some(format!("Not sent: {m}"))),
                        Err(_) => notice.set(Some("Observation service is not running.".into())),
                    }
                });
            },
            on_stop: move |_| {
                if let Some(h) = handle() {
                    spawn(async move {
                        let id = format!("pp-stop-{}", SystemClock.uuid());
                        let msg = match h.stop(&id).await {
                            Ok(pp_core::runner::StopNative::Confirmed) => "Native Stop requested; the driver reads back idle.".to_string(),
                            Ok(pp_core::runner::StopNative::Unknown) => "Native Stop requested; cessation NOT confirmed — continuation stays held.".into(),
                            Err(_) => "Observation service is not running.".into(),
                        };
                        notice.set(Some(msg));
                    });
                }
            },
            on_select: move |k| selected.set(Some(k)),
            on_arm: move |(chair, board): (String, String)| {
                if let Some(h) = handle() {
                    spawn(async move {
                        // local state only: arming reads the log and binds the latest human request; it posts nothing
                        let _ = h.arm(ArmRequest { chair, board, target: ArmTarget::LatestHuman }).await;
                    });
                }
            },
            on_pause: move |_| {
                if let Some(h) = handle() {
                    spawn(async move { let _ = h.pause().await; });
                }
            },
            on_refresh: move |_| {
                if let Some(h) = handle() {
                    spawn(async move { let _ = h.refresh().await; });
                }
            },
        }
    }
}

/// `pp-app --smoke`: exercise the exact loaders and the observation service the UI uses against the
/// real Hermes, in a throwaway data dir, then exit 0/1. Arms locally only; nothing is posted.
async fn smoke() -> i32 {
    // A preset PP_DATA_DIR is kept (so restart/ownership can be exercised across runs); otherwise throwaway.
    let preset = std::env::var_os("PP_DATA_DIR").is_some();
    let tmp = std::env::temp_dir().join(format!("pp-smoke-{}", std::process::id()));
    if !preset {
        std::env::set_var("PP_DATA_DIR", &tmp);
    }
    let code = smoke_inner().await;
    shutdown_services().await;
    if !preset {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    code
}

async fn smoke_inner() -> i32 {
    let c = match load_catalog().await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("SMOKE FAIL catalog: {e}");
            return 1;
        }
    };
    let mut bad = 0;
    println!("resumed armed rooms: {:?}", resume_armed().await);
    for g in &c.groups {
        match load_transcript(g.key.clone()).await {
            Ok((lines, omitted)) => println!("ok  {:?} {:<40} lines={} omitted={:?}", g.source, g.name, lines.len(), omitted),
            Err(e) => {
                bad += 1;
                println!("ERR {} -> {e}", g.name)
            }
        }
    }
    // observation service on the first hosted room
    if let Some(g) = c.groups.iter().find(|g| g.source == pp_contracts::GroupSource::Hosted) {
        let room = g.key.trim_start_matches("hosted:").to_string();
        match ensure_service(&room).await {
            Err(e) => {
                bad += 1;
                println!("ERR service {room}: {e}")
            }
            Ok(h) => {
                let mut rx = h.status.clone();
                let ready = tokio::time::timeout(Duration::from_secs(20), async {
                    loop {
                        if rx.borrow_and_update().observed_at_ms > 0 {
                            return;
                        }
                        if rx.changed().await.is_err() {
                            return;
                        }
                    }
                })
                .await
                .is_ok();
                println!("    armed before this run's arm: {}", h.snapshot().armed);
                let out = h.arm(ArmRequest { chair: String::new(), board: std::env::var("PP_SMOKE_BOARD").unwrap_or_default(), target: ArmTarget::LatestHuman }).await;
                let _ = h.refresh().await;
                tokio::time::sleep(Duration::from_millis(1500)).await;
                let s = h.snapshot();
                let view = observer_view::from_status(&s);
                println!(
                    "ok  service room={room} observed={ready} arm_ok={:?} armed={} sends_enabled={} last={} outstanding={:?} ownership={:?}",
                    out.as_ref().map(|o| o.ok).ok(), s.armed, s.sends_enabled, s.last_outcome, s.outstanding, s.ownership
                );
                println!("    headline: {}", view.headline);
                println!("    board={:?} link_marker={:?} cards={:?} boards_known={:?}", view.board, view.link_marker.is_some(), view.tasks, c.boards);
                if !ready || s.sends_enabled || s.save_uncertain {
                    bad += 1;
                    println!("ERR service not healthy / sends not off");
                }
            }
        }
    }
    println!("SMOKE {} groups, {} errors", c.groups.len(), bad);
    (bad > 0) as i32
}

fn owner_cli(args: &[String]) -> Option<i32> {
    let dir = data_dir();
    if args.iter().any(|a| a == "--install-autostart" || a == "--remove-autostart") {
        let agents = autostart::agents_dir();
        if args.iter().any(|a| a == "--remove-autostart") {
            return Some(match autostart::remove(&agents) {
                Ok(true) => { println!("removed {}", autostart::plist_path(&agents).display()); 0 }
                Ok(false) => { println!("autostart was not installed"); 0 }
                Err(e) => { eprintln!("{e}"); 1 }
            });
        }
        let exe = std::env::current_exe().and_then(|p| p.canonicalize()).unwrap_or_default();
        return Some(match autostart::install(&agents, &exe, &dir.join("logs")) {
            Ok(p) => { println!("wrote {}\nstarts hidden in the tray at your next login (undo: pp-app --remove-autostart)", p.display()); 0 }
            Err(e) => { eprintln!("{e}"); 1 }
        });
    }
    let get = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    if args.iter().any(|a| a == "--show-sends") {
        let l = pp_daemon::config::load(&dir);
        println!("data dir: {}\nsend allowlist: {:?}{}", dir.display(), l.config.send_allowlist, if l.corrupt { "  (config.json is CORRUPT — treated as empty)" } else { "" });
        return Some(0);
    }
    let (flag, allow) = if args.iter().any(|a| a == "--allow-sends") { ("--allow-sends", true) } else if args.iter().any(|a| a == "--deny-sends") { ("--deny-sends", false) } else { return None };
    let Some(room) = get(flag) else {
        eprintln!("usage: pp-app {flag} <room_id>");
        return Some(2);
    };
    let mut cfg = pp_daemon::config::load(&dir).config;
    let note = format!("{} {} by owner via CLI at {}", if allow { "ALLOW" } else { "DENY" }, room, SystemClock.now_ms());
    if allow { cfg.allow(&room, &note) } else { cfg.deny(&room, &note) }
    match cfg.save(&dir) {
        Ok(()) => {
            println!("{note}\nallowlist now: {:?}\n(takes effect the next time the app starts)", cfg.send_allowlist);
            Some(0)
        }
        Err(e) => {
            eprintln!("could not save config: {e}");
            Some(1)
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = owner_cli(&args) {
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--m4-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(m4_live(&room));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if std::env::args().any(|a| a == "--smoke") {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(smoke());
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    let background = args.iter().any(|a| a == "--background");
    dioxus::LaunchBuilder::desktop()
        .with_cfg(
            dioxus::desktop::Config::new()
                .with_close_behaviour(WindowCloseBehaviour::WindowHides)
                .with_window(
                    dioxus::desktop::WindowBuilder::new()
                        .with_title("Patch Parliament")
                        .with_visible(!background)
                        .with_inner_size(dioxus::desktop::LogicalSize::new(1100.0, 760.0)),
                ),
        )
        .launch(App);
}

/// `pp-app --m4-live <room_id>`: end-to-end test of sends in ONE allowlisted hosted room.
/// Compose a human request → arm on it → let the observer run continuation rounds (max 2 roots) →
/// pause + native stop. Requires the room in the allowlist of the active data dir (use a throwaway
/// PP_DATA_DIR) and refuses otherwise.
async fn m4_live(room: &str) -> i32 {
    use pp_core::model::RootOutcome;
    if room.is_empty() {
        eprintln!("usage: pp-app --m4-live <room_id>");
        return 2;
    }
    if !send_allowed(room) {
        eprintln!("REFUSED: '{room}' is not in this data dir's send allowlist ({}). Nothing was sent.", data_dir().display());
        return 3;
    }
    let h = match ensure_service(room).await {
        Ok(h) => h,
        Err(e) => {
            eprintln!("service: {e}");
            return 1;
        }
    };
    let t0 = std::time::Instant::now();
    let log = |m: &str| println!("[{:>5.1}s] {m}", t0.elapsed().as_secs_f32());
    let mut rx = h.status.clone();
    let _ = tokio::time::timeout(Duration::from_secs(20), async { while rx.borrow_and_update().observed_at_ms == 0 { if rx.changed().await.is_err() { break } } }).await;
    let s = h.snapshot();
    log(&format!("service up: sends_enabled={} ownership={:?}", s.sends_enabled, s.ownership));
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let request = "Patch Parliament M4 test. Each of you: reply in ONE short sentence saying who you are and what you would check first before declaring this test room healthy. Chair: after the continuation question arrives, declare completion with the exact token line it asks for.";
    let id = format!("pp-compose-{}", SystemClock.uuid());
    match h.compose(&id, request).await {
        Ok(ComposeOutcome::Sent(a)) => log(&format!("composed human request: event {} seq {}", a.event_id, a.seq)),
        other => {
            eprintln!("compose failed: {other:?}");
            return 1;
        }
    }
    let arm = h.arm(ArmRequest { chair: "m-chair".into(), board: String::new(), target: ArmTarget::LatestHuman }).await;
    log(&format!("arm: {:?}", arm.as_ref().map(|o| (o.ok, o.hold))));
    let mut seen_roots: Vec<String> = vec![];
    let mut verdict = "timeout";
    let deadline = Duration::from_secs(420);
    let mut last_line = String::new();
    while t0.elapsed() < deadline {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let s = h.snapshot();
        if let Some((id, o)) = &s.outstanding {
            if !seen_roots.contains(id) {
                seen_roots.push(id.clone());
                log(&format!("root #{} {id} outcome={o:?}", seen_roots.len()));
            }
            if *o == RootOutcome::Unknown {
                verdict = "unknown_root_outcome";
                break;
            }
        }
        let line = format!("armed={} reason={:?} cursor={} pending={} last={} err={:?}", s.armed, s.disarm_reason, s.room_cursor, s.pending, s.last_outcome, s.last_error.as_deref().map(|e| e.chars().take(60).collect::<String>()));
        if line != last_line {
            log(&line);
            last_line = line;
        }
        if s.disarm_reason == Some(pp_core::model::DisarmReason::ChairDone) {
            verdict = "chair_done";
            break;
        }
        if seen_roots.len() >= 2 && s.outstanding.as_ref().is_some_and(|(_, o)| *o == RootOutcome::Accepted) && s.pending == 0 {
            // two roots issued: enough evidence; do not let the loop run on
            verdict = "max_roots_reached";
            break;
        }
    }
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    log(&format!("verdict={verdict} roots={} stop={:?}", seen_roots.len(), stop.ok()));
    if let Ok((lines, _)) = load_transcript(format!("hosted:{room}")).await {
        println!("--- transcript ({} lines, last 14) ---", lines.len());
        for l in lines.iter().rev().take(14).rev() {
            let t: String = l.text.replace('\n', " ").chars().take(150).collect();
            println!("{:>10}: {t}", l.author);
        }
    }
    shutdown_services().await;
    0
}
