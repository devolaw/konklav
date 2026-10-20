mod backend;
mod markdown;
mod observer_view;
mod ui;

use backend::*;
use dioxus::desktop::trayicon::{init_tray_icon, menu::{Menu, MenuItem}, MouseButton, MouseButtonState, TrayIconEvent};
use dioxus::desktop::{use_tray_icon_event_handler, use_tray_menu_event_handler, use_window, use_wry_event_handler, WindowCloseBehaviour};
use dioxus::prelude::*;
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

    use_resource(move || async move {
        observer.set(None);
        handle.set(None);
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
            on_select: move |k| selected.set(Some(k)),
            on_arm: move |chair: String| {
                if let Some(h) = handle() {
                    spawn(async move {
                        // local state only: arming reads the log and binds the latest human request; it posts nothing
                        let _ = h.arm(ArmRequest { chair, board: String::new(), target: ArmTarget::LatestHuman }).await;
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
                let out = h.arm(ArmRequest { chair: String::new(), board: String::new(), target: ArmTarget::LatestHuman }).await;
                let _ = h.refresh().await;
                tokio::time::sleep(Duration::from_millis(1500)).await;
                let s = h.snapshot();
                let view = observer_view::from_status(&s);
                println!(
                    "ok  service room={room} observed={ready} arm_ok={:?} armed={} sends_enabled={} last={} outstanding={:?} ownership={:?}",
                    out.as_ref().map(|o| o.ok).ok(), s.armed, s.sends_enabled, s.last_outcome, s.outstanding, s.ownership
                );
                println!("    headline: {}", view.headline);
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

fn main() {
    if std::env::args().any(|a| a == "--smoke") {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(smoke());
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    dioxus::LaunchBuilder::desktop()
        .with_cfg(
            dioxus::desktop::Config::new()
                .with_close_behaviour(WindowCloseBehaviour::WindowHides)
                .with_window(
                    dioxus::desktop::WindowBuilder::new()
                        .with_title("Patch Parliament")
                        .with_inner_size(dioxus::desktop::LogicalSize::new(1100.0, 760.0)),
                ),
        )
        .launch(App);
}
