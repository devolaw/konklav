mod autostart;
mod backend;
mod instance;
mod markdown;
mod observer_view;
mod ui;

use backend::*;
use dioxus::desktop::trayicon::{init_tray_icon, menu::{Menu, MenuItem}, MouseButton, MouseButtonState, TrayIconEvent};
use dioxus::desktop::{use_muda_event_handler, use_tray_icon_event_handler, use_tray_menu_event_handler, use_window, use_wry_event_handler, WindowCloseBehaviour};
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

    // `PP_UI_SELFTEST=<group name fragment>`: drive THIS window's real DOM (clicks/typing) and report to stdout.
    // Only meaningful with a throwaway PP_DATA_DIR whose allowlist contains the target room.
    use_future(move || async move {
        let Ok(name) = std::env::var("PP_UI_SELFTEST") else { return };
        let mut ev = document::eval(&selftest_js(&name));
        let mut failed = 0;
        loop {
            match ev.recv::<serde_json::Value>().await {
                Ok(v) => {
                    let ok = v["ok"].as_bool().unwrap_or(false);
                    if v["step"] == "done" {
                        println!("SELFTEST {} ({} failed)", if failed == 0 { "PASS" } else { "FAIL" }, failed);
                        kill_backend();
                        std::process::exit(failed.min(1));
                    }
                    if !ok {
                        failed += 1;
                    }
                    println!("{} {:<34} {}", if ok { "PASS" } else { "FAIL" }, v["step"].as_str().unwrap_or("?"), v["detail"].as_str().unwrap_or(""));
                }
                Err(e) => {
                    println!("FAIL eval channel closed: {e}");
                    kill_backend();
                    std::process::exit(1);
                }
            }
        }
    });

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
    // Dioxus registers ONE global muda menu handler (first setter wins) and it forwards tray-menu clicks as
    // `MudaMenuEvent`, so `use_tray_menu_event_handler` alone never fires. Listen on both.
    {
        let window = window.clone();
        let (show_id, quit_id) = show_id.clone();
        let on_menu = move |id: &dioxus::desktop::trayicon::menu::MenuId| {
            if *id == show_id {
                window.set_visible(true);
                window.set_focus();
            } else if *id == quit_id {
                kill_backend();
                std::process::exit(0);
            }
        };
        let on_menu2 = on_menu.clone();
        use_muda_event_handler(move |ev| on_menu(&ev.id));
        use_tray_menu_event_handler(move |ev| on_menu2(&ev.id));
    }
    // `PP_UI_PROBE=1`: print window visibility changes (hidden/visible) to stdout, for lifecycle tests.
    use_future(move || async move {
        if std::env::var("PP_UI_PROBE").is_err() {
            return;
        }
        let mut ev = document::eval(
            "let last=null; while(true){const v=document.visibilityState; if(v!==last){last=v; dioxus.send(v);} await new Promise(r=>setTimeout(r,200));}",
        );
        while let Ok(v) = ev.recv::<String>().await {
            println!("PROBE visibility={v}");
        }
    });
    // A second launch asks this (the only) instance to show its window.
    {
        let window = window.clone();
        use_future(move || {
            let window = window.clone();
            async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    if instance::take_show_request() {
                        window.set_visible(true);
                        window.set_focus();
                    }
                }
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
    if args.iter().any(|a| a == "--status") {
        print!("{}", status_report());
        std::process::exit(0);
    }
    if let Some(i) = args.iter().position(|a| a == "--m4-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(m4_live(&room));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--m5-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let board = args.get(i + 2).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(m5_live(&room, &board));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--m6-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let board = args.get(i + 2).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(m6_live(&room, &board));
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
    // Single instance: the owner lock decides. A second launch raises the first window and exits.
    if let Err((pid, why)) = claim_instance() {
        if pid.is_some() {
            let raised = instance::ping_existing();
            eprintln!("Patch Parliament is already running ({why}); {} Not starting a second copy.", if raised { "asked it to show its window." } else { "could not reach its window." });
            std::process::exit(0);
        }
        eprintln!("Patch Parliament could not take its instance lock: {why}");
        std::process::exit(1);
    }
    instance::listen();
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

fn kanban_cli(args: &[&str], stdin: Option<&str>) -> Result<String, String> {
    use std::io::Write;
    let configured = pp_daemon::config::load(&data_dir()).config.hermes_bin;
    let bin = pp_hermes::locate::resolve_from_env(configured.as_deref())?;
    let mut c = std::process::Command::new(bin);
    c.arg("kanban").args(args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut ch = c.spawn().map_err(|e| e.to_string())?;
    if let Some(t) = stdin {
        ch.stdin.take().unwrap().write_all(t.as_bytes()).map_err(|e| e.to_string())?;
    }
    let o = ch.wait_with_output().map_err(|e| e.to_string())?;
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    if o.status.success() { Ok(out) } else { Err(format!("{} {}", out, String::from_utf8_lossy(&o.stderr))) }
}

/// `pp-app --m5-live <room_id> <board>`: live board-trigger test in ONE allowlisted hosted room.
/// Writes exactly ONE unassigned Kanban card (the owner approved this) and archives it at the end.
/// compose request -> arm with board -> first episode settles + root #1 -> idle -> complete the linked card
/// -> expect a board-result root #2 -> pause + native stop -> archive the card.
async fn m5_live(room: &str, board: &str) -> i32 {
    if room.is_empty() || board.is_empty() {
        eprintln!("usage: pp-app --m5-live <room_id> <board>");
        return 2;
    }
    if !send_allowed(room) {
        eprintln!("REFUSED: '{room}' is not in this data dir's send allowlist. Nothing was sent.");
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
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let request = "Patch Parliament board test. Each member: reply in ONE short sentence on what you would verify first. Chair: a Kanban card with the result of a check is on its way. Do NOT declare this finished until the card result has been given to you in a later message.";
    let id = format!("pp-compose-{}", SystemClock.uuid());
    match h.compose(&id, request).await {
        Ok(ComposeOutcome::Sent(a)) => log(&format!("composed request seq {}", a.seq)),
        other => {
            eprintln!("compose failed: {other:?}");
            return 1;
        }
    }
    let arm = h.arm(ArmRequest { chair: "m-chair".into(), board: board.into(), target: ArmTarget::LatestHuman }).await;
    log(&format!("arm ok={:?}", arm.as_ref().map(|o| o.ok)));
    let s = h.snapshot();
    let view = observer_view::from_status(&s);
    let Some(marker) = view.link_marker.clone() else {
        eprintln!("no link marker (board not selected?)");
        return 1;
    };
    log(&format!("board={:?}  link line: {marker}", s.board));
    let body = format!("Owner-approved live test card for Patch Parliament (unassigned; nothing should run it).\n\n{marker}\n");
    let created = match kanban_cli(&["--board", board, "create", "PP live test card (safe to archive)", "--body-file", "-", "--json"], Some(&body)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("card create failed: {e}");
            return 1;
        }
    };
    let task_id = serde_json::from_str::<serde_json::Value>(&created).ok().and_then(|v| v.get("id").and_then(|x| x.as_str()).map(str::to_string)).or_else(|| created.split_whitespace().find(|w| w.starts_with("t_")).map(str::to_string));
    let Some(task_id) = task_id else {
        eprintln!("could not read the new card id from: {created}");
        return 1;
    };
    log(&format!("created card {task_id}"));
    let mut roots: Vec<String> = vec![];
    let mut completed_at: Option<u64> = None;
    let mut verdict = "timeout";
    let mut last_line = String::new();
    let mut stable_since = std::time::Instant::now();
    let mut last_cursor = -1;
    while t0.elapsed() < Duration::from_secs(540) {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let s = h.snapshot();
        if let Some((rid, o)) = &s.outstanding {
            if !roots.contains(rid) {
                roots.push(rid.clone());
                log(&format!("root #{} {rid} outcome={o:?}", roots.len()));
            }
        }
        if s.room_cursor != last_cursor {
            last_cursor = s.room_cursor;
            stable_since = std::time::Instant::now();
        }
        let line = format!("armed={} reason={:?} cursor={} pending={} last={} cards={:?} err={:?}", s.armed, s.disarm_reason, s.room_cursor, s.pending, s.last_outcome, s.tasks.iter().map(|t| (t.id.clone(), t.status.clone())).collect::<Vec<_>>(), s.last_error.as_deref().map(|e| e.chars().take(60).collect::<String>()));
        if line != last_line {
            log(&line);
            last_line = line;
        }
        if s.disarm_reason == Some(pp_core::model::DisarmReason::ChairDone) {
            verdict = if completed_at.is_some() { "chair_done_after_card" } else { "chair_done_BEFORE_card (card trigger not exercised)" };
            break;
        }
        // phase 2: root #1 issued and the room has been idle for 30 s -> complete the card
        if completed_at.is_none() && !roots.is_empty() && stable_since.elapsed() > Duration::from_secs(30) {
            match kanban_cli(&["--board", board, "complete", &task_id, "--result", "PP live test: the check passed (synthetic result)."], None) {
                Ok(o) => {
                    log(&format!("completed card {task_id}: {}", o.trim()));
                    completed_at = Some(roots.len() as u64);
                }
                Err(e) => {
                    eprintln!("complete failed: {e}");
                    verdict = "complete_failed";
                    break;
                }
            }
        }
        if let Some(n) = completed_at {
            if roots.len() as u64 > n {
                verdict = "board_triggered_root";
                // let the room answer the board-result root a little, then stop
                tokio::time::sleep(Duration::from_secs(25)).await;
                break;
            }
        }
        if roots.len() >= 3 {
            verdict = "too_many_roots";
            break;
        }
    }
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    log(&format!("verdict={verdict} roots={} stop={:?}", roots.len(), stop.ok()));
    match kanban_cli(&["--board", board, "archive", &task_id], None) {
        Ok(o) => log(&format!("archived test card: {}", o.trim())),
        Err(e) => log(&format!("ARCHIVE FAILED (archive {task_id} manually): {e}")),
    }
    if let Ok((lines, _)) = load_transcript(format!("hosted:{room}")).await {
        println!("--- transcript (last 12 of {}) ---", lines.len());
        for l in lines.iter().rev().take(12).rev() {
            let t: String = l.text.replace('\n', " ").chars().take(220).collect();
            println!("{:>10}: {t}", l.author);
        }
    }
    shutdown_services().await;
    0
}

/// JS driver for the self-test: real click/input events against the live DOM.
fn selftest_js(name: &str) -> String {
    let name = serde_json::to_string(name).unwrap();
    format!(
        r#"
const NAME = {name};
const sleep = ms => new Promise(r => setTimeout(r, ms));
const $ = s => document.querySelector(s);
const report = (step, ok, detail) => dioxus.send({{step, ok: !!ok, detail: String(detail ?? '')}});
async function until(pred, ms = 25000) {{
  const t0 = Date.now();
  while (Date.now() - t0 < ms) {{ try {{ const v = pred(); if (v) return v; }} catch (e) {{}} await sleep(150); }}
  return null;
}}
function type(el, text) {{
  const set = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set;
  set.call(el, text); el.dispatchEvent(new Event('input', {{bubbles: true}}));
}}
function pick(el, value) {{
  const set = Object.getOwnPropertyDescriptor(window.HTMLSelectElement.prototype, 'value').set;
  set.call(el, value); el.dispatchEvent(new Event('change', {{bubbles: true}}));
}}
try {{
  const item = await until(() => [...document.querySelectorAll('li.item')].find(l => l.textContent.includes(NAME)));
  report('rail lists the throwaway room', item, item ? item.textContent.slice(0, 60) : 'not found');
  if (!item) {{ report('done', true); return; }}
  item.click();
  const obs = await until(() => $('#observer'));
  report('selecting it shows the observer panel', obs, obs ? $('.obs-state')?.textContent : 'no panel');
  report('sends are shown as ON (allowlisted)', await until(() => $('#compose')), $('#compose') ? 'compose box present' : 'compose box missing');
  report('Stop button present (sends on)', $('#stop'), '');
  report('Send disabled while draft is empty', $('#send')?.disabled === true, '');

  // compose + send
  type($('#compose'), 'Patch Parliament UI self-test: please reply with one short word.');
  const enabled = await until(() => $('#send') && !$('#send').disabled);
  report('typing enables Send', enabled, '');
  $('#send').click();
  const sent = await until(() => $('#notice')?.textContent.includes('Sent'));
  report('Send posts and shows "Sent."', sent, $('#notice')?.textContent ?? 'no notice');
  report('draft cleared after send', await until(() => $('#compose').value === ''), '');
  const echoed = await until(() => document.body.textContent.includes('UI self-test: please reply'));
  report('sent message appears in the transcript', echoed, '');

  // board picker + arm
  const sel = $('#board');
  report('board picker lists the boards', sel && [...sel.options].some(o => o.value === 'default'), sel ? [...sel.options].map(o => o.value).join(',') : 'missing');
  pick(sel, 'default');
  await sleep(300);
  report('board selection sticks', $('#board').value === 'default', $('#board').value);
  report('Chair defaults to the room chair', $('#chair').value && $('#chair').value.length > 0, $('#chair').value);
  $('#arm').click();
  const armed = await until(() => $('#pause') && !$('#arm'));
  report('Arm -> Pause button replaces Arm', armed, $('.obs-state')?.textContent);
  const marker = await until(() => $('#link-marker')?.textContent.includes('"board":"default"'));
  report('link line shows the chosen board', marker, $('#link-marker')?.textContent.slice(0, 90) ?? 'none');

  // check now: must not break the panel
  $('#refresh').click();
  await sleep(1500);
  report('Check now keeps the panel alive', $('#observer') && $('#pause'), '');

  // pause, then re-arm, then native stop (stop disarms: reason user_stop)
  $('#pause').click();
  const paused = await until(() => $('#arm') && !$('#pause'));
  report('Pause -> Arm button returns', paused, $('.obs-state')?.textContent);
  $('#arm').click();
  report('re-Arm works', await until(() => $('#pause') && !$('#arm')), $('.obs-state')?.textContent);
  $('#stop').click();
  const stopped = await until(() => /Native Stop requested/.test($('#notice')?.textContent ?? ''), 30000);
  report('Stop reports the native result', stopped, $('#notice')?.textContent ?? 'no notice');
  report('Stop disarms continuation', await until(() => $('#arm') && !$('#pause')), $('.obs-state')?.textContent);
}} catch (e) {{ report('script error', false, e); }}
report('done', true);
"#
    )
}

fn board_task_ids(board: &str) -> Vec<String> {
    kanban_cli(&["--board", board, "list", "--json"], None)
        .ok()
        .and_then(|o| serde_json::from_str::<serde_json::Value>(&o).ok())
        .and_then(|v| v.as_array().map(|a| a.iter().filter_map(|t| t.get("id").and_then(|x| x.as_str()).map(str::to_string)).collect()))
        .unwrap_or_default()
}

/// `pp-app --m6-live <room_id> <board>`: live MULTI-card test in ONE allowlisted hosted room.
/// The link line is taken from the ROOT TEXT the app itself posted (proving the council gets what it needs); three
/// unassigned cards are created by this harness (owner-approved), two are completed back-to-back and one later.
/// Expectations: root A names both results in ONE root; the late card waits for the room, then gets its own root.
/// All test cards are archived at the end, plus any other card that appeared on the board during the run.
async fn m6_live(room: &str, board: &str) -> i32 {
    if room.is_empty() || board.is_empty() {
        eprintln!("usage: pp-app --m6-live <room_id> <board>");
        return 2;
    }
    if !send_allowed(room) {
        eprintln!("REFUSED: '{room}' is not in this data dir's send allowlist. Nothing was sent.");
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
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let before_ids = board_task_ids(board);
    log(&format!("board has {} tasks before the test", before_ids.len()));
    let request = "Patch Parliament multi-card test. Each member: reply in ONE short sentence on what you would verify first. Do NOT create any Kanban cards for this test; the owner creates them. Chair: do not declare completion until told so.";
    let id = format!("pp-compose-{}", SystemClock.uuid());
    if !matches!(h.compose(&id, request).await, Ok(ComposeOutcome::Sent(_))) {
        eprintln!("compose failed");
        return 1;
    }
    let arm = h.arm(ArmRequest { chair: "m-chair".into(), board: board.into(), target: ArmTarget::LatestHuman }).await;
    log(&format!("arm ok={:?}", arm.as_ref().map(|o| o.ok)));

    // wait for root #1 to be accepted, then read the link line OUT OF THE ROOT TEXT in the room
    let mut roots = 0usize;
    let mut cards: Vec<String> = vec![];
    let mut verdict = "timeout";
    let mut phase = 0; // 0 wait root1, 1 complete A+B, 2 wait root2, 4 wait root3
    let mut root_texts: Vec<String> = vec![];
    while t0.elapsed() < Duration::from_secs(900) {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let s = h.snapshot();
        let user_roots = |lines: &[pp_contracts::Line]| -> Vec<String> {
            lines.iter().filter(|l| l.is_user && l.text.starts_with("Patch Parliament continuation")).map(|l| l.text.clone()).collect()
        };
        let lines = load_transcript(format!("hosted:{room}")).await.map(|(l, _)| l).unwrap_or_default();
        root_texts = user_roots(&lines);
        // only count roots posted after this run started: the throwaway room holds older roots
        let fresh: Vec<&String> = root_texts.iter().filter(|t| t.contains(&s.goal_id.clone().unwrap_or_default())).collect();
        roots = fresh.len();
        match phase {
            0 if roots >= 1 => {
                let link_line = fresh[0].lines().find(|l| l.starts_with("Patch-Parliament-Link:")).unwrap_or("").to_string();
                log(&format!("root #1 posted; link line inside it: {}", if link_line.is_empty() { "MISSING".into() } else { link_line.clone() }));
                if link_line.is_empty() {
                    verdict = "no_link_line_in_root";
                    break;
                }
                let body = format!("Owner-approved live multi-card test card (unassigned; nothing should run it).\n\n{link_line}\n");
                for name in ["PP multi A", "PP multi B", "PP multi C"] {
                    match kanban_cli(&["--board", board, "create", &format!("{name} (safe to archive)"), "--body-file", "-", "--json"], Some(&body)) {
                        Ok(o) => {
                            let id = serde_json::from_str::<serde_json::Value>(&o).ok().and_then(|v| v.get("id").and_then(|x| x.as_str()).map(str::to_string));
                            if let Some(id) = id {
                                log(&format!("created {name}: {id}"));
                                cards.push(id);
                            }
                        }
                        Err(e) => log(&format!("create failed: {e}")),
                    }
                }
                if cards.len() != 3 {
                    verdict = "card_create_failed";
                    break;
                }
                phase = 1;
            }
            1 => {
                log("completing A and B back-to-back (room is busy with root #1)");
                for id in &cards[..2] {
                    let _ = kanban_cli(&["--board", board, "complete", id, "--result", "multi-card test: synthetic result"], None);
                }
                phase = 2;
            }
            2 if roots >= 2 => {
                log("root #2 posted");
                // complete C right away, while the room is still busy with root #2
                let _ = kanban_cli(&["--board", board, "complete", &cards[2], "--result", "multi-card test: synthetic result"], None);
                log("completed C while the room works on root #2");
                phase = 4;
            }
            4 if roots >= 3 => {
                log("root #3 posted");
                verdict = "three_roots";
                tokio::time::sleep(Duration::from_secs(20)).await;
                break;
            }
            _ => {}
        }
        if roots > 3 {
            verdict = "too_many_roots";
            break;
        }
    }
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    log(&format!("verdict={verdict} roots={roots} stop={:?}", stop.ok()));
    // evidence from the room: which results does each root name?
    let goal = h.snapshot().goal_id.unwrap_or_default();
    let lines = load_transcript(format!("hosted:{room}")).await.map(|(l, _)| l).unwrap_or_default();
    let fresh: Vec<String> = lines.iter().filter(|l| l.is_user && l.text.starts_with("Patch Parliament continuation") && l.text.contains(&goal)).map(|l| l.text.clone()).collect();
    let _ = root_texts;
    let mut ok = verdict == "three_roots" && fresh.len() == 3 && cards.len() == 3;
    for (i, t) in fresh.iter().enumerate() {
        let milestones: Vec<&str> = t.lines().filter(|l| l.starts_with("- task ") && l.contains(" completed (event")).collect();
        println!("root #{}: {} bytes, milestones: {:?}", i + 1, t.len(), milestones);
    }
    if ok {
        let m = |i: usize, id: &str| fresh[i].lines().any(|l| l.starts_with(&format!("- task {id} completed")));
        let r2_ok = m(1, &cards[0]) && m(1, &cards[1]) && !m(1, &cards[2]);
        let r3_ok = m(2, &cards[2]) && !m(2, &cards[0]) && !m(2, &cards[1]);
        println!("root #2 names A and B (and not C): {r2_ok}\nroot #3 names only C: {r3_ok}");
        ok = r2_ok && r3_ok;
    }
    // cleanup: archive our cards and anything else that appeared on the board during the run
    let after = board_task_ids(board);
    let mut extra: Vec<String> = after.into_iter().filter(|i| !before_ids.contains(i)).collect();
    for c in &cards {
        if !extra.contains(c) {
            extra.push(c.clone());
        }
    }
    for id in &extra {
        let who = if cards.contains(id) { "test card" } else { "EXTRA card created during the run (by the council?)" };
        match kanban_cli(&["--board", board, "archive", id], None) {
            Ok(o) => log(&format!("archived {who} {id}: {}", o.trim())),
            Err(e) => log(&format!("ARCHIVE FAILED {id}: {e}")),
        }
    }
    println!("M6 RESULT: {}", if ok { "PASS" } else { "FAIL" });
    shutdown_services().await;
    (!ok) as i32
}
