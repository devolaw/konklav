mod autostart;
mod backend;
mod digestwatch;
mod instance;
mod markdown;
mod notifier;
mod observer_view;
mod phase;
mod readview;
mod roomform;
mod roomremove;
mod trayimg;
mod ui;
mod uistore;

use backend::*;
use dioxus::desktop::trayicon::use_tray_icon;
use dioxus::desktop::trayicon::{
    init_tray_icon,
    menu::{Menu, MenuItem},
    MouseButton, MouseButtonState, TrayIconEvent,
};
use dioxus::desktop::{
    use_muda_event_handler, use_tray_icon_event_handler, use_tray_menu_event_handler, use_window,
    use_wry_event_handler, WindowCloseBehaviour,
};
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
    pane.set(Pane::Ready {
        lines: tail.lines.clone(),
        omitted: None,
    });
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
                    pane.set(Pane::Ready {
                        lines: cur.0.clone(),
                        omitted: cur.1,
                    });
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
            // who is waiting for you, in every room (rail badges, tray, notifications) — read-only
            tokio::spawn(digestwatch::run(
                pp_daemon::config::load(&data_dir()).config.notifications,
            ));
        }
        c
    });
    let mut pane = use_signal(|| Pane::Idle);
    let mut observer = use_signal(|| None::<observer_view::ObserverView>);
    let mut handle = use_signal(|| None::<Handle>);
    let mut form = use_signal(|| None::<roomform::RoomForm>);
    let mut remove = use_signal(|| None::<roomremove::RemoveForm>);
    // set when a flow selects a room on purpose and wants its notice to survive the selection reset
    let mut keep_notice = use_signal(|| false);
    let mut catalog_mut = catalog;
    let mut draft = use_signal(String::new);
    let mut notice = use_signal(|| None::<String>);
    // (text, client id) of a send whose reply was lost: retrying the same text reuses the id (idempotent).
    let mut pending_send = use_signal(|| None::<(String, String)>);
    // reading aids: where you had reached when you opened this room, dismissals changed, badges from the background reader
    let mut seen_at_open = use_signal(|| 0i64);
    let mut ui_rev = use_signal(|| 0u32);
    let mut badge_map = use_signal(std::collections::HashMap::<String, usize>::new);
    let mut engine_banner = use_signal(|| None::<String>);
    // why Hermes set a turn aside (read from the room log once per task)
    // The action the owner just started: its progress replaces the question and its buttons until it is over.
    let doing = use_signal(|| None::<ui::Doing>);
    let mut stalled_info =
        use_signal(std::collections::HashMap::<String, readview::StalledDetail>::new);
    use_future(move || async move {
        loop {
            let pend = observer
                .peek()
                .as_ref()
                .map(|o| o.native_pending.clone())
                .unwrap_or_default();
            if let Some(room) = selected
                .peek()
                .clone()
                .and_then(|k| k.strip_prefix("hosted:").map(str::to_string))
            {
                for (kind, tid) in pend.iter().filter(|(k, _)| k == "retry") {
                    let _ = kind;
                    if !stalled_info.peek().contains_key(tid) {
                        if let Some(d) = backend::load_stalled(&room, tid).await {
                            stalled_info.write().insert(tid.clone(), d);
                        }
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
    use_future(move || async move {
        let mut last_restarts = 0u32;
        loop {
            engine_banner.set(backend::engine_banner());
            let r = backend::engine_restarts();
            if r > last_restarts {
                last_restarts = r;
                if !pp_daemon::config::load(&data_dir()).config.notifications {
                    continue;
                }
                let _ = tokio::task::spawn_blocking(|| {
                    notifier::show(
                        "Konklav",
                        "Hermes had stopped and was restarted. Nothing was lost.",
                    )
                })
                .await;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
    use_future(move || async move {
        loop {
            badge_map.set(digestwatch::badges());
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
    // "since you last looked" only advances while the window is actually showing this room
    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_secs(6)).await;
            let w = dioxus::desktop::window();
            if !w.is_visible() {
                continue;
            }
            if let (Some(k), Pane::Ready { lines, .. }) =
                (selected.peek().clone(), pane.peek().clone())
            {
                if k.starts_with("hosted:") {
                    if let Some(seq) = pp_core::digest::dlines(&lines).iter().map(|l| l.seq).max() {
                        uistore::mark_seen(&k, seq);
                    }
                }
            }
        }
    });

    // `PP_UI_SELFTEST=<group name fragment>`: drive THIS window's real DOM (clicks/typing) and report to stdout.
    // Only meaningful with a throwaway PP_DATA_DIR whose allowlist contains the target room.
    use_future(move || async move {
        let Ok(name) = std::env::var("PP_UI_SELFTEST") else {
            return;
        };
        // An occluded/background window gets its web timers throttled by macOS, which stalls the driver:
        // keep the window in front while the self-test runs.
        let w = dioxus::desktop::window();
        w.set_visible(true);
        w.set_always_on_top(true);
        w.set_focus();
        let mut ev = document::eval(&selftest_js(&name));
        let mut failed = 0;
        loop {
            match ev.recv::<serde_json::Value>().await {
                Ok(v) => {
                    let ok = v["ok"].as_bool().unwrap_or(false);
                    if v["step"] == "done" {
                        selftest_cleanup().await;
                        println!(
                            "SELFTEST {} ({} failed)",
                            if failed == 0 { "PASS" } else { "FAIL" },
                            failed
                        );
                        kill_backend();
                        std::process::exit(failed.min(1));
                    }
                    if !ok {
                        failed += 1;
                    }
                    println!(
                        "{} {:<34} {}",
                        if ok { "PASS" } else { "FAIL" },
                        v["step"].as_str().unwrap_or("?"),
                        v["detail"].as_str().unwrap_or("")
                    );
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
        if !*keep_notice.peek() {
            notice.set(None);
        }
        keep_notice.set(false);
        match selected() {
            None => pane.set(Pane::Idle),
            Some(key) => {
                seen_at_open.set(uistore::last_seen(&key));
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
        (Some(k), Some(Ok(c))) => k
            .strip_prefix("hosted:")
            .and_then(|r| c.members.get(r))
            .cloned()
            .unwrap_or_default(),
        _ => vec![],
    };

    // Tray: closing the window only hides it, so the app and its observers keep running.
    let window = use_window();
    let show_id = use_hook(|| {
        let show = MenuItem::new("Show Konklav", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        let _ = menu.append_items(&[&show, &quit]);
        let ids = (show.id().clone(), quit.id().clone());
        let icon = dioxus::desktop::trayicon::Icon::from_rgba(
            trayimg::render(pp_daemon::notify::TrayState::Idle),
            trayimg::SIZE,
            trayimg::SIZE,
        )
        .ok();
        init_tray_icon(menu, icon);
        ids
    });
    // Tray icon + tooltip follow the aggregate state of all observed rooms.
    let tray = use_tray_icon();
    use_future(move || {
        let tray = tray.clone();
        async move {
            let mut shown: Option<pp_daemon::notify::TrayState> = None;
            loop {
                let state = pp_daemon::notify::tray_state_with_asks(
                    &backend::all_statuses(),
                    digestwatch::rooms_needing_you(),
                );
                if shown != Some(state) {
                    if let Some(t) = &tray {
                        let rgba = trayimg::render(state);
                        if let Ok(icon) = dioxus::desktop::trayicon::Icon::from_rgba(
                            rgba,
                            trayimg::SIZE,
                            trayimg::SIZE,
                        ) {
                            let _ = t.set_icon(Some(icon));
                        }
                        let _ = t.set_tooltip(Some(pp_daemon::notify::tray_tooltip(state)));
                    }
                    shown = Some(state);
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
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
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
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

    let _ = ui_rev();
    let read = match (selected(), pane()) {
        (Some(k), Pane::Ready { lines, .. }) => {
            let hosted = k.starts_with("hosted:");
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            let chair = observer().and_then(|o| o.chair);
            let kk = k.clone();
            Some(readview::build(
                &lines,
                chair.as_deref(),
                &k,
                hosted,
                seen_at_open(),
                now,
                &move |s| uistore::is_dismissed(&kk, s),
            ))
        }
        _ => None,
    };
    let engine = engine_banner();
    let stalled: Vec<readview::StalledView> = observer()
        .map(|o| {
            o.native_pending
                .iter()
                .map(|(kind, tid)| readview::stalled_view(kind, tid, stalled_info.read().get(tid)))
                .collect()
        })
        .unwrap_or_default();
    let mut badges = badge_map();
    if let (Some(k), Some(r)) = (selected(), &read) {
        if k.starts_with("hosted:") {
            if r.asks.is_empty() {
                badges.remove(&k);
            } else {
                badges.insert(k, r.asks.len());
            }
        }
    }

    rsx! {
        View {
            rail,
            selected: selected(),
            pane: pane(),
            engine,
            default_board: selected().map(|k| uistore::default_board(&k)).unwrap_or_default(),
            read: read.clone(),
            badges,
            on_back: move |_| selected.set(None),
            on_dismiss_notice: move |_| notice.set(None),
            on_reply: move |text: String| {
                draft.set(text);
                notice.set(Some("Reply started below. Edit it, then press Send.".into()));
                let _ = document::eval("setTimeout(() => document.getElementById('compose')?.focus(), 80);");
            },
            on_dismiss: move |seq: i64| {
                if let Some(k) = selected() {
                    uistore::dismiss(&k, seq);
                    ui_rev += 1;
                }
            },
            stalled,
            doing: doing(),
            on_request_briefing: move |chair: String| {
                let (Some(h), Some(room)) = (handle(), selected().and_then(|k| k.strip_prefix("hosted:").map(str::to_string))) else { return };
                let id = begin(doing, ui::Target::Briefing, "Asking the Chair", "Sending the Chair one short message.");
                spawn(async move {
                    use pp_core::runner::ComposeOutcome::*;
                    let chair_handle = backend::chair_handle(&room, &chair).await;
                    let sent = match chair_handle {
                        Err(e) => Err(format!("Could not find the Chair in Hermes. Technical: {e}")),
                        Ok(handle) => match h.request_briefing(&format!("pp-brief-{}", SystemClock.uuid()), &handle).await {
                            Ok(Sent(_)) => Ok(()),
                            Ok(Disabled) => Err("Not sent. Writing is off for this room.".to_string()),
                            Ok(Rejected(m)) => Err(format!("Not sent. {m}")),
                            Ok(Uncertain(m)) => Err(format!("Hermes did not confirm the request. Check the chat before asking again. Technical: {m}")),
                            Err(_) => Err("Autopilot is not running.".to_string()),
                        },
                    };
                    match sent {
                        Ok(()) => settle(doing, id, "Asking the Chair", "Asked. The summary shows here when the Chair answers. This takes a minute or two.", false, 150),
                        Err(m) => fail(doing, id, notice, m),
                    }
                });
            },
            on_release_card: move |(task_id, on): (String, bool)| {
                let Some(h) = handle() else { return };
                let id = begin(doing, ui::Target::Stuck(task_id.clone()), if on { "Skipping" } else { "Waiting again" }, if on { "Telling the council to carry on without it." } else { "Waiting for that task again." });
                spawn(async move {
                    match h.release_card(&task_id, on).await {
                        Ok(true) if on => settle(doing, id, "Skipped", "The council carries on. The next round goes out soon.", true, 3),
                        Ok(true) => settle(doing, id, "Waiting again", "The council waits for that task.", true, 3),
                        Ok(false) => fail(doing, id, notice, "Autopilot no longer follows that task. Nothing changed.".into()),
                        Err(_) => fail(doing, id, notice, "Autopilot is not running.".into()),
                    }
                });
            },
            on_ignore_task: move |(task_id, on): (String, bool)| {
                let Some(h) = handle() else { return };
                let target = if on { ui::Target::Stalled(task_id.clone()) } else { ui::Target::Skipped };
                let id = begin(doing, target, if on { "Skipping" } else { "Waiting again" }, if on { "Telling the council to carry on without that turn." } else { "Waiting for that turn again." });
                spawn(async move {
                    match h.ignore_native(&task_id, on).await {
                        Ok(true) if on => settle(doing, id, "Skipped", "The council carries on. The next round goes out soon.", true, 3),
                        Ok(true) => settle(doing, id, "Waiting again", "The council waits for that turn.", true, 3),
                        Ok(false) => fail(doing, id, notice, "Hermes no longer lists that turn as waiting. Nothing changed.".into()),
                        Err(_) => fail(doing, id, notice, "Autopilot is not running.".into()),
                    }
                });
            },
            on_retry_task: move |task_id: String| {
                let Some(h) = handle() else { return };
                let id = begin(doing, ui::Target::Stalled(task_id.clone()), "Trying again", "Asking Hermes to run that turn again.");
                spawn(async move {
                    use pp_core::runner::RetryNative::*;
                    match h.retry_native(&task_id).await {
                        Ok(Retried) => settle(doing, id, "Trying again", "Hermes is running that turn again. The council carries on when it is done.", false, 180),
                        Ok(NotListed) => fail(doing, id, notice, "Hermes no longer lists that turn as waiting. Nothing was sent.".into()),
                        Ok(Disabled) => fail(doing, id, notice, "Not sent. Writing is off for this room.".into()),
                        Ok(Failed(m)) if m.contains("lease is held") => fail(doing, id, notice, "Another Hermes runs this room. Only it can run the turn again. Carry on instead.".into()),
                        Ok(Failed(m)) => fail(doing, id, notice, format!("Hermes said no. Technical: {m}")),
                        Err(_) => fail(doing, id, notice, "Autopilot is not running.".into()),
                    }
                });
            },
            on_answer: move |(seq, text): (i64, String)| {
                let Some(h) = handle() else { return };
                let id = begin(doing, ui::Target::Ask(seq), "Sending", "Sending your answer.");
                let msg_id = match pending_send() {
                    Some((t, pid)) if t == text => pid,
                    _ => format!("pp-compose-{}", SystemClock.uuid()),
                };
                spawn(async move {
                    match h.compose(&msg_id, &text).await {
                        Ok(ComposeOutcome::Sent(_)) => {
                            pending_send.set(None);
                            settle(doing, id, "Sent", "Your answer is sent. Waiting for the council.", false, 120);
                        }
                        Ok(ComposeOutcome::Uncertain(m)) => {
                            pending_send.set(Some((text, msg_id)));
                            fail(doing, id, notice, format!("Hermes did not answer. Press the answer again. It will not be sent twice. Technical: {m}"));
                        }
                        Ok(ComposeOutcome::Disabled) => fail(doing, id, notice, "Not sent. Writing is off for this room.".into()),
                        Ok(ComposeOutcome::Rejected(m)) => fail(doing, id, notice, format!("Not sent. {m}")),
                        Err(_) => fail(doing, id, notice, "Autopilot is not running.".into()),
                    }
                });
            },
            on_mark_read: move |_| {
                if let (Some(k), Some(seq)) = (selected(), read.as_ref().map(|r| r.last_seq)) {
                    uistore::mark_seen(&k, seq);
                    seen_at_open.set(seq);
                }
            },
            observer: observer(),
            members,
            boards: match &*catalog.read_unchecked() { Some(Ok(c)) => c.boards.clone(), _ => vec![] },
            draft: draft(),
            notice: notice(),
            on_draft: move |t| draft.set(t),
            on_send: move |text: String| {
                let Some(h) = handle() else { return };
                notice.set(Some("Sending…".into()));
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
                            // a success needs no action, so it clears itself; anything newer is left alone
                            tokio::time::sleep(Duration::from_secs(4)).await;
                            if notice.peek().as_deref() == Some("Sent.") {
                                notice.set(None);
                            }
                        }
                        Ok(ComposeOutcome::Uncertain(m)) => {
                            pending_send.set(Some((text, id)));
                            notice.set(Some(format!("Hermes did not answer. Send again — it will not be sent twice. Technical: {m}")));
                        }
                        Ok(ComposeOutcome::Disabled) => notice.set(Some("Not sent. Writing is off for this room.".into())),
                        Ok(ComposeOutcome::Rejected(m)) => notice.set(Some(format!("Not sent. {m}"))),
                        Err(_) => notice.set(Some("Autopilot is not running.".into())),
                    }
                });
            },
            on_stop: move |_| {
                if let Some(h) = handle() {
                    let id = begin(doing, ui::Target::Autopilot, "Stopping", "Asking Hermes to stop the council.");
                    spawn(async move {
                        let sid = format!("pp-stop-{}", SystemClock.uuid());
                        match h.stop(&sid).await {
                            Ok(pp_core::runner::StopNative::Confirmed) => settle(doing, id, "Stopped", "The council is quiet.", true, 6),
                            Ok(pp_core::runner::StopNative::Unknown) => settle(doing, id, "Stop sent", "Hermes has not confirmed it. Nothing more is sent for now.", true, 10),
                            Err(_) => fail(doing, id, notice, "Autopilot is not running.".into()),
                        }
                    });
                }
            },
            form: form(),
            on_new_room: move |_| {
                spawn(async move {
                    let boards = all_board_slugs().await;
                    match load_profiles().await {
                        Ok(p) => form.set(Some(roomform::RoomForm::blank(p).with_existing_boards(boards))),
                        Err(e) => notice.set(Some(format!("Could not load profiles. Technical: {e}"))),
                    }
                });
            },
            on_import: move |_| {
                let Some(key) = selected().and_then(|k| k.strip_prefix("mirror:").map(str::to_string)) else { return };
                spawn(async move {
                    let boards = all_board_slugs().await;
                    match (mirror_room(&key).await, load_profiles().await) {
                        (Ok((name, room)), Ok(p)) => form.set(Some(roomform::RoomForm::from_mirror(&name, &room, p).with_existing_boards(boards))),
                        (Err(e), _) | (_, Err(e)) => notice.set(Some(format!("Could not copy the group. Technical: {e}"))),
                    }
                });
            },
            on_form: move |ev: roomform::FormEvent| form.with_mut(|f| {
                if let Some(f) = f {
                    f.apply(&ev)
                }
            }),
            on_form_cancel: move |_| form.set(None),
            on_form_submit: move |_| {
                let Some(mut f) = form() else { return };
                if f.busy {
                    return;
                }
                let plan = match roomform::plan(&f, &SystemClock.uuid()) {
                    Ok(p) => p,
                    Err(errs) => {
                        f.error = Some(errs.join(" • "));
                        form.set(Some(f));
                        return;
                    }
                };
                f.busy = true;
                form.set(Some(f));
                spawn(async move {
                    match create_room(&plan).await {
                        Ok(room_id) => {
                            form.set(None);
                            catalog_mut.restart();
                            keep_notice.set(true);
                            selected.set(Some(format!("hosted:{room_id}")));
                            let board_note = match (&plan.board, &plan.default_board) {
                                (Some((slug, _)), _) => format!(" Kanban '{slug}' made."),
                                (None, Some(slug)) => format!(" Uses Kanban '{slug}'."),
                                _ => String::new(),
                            };
                            notice.set(Some(format!("Room “{}” created.{}{}", plan.name, board_note, if plan.allow_sends { " Writing is on." } else { " Writing is off." })));
                        }
                        Err(e) => form.with_mut(|f| {
                            if let Some(f) = f {
                                f.busy = false;
                                if let Some(b) = e.board_created.clone() {
                                    // keep the board we made: the retry reuses it instead of clashing with it
                                    f.existing_boards.push(b.clone());
                                    f.created_board = Some(b);
                                }
                                f.error = Some(format!("Could not create the room. Technical: {}", e.message));
                            }
                        }),
                    }
                });
            },
            on_adopt: move |task: String| {
                if let Some(h) = handle() {
                    let id = begin(doing, ui::Target::Autopilot, "Adding the task", "Looking for it on the Kanban.");
                    spawn(async move {
                        let task = task.trim().to_string();
                        match h.adopt_card(&task).await {
                            Ok(r) => fail(doing, id, notice, observer_view::adopt_message(&task, &r)),
                            Err(_) => fail(doing, id, notice, "Autopilot is not running.".into()),
                        }
                    });
                }
            },
            on_resume_members: move |_| {
                if let Some(h) = handle() {
                    let id = begin(doing, ui::Target::Trouble, "Checking again", "Asking the members to try again.");
                    spawn(async move {
                        let _ = h.resume_members().await;
                        settle(doing, id, "Checking again", "The council tries again. If the problem is still there, it comes back here.", false, 30);
                    });
                }
            },
            on_continue: move |_| {
                if let Some(h) = handle() {
                    let by = observer_view::CONTINUE_BY;
                    let id = begin(doing, ui::Target::Rounds, "Adding rounds", &format!("Adding {by} more rounds."));
                    spawn(async move {
                        let _ = h.grant_rounds(by).await;
                        settle(doing, id, "Added", &format!("{by} more rounds. The council carries on."), true, 3);
                    });
                }
            },
            remove: remove(),
            on_remove_open: move |_| {
                let Some(room_id) = selected().and_then(|k| k.strip_prefix("hosted:").map(str::to_string)) else { return };
                let snap = handle().map(|h| h.snapshot());
                spawn(async move {
                    let (name, members, messages) = backend::room_facts(&room_id).await.unwrap_or_else(|| (String::new(), 0, 0));
                    let (armed, cards_running, sends_on) = match &snap {
                        Some(s) => (s.armed, observer_view::from_status(s).cards_running, s.sends_enabled),
                        None => (false, 0, false),
                    };
                    remove.set(Some(roomremove::RemoveForm { room_id, name, members, messages, armed, cards_running, sends_on, typed: String::new(), busy: false, error: None }));
                });
            },
            on_remove_typed: move |t: String| remove.with_mut(|r| {
                if let Some(r) = r {
                    r.typed = t;
                    r.error = None;
                }
            }),
            on_remove_cancel: move |_| remove.set(None),
            on_remove_confirm: move |_| {
                let Some(mut f) = remove() else { return };
                if !f.can_confirm() {
                    return;
                }
                f.busy = true;
                f.error = None;
                let (room_id, label) = (f.room_id.clone(), f.expected());
                remove.set(Some(f));
                spawn(async move {
                    match backend::remove_room(&room_id).await {
                        Ok(notes) => {
                            remove.set(None);
                            keep_notice.set(true);
                            selected.set(None);
                            catalog_mut.restart();
                            let extra = if notes.is_empty() { String::new() } else { format!(" Note: {}", notes.join("; ")) };
                            notice.set(Some(format!("Deleted “{label}”.{extra}")));
                        }
                        Err(e) => remove.with_mut(|r| {
                            if let Some(r) = r {
                                r.busy = false;
                                r.error = Some(format!("Could not delete the room. Technical: {e}"));
                            }
                        }),
                    }
                });
            },
            on_select: move |k| {
                form.set(None);
                remove.set(None);
                selected.set(Some(k))
            },
            on_arm: move |(chair, board): (String, String)| {
                if let Some(h) = handle() {
                    let id = begin(doing, ui::Target::Autopilot, "Starting", "Starting autopilot.");
                    spawn(async move {
                        // local state only: arming reads the log and binds the latest human request; it posts nothing
                        match h.arm(ArmRequest { chair, board, target: ArmTarget::LatestHuman }).await {
                            Ok(o) if !o.ok => fail(doing, id, notice, format!("Could not start. Nothing was sent. Technical: {}", o.hold.map_or("unknown reason", |h| h.as_str()))),
                            Ok(_) => settle(doing, id, "Started", "Autopilot is on.", true, 3),
                            Err(_) => fail(doing, id, notice, "Autopilot is not running.".into()),
                        }
                    });
                }
            },
            on_pause: move |_| {
                if let Some(h) = handle() {
                    let id = begin(doing, ui::Target::Autopilot, "Pausing", "Pausing autopilot.");
                    spawn(async move {
                        let _ = h.pause().await;
                        settle(doing, id, "Paused", "Nothing is sent until you continue.", true, 3);
                    });
                }
            },
            on_refresh: move |_| {
                if let Some(h) = handle() {
                    let id = begin(doing, ui::Target::Autopilot, "Checking", "Reading the room.");
                    spawn(async move {
                        let _ = h.refresh().await;
                        settle(doing, id, "Checked", "Up to date.", true, 2);
                    });
                }
            },
        }
    }
}

// ───────────────────────────── actions in progress ─────────────────────────────

static DOING_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// An action starts the moment it is clicked: its progress replaces the question and its buttons.
fn begin(mut doing: Signal<Option<ui::Doing>>, target: ui::Target, title: &str, text: &str) -> u64 {
    let id = DOING_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    doing.set(Some(ui::Doing {
        id,
        target,
        title: title.into(),
        text: text.into(),
        done: false,
    }));
    id
}

/// Show what happened (or what is going on now) and clear it after `grace` seconds, unless a newer action has taken over.
/// `done` = the result is in; otherwise the bar keeps moving until the room itself shows the outcome.
fn settle(
    mut doing: Signal<Option<ui::Doing>>,
    id: u64,
    title: &str,
    text: &str,
    done: bool,
    grace: u64,
) {
    doing.with_mut(|d| {
        if let Some(d) = d.as_mut().filter(|d| d.id == id) {
            d.title = title.into();
            d.text = text.into();
            d.done = done;
        }
    });
    spawn(async move {
        tokio::time::sleep(Duration::from_secs(grace)).await;
        if doing.peek().as_ref().is_some_and(|d| d.id == id) {
            doing.set(None);
        }
    });
}

/// The action did not work: the progress goes away, the buttons come back, and the notice says why.
fn fail(
    mut doing: Signal<Option<ui::Doing>>,
    id: u64,
    mut notice: Signal<Option<String>>,
    msg: String,
) {
    if doing.peek().as_ref().is_some_and(|d| d.id == id) {
        doing.set(None);
    }
    notice.set(Some(msg));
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
            Ok((lines, omitted)) => println!(
                "ok  {:?} {:<40} lines={} omitted={:?}",
                g.source,
                g.name,
                lines.len(),
                omitted
            ),
            Err(e) => {
                bad += 1;
                println!("ERR {} -> {e}", g.name)
            }
        }
    }
    // observation service on the first hosted room
    if let Some(g) = c
        .groups
        .iter()
        .find(|g| g.source == pp_contracts::GroupSource::Hosted)
    {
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
                let out = h
                    .arm(ArmRequest {
                        chair: String::new(),
                        board: std::env::var("PP_SMOKE_BOARD").unwrap_or_default(),
                        target: ArmTarget::LatestHuman,
                    })
                    .await;
                let _ = h.refresh().await;
                tokio::time::sleep(Duration::from_millis(1500)).await;
                let s = h.snapshot();
                let view = observer_view::from_status(&s);
                println!(
                    "ok  service room={room} observed={ready} arm_ok={:?} armed={} sends_enabled={} last={} outstanding={:?} ownership={:?}",
                    out.as_ref().map(|o| o.ok).ok(), s.armed, s.sends_enabled, s.last_outcome, s.outstanding, s.ownership
                );
                println!("    headline: {}", view.headline);
                println!(
                    "    board={:?} link_marker={:?} cards={:?} boards_known={:?}",
                    view.board,
                    view.link_marker.is_some(),
                    view.tasks,
                    c.boards
                );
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
    if args
        .iter()
        .any(|a| a == "--install-autostart" || a == "--remove-autostart")
    {
        let agents = autostart::agents_dir();
        if args.iter().any(|a| a == "--remove-autostart") {
            return Some(match autostart::remove(&agents) {
                Ok(true) => {
                    println!("removed {}", autostart::plist_path(&agents).display());
                    0
                }
                Ok(false) => {
                    println!("autostart was not installed");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            });
        }
        let exe = std::env::current_exe()
            .and_then(|p| p.canonicalize())
            .unwrap_or_default();
        return Some(match autostart::install(&agents, &exe, &dir.join("logs")) {
            Ok(p) => {
                println!("wrote {}\nstarts hidden in the tray at your next login (undo: pp-app --remove-autostart)", p.display());
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        });
    }
    let get = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if args
        .iter()
        .any(|a| a == "--show-sends" || a == "--show-config")
    {
        let l = pp_daemon::config::load(&dir);
        println!(
            "data dir: {}\nsend allowlist: {:?}{}\nsoft round limit: {}\nnotifications: {}\nask convention: {}\nbriefing convention: {}",
            dir.display(),
            l.config.send_allowlist,
            if l.corrupt { "  (config.json is CORRUPT — treated as defaults)" } else { "" },
            l.config.soft_round_limit.map(|n| n.to_string()).unwrap_or_else(|| "off (unlimited)".into()),
            if l.config.notifications { "on" } else { "off" },
            if l.config.ask_convention { "on" } else { "off" },
            if l.config.briefing_convention { "on" } else { "off" }
        );
        return Some(0);
    }
    for (flag, what) in [
        ("--round-limit", "round"),
        ("--notifications", "notif"),
        ("--ask-convention", "ask"),
        ("--briefing-convention", "brief"),
    ] {
        if let Some(i) = args.iter().position(|a| a == flag) {
            let Some(v) = args.get(i + 1).map(String::as_str) else {
                eprintln!(
                    "usage: pp-app {flag} <{}>",
                    if what == "round" { "N|off" } else { "on|off" }
                );
                return Some(2);
            };
            let mut cfg = pp_daemon::config::load(&dir).config;
            let note = format!("{flag} {v} by owner via CLI at {}", SystemClock.now_ms());
            match (what, v) {
                ("round", "off") => cfg.soft_round_limit = None,
                ("round", n) => match n.parse::<u32>() {
                    Ok(n) if n >= 1 => cfg.soft_round_limit = Some(n),
                    _ => {
                        eprintln!("round limit must be a whole number >= 1, or 'off'");
                        return Some(2);
                    }
                },
                ("ask", "on") => cfg.ask_convention = true,
                ("ask", "off") => cfg.ask_convention = false,
                ("brief", "on") => cfg.briefing_convention = true,
                ("brief", "off") => cfg.briefing_convention = false,
                ("notif", "on") => cfg.notifications = true,
                ("notif", "off") => cfg.notifications = false,
                _ => {
                    eprintln!("notifications must be 'on' or 'off'");
                    return Some(2);
                }
            }
            cfg.notes.push(note.clone());
            cfg.version = 1;
            return Some(match cfg.save(&dir) {
                Ok(()) => {
                    println!("{note}\n(takes effect the next time the app starts)");
                    0
                }
                Err(e) => {
                    eprintln!("could not save config: {e}");
                    1
                }
            });
        }
    }
    let (flag, allow) = if args.iter().any(|a| a == "--allow-sends") {
        ("--allow-sends", true)
    } else if args.iter().any(|a| a == "--deny-sends") {
        ("--deny-sends", false)
    } else {
        return None;
    };
    let Some(room) = get(flag) else {
        eprintln!("usage: pp-app {flag} <room_id>");
        return Some(2);
    };
    let mut cfg = pp_daemon::config::load(&dir).config;
    let note = format!(
        "{} {} by owner via CLI at {}",
        if allow { "ALLOW" } else { "DENY" },
        room,
        SystemClock.now_ms()
    );
    if allow {
        cfg.allow(&room, &note)
    } else {
        cfg.deny(&room, &note)
    }
    match cfg.save(&dir) {
        Ok(()) => {
            println!(
                "{note}\nallowlist now: {:?}\n(takes effect the next time the app starts)",
                cfg.send_allowlist
            );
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
    if args.iter().any(|a| a == "--notify-test") {
        match notifier::show("Konklav — test", "If you can read this, notifications work.") {
            Ok(()) => println!("notification sent via osascript (check the top-right of your screen / Notification Centre)"),
            Err(e) => {
                eprintln!("notification failed: {e}");
                std::process::exit(1);
            }
        }
        std::process::exit(0);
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
    if let Some(i) = args.iter().position(|a| a == "--fmt-time") {
        // diagnostic: how a unix timestamp is shown in this device's time zone (TZ env respected)
        let t: f64 = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(0.0);
        println!("{}  [{}]", ui::fmt_time(t), ui::fmt_time_full(t));
        std::process::exit(0);
    }
    if let Some(i) = args.iter().position(|a| a == "--explain") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(explain_cli(&room));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--digest") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(digest_cli(&room));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--m13-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(m13_live(&room));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--m12-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(m12_live(&room));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--m11-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let fault = args.get(i + 2).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(m11_live(&room, &fault));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--m10-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(m10_live(&room));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--m9-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(m9_live(&room));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--m8-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let board = args.get(i + 2).cloned().unwrap_or_default();
        let real_card = args.get(i + 3).cloned();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(m8_live(&room, &board, real_card));
        kill_backend();
        drop(rt);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--m7-live") {
        let room = args.get(i + 1).cloned().unwrap_or_default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let board = args.get(i + 2).cloned().unwrap_or_default();
        let code = rt.block_on(m7_live(&room, &board));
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
            eprintln!(
                "Konklav is already running ({why}); {} Not starting a second copy.",
                if raised {
                    "asked it to show its window."
                } else {
                    "could not reach its window."
                }
            );
            std::process::exit(0);
        }
        eprintln!("Konklav could not take its instance lock: {why}");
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
                        .with_title("Konklav")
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
        eprintln!(
            "REFUSED: '{room}' is not in this data dir's send allowlist ({}). Nothing was sent.",
            data_dir().display()
        );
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
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let s = h.snapshot();
    log(&format!(
        "service up: sends_enabled={} ownership={:?}",
        s.sends_enabled, s.ownership
    ));
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let request = "Konklav M4 test. Each of you: reply in ONE short sentence saying who you are and what you would check first before declaring this test room healthy. Chair: after the continuation question arrives, declare completion with the exact token line it asks for.";
    let id = format!("pp-compose-{}", SystemClock.uuid());
    match h.compose(&id, request).await {
        Ok(ComposeOutcome::Sent(a)) => log(&format!(
            "composed human request: event {} seq {}",
            a.event_id, a.seq
        )),
        other => {
            eprintln!("compose failed: {other:?}");
            return 1;
        }
    }
    let arm = h
        .arm(ArmRequest {
            chair: "m-chair".into(),
            board: String::new(),
            target: ArmTarget::LatestHuman,
        })
        .await;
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
        let line = format!(
            "armed={} reason={:?} cursor={} pending={} last={} err={:?}",
            s.armed,
            s.disarm_reason,
            s.room_cursor,
            s.pending,
            s.last_outcome,
            s.last_error
                .as_deref()
                .map(|e| e.chars().take(60).collect::<String>())
        );
        if line != last_line {
            log(&line);
            last_line = line;
        }
        if s.disarm_reason == Some(pp_core::model::DisarmReason::ChairDone) {
            verdict = "chair_done";
            break;
        }
        if seen_roots.len() >= 2
            && s.outstanding
                .as_ref()
                .is_some_and(|(_, o)| *o == RootOutcome::Accepted)
            && s.pending == 0
        {
            // two roots issued: enough evidence; do not let the loop run on
            verdict = "max_roots_reached";
            break;
        }
    }
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    log(&format!(
        "verdict={verdict} roots={} stop={:?}",
        seen_roots.len(),
        stop.ok()
    ));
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
    c.arg("kanban")
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut ch = c.spawn().map_err(|e| e.to_string())?;
    if let Some(t) = stdin {
        ch.stdin
            .take()
            .unwrap()
            .write_all(t.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let o = ch.wait_with_output().map_err(|e| e.to_string())?;
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    if o.status.success() {
        Ok(out)
    } else {
        Err(format!("{} {}", out, String::from_utf8_lossy(&o.stderr)))
    }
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
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let s = h.snapshot();
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let request = "Konklav board test. Each member: reply in ONE short sentence on what you would verify first. Chair: a Kanban card with the result of a check is on its way. Do NOT declare this finished until the card result has been given to you in a later message.";
    let id = format!("pp-compose-{}", SystemClock.uuid());
    match h.compose(&id, request).await {
        Ok(ComposeOutcome::Sent(a)) => log(&format!("composed request seq {}", a.seq)),
        other => {
            eprintln!("compose failed: {other:?}");
            return 1;
        }
    }
    let arm = h
        .arm(ArmRequest {
            chair: "m-chair".into(),
            board: board.into(),
            target: ArmTarget::LatestHuman,
        })
        .await;
    log(&format!("arm ok={:?}", arm.as_ref().map(|o| o.ok)));
    let s = h.snapshot();
    let view = observer_view::from_status(&s);
    let Some(marker) = view.link_marker.clone() else {
        eprintln!("no link marker (board not selected?)");
        return 1;
    };
    log(&format!("board={:?}  link line: {marker}", s.board));
    let body = format!("Owner-approved live test card for Konklav (unassigned; nothing should run it).\n\n{marker}\n");
    let created = match kanban_cli(
        &[
            "--board",
            board,
            "create",
            "PP live test card (safe to archive)",
            "--body-file",
            "-",
            "--json",
        ],
        Some(&body),
    ) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("card create failed: {e}");
            return 1;
        }
    };
    let task_id = serde_json::from_str::<serde_json::Value>(&created)
        .ok()
        .and_then(|v| v.get("id").and_then(|x| x.as_str()).map(str::to_string))
        .or_else(|| {
            created
                .split_whitespace()
                .find(|w| w.starts_with("t_"))
                .map(str::to_string)
        });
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
        let line = format!(
            "armed={} reason={:?} cursor={} pending={} last={} cards={:?} err={:?}",
            s.armed,
            s.disarm_reason,
            s.room_cursor,
            s.pending,
            s.last_outcome,
            s.tasks
                .iter()
                .map(|t| (t.id.clone(), t.status.clone()))
                .collect::<Vec<_>>(),
            s.last_error
                .as_deref()
                .map(|e| e.chars().take(60).collect::<String>())
        );
        if line != last_line {
            log(&line);
            last_line = line;
        }
        if s.disarm_reason == Some(pp_core::model::DisarmReason::ChairDone) {
            verdict = if completed_at.is_some() {
                "chair_done_after_card"
            } else {
                "chair_done_BEFORE_card (card trigger not exercised)"
            };
            break;
        }
        // phase 2: root #1 issued and the room has been idle for 30 s -> complete the card
        if completed_at.is_none()
            && !roots.is_empty()
            && stable_since.elapsed() > Duration::from_secs(30)
        {
            match kanban_cli(
                &[
                    "--board",
                    board,
                    "complete",
                    &task_id,
                    "--result",
                    "PP live test: the check passed (synthetic result).",
                ],
                None,
            ) {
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
    log(&format!(
        "verdict={verdict} roots={} stop={:?}",
        roots.len(),
        stop.ok()
    ));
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
  function typeInput(el, text) {{
    const set = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set;
    set.call(el, text); el.dispatchEvent(new Event('input', {{bubbles: true}}));
  }}
  const bigWord = () => ($('.page .big') ?? $('.big'))?.textContent ?? '';
  // A room opens on its home (the summary). Messages, Tasks and Autopilot open from there; every page goes back to home.
  const home = () => document.querySelector('.page#statusbar') && !$('.msgs') && !$('#observer') && !$('#tasks');
  const goHome = async () => {{ if (!home()) {{ ($('#back-home') ?? $('#back-briefing'))?.click(); }} return await until(home); }};
  const goObserver = async () => {{ await goHome(); $('#open-observer')?.click(); return await until(() => $('#observer')); }};
  const goTasks = async () => {{ await goHome(); $('#open-tasks')?.click(); return await until(() => $('#tasks')); }};
  const goChat = async () => {{ if (!$('.msgs')) {{ await goHome(); $('#open-transcript')?.click(); }} return await until(() => $('.msgs')); }};
  const goSummary = async () => {{ await goChat(); $('#pin')?.click(); return await until(() => $('#briefing')); }};
  const aria = el => el?.getAttribute('aria-checked');
  const item = await until(() => [...document.querySelectorAll('li.item')].find(l => l.textContent.includes(NAME)));
  report('rail lists the throwaway room', item, item ? item.textContent.slice(0, 60) : 'not found');
  if (!item) {{ report('done', true); return; }}
  item.click();
  const room = await until(() => $('#open-observer') && home());
  report('selecting it opens its home, with autopilot status in the header', room && /Autopilot/.test($('#open-observer').textContent) && !/Summary/.test(document.querySelector('.page#statusbar .cap')?.textContent ?? ''), ($('#open-observer')?.textContent ?? '') + ' | ' + ($('#stat-line')?.textContent ?? ''));
  report('home offers Messages and Tasks', !!$('#open-transcript') && !!$('#open-tasks'), ($('#open-transcript')?.textContent ?? '') + ' / ' + ($('#open-tasks')?.textContent ?? ''));

  // the icons are really drawn by the webview (a sprite <use> that does not resolve shows nothing)
  const visible = [...document.querySelectorAll('svg.ic')].filter(x => {{ let e = x; while (e) {{ if (getComputedStyle(e).display === 'none') return false; e = e.parentElement; }} return true; }});
  const uses = visible.map(x => x.querySelector('use')).filter(Boolean);
  const resolved = uses.filter(u => document.getElementById((u.getAttribute('href') || '').slice(1)));
  const drawn = visible.filter(s => s.getBoundingClientRect().width > 0 && s.getBoundingClientRect().height > 0);
  report('every shown icon resolves in the sprite and takes up space', uses.length > 0 && resolved.length === uses.length && drawn.length === visible.length, uses.length + ' icons, ' + resolved.length + ' resolved, ' + drawn.length + ' sized');
  report('the stylesheet font is the embedded Courier Prime', document.fonts.check('16px "Courier Prime"'), '');
  const outlined = [...document.querySelectorAll('button, .room, .strip, .msg .tx, select, input, textarea')].filter(e => ['Top','Right','Bottom','Left'].filter(k => parseFloat(getComputedStyle(e)['border' + k + 'Width']) > 0).length >= 3);
  report('no rectangular outlines are drawn round buttons, bubbles, bands or fields', outlined.length === 0, outlined.slice(0, 3).map(e => e.className || e.tagName).join(','));
  report('nothing folds or unfolds anywhere', !document.querySelector('details, summary, [aria-expanded], .expand, .collapse'), '');

  // a question owns the screen: if there is one, its answers are one grid
  const ic3 = document.querySelector('.ic3');
  if (ic3) {{
    const tiles = [...ic3.querySelectorAll('.icap')].map(t => t.getBoundingClientRect());
    const near = (a, b) => Math.abs(a - b) < 1.5;
    report('Reply / Ignore / See message are equal tiles filling the answer column', tiles.length >= 2 && tiles.every(t => near(t.width, tiles[0].width) && near(t.top, tiles[0].top)) && near(tiles[0].left, ic3.getBoundingClientRect().left) && near(tiles[tiles.length - 1].right, ic3.getBoundingClientRect().right), tiles.map(t => Math.round(t.width)).join(','));
  }} else {{
    report('answer tiles (skipped: nothing asks you in this room right now)', true, '');
  }}

  // compose + send (the conversation)
  await goChat();
  // only the newest five messages are drawn; a plain bar at the top brings in five more
  const nmsg = () => document.querySelectorAll('.msgs .msg').length;
  const first = nmsg();
  const more = $('#more-messages');
  report('the conversation starts with only the newest 5 messages', first <= 5, first + ' shown');
  if (more) {{
    const top = document.querySelector('.msgs .msg').getBoundingClientRect().top;
    report('a plain Show 5 more bar sits above the oldest shown message and does not stick', /Show \d+ more/.test(more.textContent) && getComputedStyle(more).position !== 'sticky' && more.getBoundingClientRect().top < top, more.textContent);
    more.click();
    report('pressing it brings in five older messages', !!(await until(() => nmsg() === first + 5)), nmsg() + ' shown');
    const again = $('#more-messages');
    report('and the bar stays at the top while older messages remain', again ? again.getBoundingClientRect().top < document.querySelector('.msgs .msg').getBoundingClientRect().top : first + 5 >= 0, again ? again.textContent : 'none left');
  }} else {{
    report('Show 5 more (skipped: 5 or fewer messages in this room)', true, '');
  }}
  report('writing is shown as ON (allowlisted): the compose box is there', await until(() => $('#compose')), $('#compose') ? 'compose box present' : 'compose box missing');
  report('Send is not drawn while the draft is empty', !$('#send'), '');
  type($('#compose'), 'Konklav UI self-test: please reply with one short word.');
  const enabled = await until(() => $('#send'));
  report('typing makes Send appear', enabled, '');
  $('#send').click();
  const sent = await until(() => $('#notice')?.textContent.includes('Sent'));
  const sentNode = $('#notice');
  report('Send posts and shows "Sent."', sent, $('#notice')?.textContent ?? 'no notice');
  report('draft cleared after send', await until(() => $('#compose').value === ''), '');
  report('the sent message appears at the bottom of the conversation', !!(await until(() => {{ const m = $('.msgs'); const last = [...m.querySelectorAll('.msg')].pop(); return last && last.textContent.includes('UI self-test: please reply'); }})), '');

  // the summary is one tap from the pinned line
  const screenBefore = $('.screen');
  report('the pinned line opens the summary', await goSummary(), bigWord());
  report('a screen change makes a fresh screen node, and its entrance animation is defined', !!screenBefore && !!$('.screen') && screenBefore !== $('.screen') && getComputedStyle($('.page').firstElementChild).animationName !== 'none', getComputedStyle($('.page').firstElementChild).animationName);
  report('the summary names the state in one word and shows what the app knows or the Chair wrote', await until(() => bigWord().length > 1 && ($('#briefing-summary') || $('#briefing-rules'))), bigWord() + ' | ' + ($('#briefing-summary')?.textContent ?? ($('#briefing-rules')?.textContent ?? 'none')).slice(0, 80));
  // Ask for an update is one click that acts at once, so it is never clicked here: that would really message the Chair.
  const ask = $('#briefing-ask');
  report('Ask for an update is a single button with no confirm step' + (ask ? '' : ' (not offered in this room right now)'), !$('#briefing-confirm') && !$('#briefing-yes') && !$('#briefing-no'), $('#briefing-why')?.textContent ?? '');
  report('no confirm step exists anywhere on the screen', !document.querySelector('.confirm, #confirm-box, #retry-confirm, #briefing-confirm'), '');
  report('no conversation filters are drawn (the app decides what matters)', !$('#filters') && document.querySelectorAll('.fchip').length === 0, '');
  report('Messages opens the conversation and Back returns home', await goChat() && await goHome(), '');
  await goChat();
  const autos = document.querySelectorAll('.msg.auto').length;
  report('app rounds are shown in full, nothing folds', document.querySelectorAll('.msg.auto > .tx').length === autos && !document.querySelector('.expand, .collapse, details, [aria-expanded]'), autos + ' app rounds');

  // autopilot: controls, then the Start sheet with the Kanban picker
  report('Autopilot opens as its own screen', await goObserver(), bigWord());
  report('Stop the council is present (writing on)', $('#stop'), '');
  $('#arm').click();
  report('Start opens a sheet with Chair and Kanban', await until(() => $('#arm-sheet') && $('#chair') && $('#board')), '');
  const sel = $('#board');
  report('the Kanban picker lists the boards', sel && [...sel.options].some(o => o.value === 'default'), sel ? [...sel.options].map(o => o.value).join(',') : 'missing');
  pick(sel, 'default');
  await sleep(300);
  report('Kanban selection sticks', $('#board').value === 'default', $('#board').value);
  report('Chair defaults to the room chair', $('#chair').value && $('#chair').value.length > 0, $('#chair').value);
  $('#arm-confirm').click();
  const armed = await until(() => $('#pause') && !$('#arm') && !$('#arm-sheet'));
  report('Start -> Pause button replaces Start', armed, bigWord() + ' | ' + ($('#notice')?.textContent ?? 'no notice') + ' | ' + ($('#observer-details')?.textContent ?? '').slice(0, 300));
  report('the state word reads On once started', armed ? await until(() => bigWord() === 'On') : true, bigWord());
  await goTasks();
  const marker = await until(() => $('#link-marker')?.textContent.includes('"board":"default"'));
  report('the task link shows the chosen Kanban', marker, $('#link-marker')?.textContent.slice(0, 90) ?? 'none');

  // Everything below needs a started room. If Start was refused (the notice says why) the steps are reported as SKIPPED, never as passed.
  if (armed) {{
  await goTasks();
  report('Add a task is offered when started with a Kanban', !!$('#adopt-id'), '');
  report('Add task is not drawn while the box is empty', !$('#adopt'), '');
  typeInput($('#adopt-id'), 'nonsense');
  await sleep(200);
  report('Add task appears once something is typed', await until(() => $('#adopt')), '');
  $('#adopt').click();
  report('a non-task id is explained, not sent', await until(() => /not a task id/.test($('#notice')?.textContent ?? '')), $('#notice')?.textContent ?? 'no notice');
  typeInput($('#adopt-id'), 't_deadbeef');
  await sleep(200);
  $('#adopt').click();
  report('an unknown task id says not found', await until(() => /not found on this Kanban/.test($('#notice')?.textContent ?? ''), 20000), $('#notice')?.textContent ?? 'no notice');
  report('nothing was added', !document.querySelector('.obs-card') || !/deadbeef/.test(document.querySelector('.obs-card').textContent), '');

  await goObserver();
  $('#refresh').click();
  await sleep(1500);
  report('Check now keeps the screen alive', $('#observer') && $('#pause'), '');

  // pause, then continue, then stop (stop turns autopilot off: reason user_stop)
  $('#pause').click();
  const paused = await until(() => $('#arm') && !$('#pause'));
  report('Pause -> Continue button returns, the word reads Paused', paused && bigWord() === 'Paused' && /Continue/.test($('#arm').textContent), bigWord() + ' | ' + ($('#arm')?.textContent ?? ''));
  $('#arm').click();
  await until(() => $('#arm-confirm'));
  $('#arm-confirm').click();
  report('Continue works', await until(() => $('#pause') && !$('#arm')), bigWord());
  $('#stop').click();
  const stopped = await until(() => /^Stop(ped| sent)/.test($('#notice')?.textContent ?? ''), 30000);
  report('Stop the council reports the result', stopped, $('#notice')?.textContent ?? 'no notice');
  report('Stop turns autopilot off: Start again, word Stopped', await until(() => $('#arm') && !$('#pause') && bigWord() === 'Stopped' && /Start again/.test($('#arm').textContent)), bigWord());
  }} else {{
  report('add task / check now / pause / continue / stop (SKIPPED: Start was refused in this room)', true, 'SKIPPED - ' + ($('#notice')?.textContent ?? 'no notice'));
  }}

  // ---- room creation form: Create is drawn only while the form is valid; the first problem stands in its place ----
  const RN = 'UI selftest room (auto-removed)';
  $('#new-room').click();
  report('+ New room opens the form', await until(() => $('#roomform')), '');
  typeInput($('#rf-name'), RN);
  report('an empty member list is explained, and Create is not offered', await until(() => /at least one member/.test($('#rf-problem')?.textContent ?? '') && !$('#rf-create')), $('#rf-problem')?.textContent ?? 'no hint');
  $('#rf-add').click(); $('#rf-add').click();
  const profs = await until(() => document.querySelectorAll('.rf-profile').length === 2 && document.querySelectorAll('.rf-profile'));
  report('Add member adds rows', profs, '');
  report('a member without a profile is explained', await until(() => /pick a profile/.test($('#rf-problem')?.textContent ?? '') && !$('#rf-create')), $('#rf-problem')?.textContent ?? '');
  pick(document.querySelectorAll('.rf-profile')[0], 'forge');
  pick(document.querySelectorAll('.rf-profile')[1], 'scout');
  await sleep(300);
  const hs = [...document.querySelectorAll('.rf-handle')].map(i => i.value);
  report('choosing a profile fills the @name', hs[0] === 'forge' && hs[1] === 'scout', hs.join(','));
  typeInput(document.querySelectorAll('.rf-handle')[0], 'chair');
  typeInput(document.querySelectorAll('.rf-display')[0], 'Chair (forge)');
  report('a Kanban is offered, ticked by default, named konklav-<room name>', aria($('#rf-makeboard')) === 'true' && $('#rf-boardslug')?.value === 'konklav-ui-selftest-room-auto-removed', $('#rf-boardslug')?.value ?? 'none');
  $('#rf-makeboard').click();
  report('unticking hides the Kanban name', await until(() => aria($('#rf-makeboard')) === 'false' && !$('#rf-boardslug')), '');
  report('writing is unticked by default', aria($('#rf-allow')) === 'false', '');
  $('#rf-allow').click();
  report('the owner can tick it', await until(() => aria($('#rf-allow')) === 'true'), '');
  report('once valid, Create is offered', await until(() => $('#rf-create') && !$('#rf-problem')), $('#rf-problem')?.textContent ?? '');
  $('#rf-create').click();
  const made = await until(() => !$('#roomform') && [...document.querySelectorAll('li.item')].find(l => l.textContent.includes(RN)), 40000);
  report('Create makes the room, closes the form and lists it', made, made ? made.textContent.slice(0, 60) : ($('#rf-error')?.textContent ?? 'timeout'));
  report('the new room opens on its home', await until(() => home()), '');
  await goChat();
  report('the new room has the compose box (writing was allowed in the form)', await until(() => $('#compose')), '');
  await goObserver();
  $('#arm').click();
  report('Chair defaults to the member labelled chair', await until(() => $('#chair')?.value === 'm-chair'), $('#chair')?.value);
  $('#arm-cancel').click();
  report('creation notice survives the selection', await until(() => /created/.test($('#notice')?.textContent ?? '')), $('#notice')?.textContent ?? 'no notice');
  report('a new notice is a fresh node, so it arrives instead of changing silently', !!sentNode && !!$('#notice') && sentNode !== $('#notice'), '');

  // ---- copy a Desktop group ----
  const dg = await until(() => [...document.querySelectorAll('li.item')].find(l => l.textContent.includes('Patch Parliament Throwaway Room')));
  report('the Desktop throwaway group is listed', dg, '');
  if (dg) {{
    dg.click();
    report('a Desktop group offers Make a copy', await until(() => $('#import-room') && /Make a copy/.test($('#import-room').textContent)), $('#import-room')?.textContent ?? '');
    $('#import-room').click();
    report('Make a copy opens the prefilled form', await until(() => $('#roomform') && /Copy/.test($('#roomform .formh')?.textContent ?? '')), $('#roomform .formh')?.textContent ?? '');
    report('the copy says it starts empty', /starts empty/.test($('#roomform')?.textContent ?? ''), '');
    const rows = document.querySelectorAll('.rf-member').length;
    report('the copy carries the members over', rows >= 1, rows + ' members');
    typeInput($('#rf-name'), RN + ' import');
    report('the copy form offers a Kanban too, following the new name', await until(() => $('#rf-boardslug')?.value === 'konklav-ui-selftest-room-auto-removed-import'), $('#rf-boardslug')?.value ?? 'none');
    // an archived board keeps its slug forever, so earlier runs' boards clash with the default: use a fresh slug each run
    const SLUG = 'konklav-ui-selftest-room-auto-removed-import-' + Date.now().toString(36);
    typeInput($('#rf-boardslug'), SLUG);
    report('a name that clashes with an existing Kanban is refused before anything is created', await (async () => {{ typeInput($('#rf-boardslug'), 'default'); return !!(await until(() => /already exists/.test($('#rf-board-problem')?.textContent ?? '') && !$('#rf-create'))); }})(), $('#rf-board-problem')?.textContent ?? 'no message');
    typeInput($('#rf-boardslug'), SLUG);
    await until(() => !$('#rf-board-problem') && $('#rf-create'));
    $('#rf-create').click();
    const made2 = await until(() => !$('#roomform') && [...document.querySelectorAll('li.item')].find(l => l.textContent.includes(RN + ' import')), 40000);
    report('copying creates a room', made2, made2 ? '' : ($('#rf-error')?.textContent ?? 'timeout'));
    await goChat();
    report('writing stays OFF for a copy unless ticked: no compose box, and the room says so', await until(() => !$('#compose') && [...document.querySelectorAll('.tag')].some(t => /Can.t write/.test(t.textContent))), 'compose=' + !!$('#compose') + ' msgs=' + !!$('.msgs') + ' tags=' + [...document.querySelectorAll('.tag')].map(t => t.textContent).join(',') + ' bar=' + (document.querySelector('.bar')?.textContent ?? ''));
    report('the notice names the Kanban that was made', await until(() => ($('#notice')?.textContent ?? '').includes("Kanban '" + SLUG + "'"), 20000), $('#notice')?.textContent ?? 'no notice');
    await goObserver();
    $('#arm').click();
    report('the new Kanban is pre-selected in the Start sheet', await until(() => $('#board')?.value === SLUG, 20000), $('#board')?.value ?? 'no picker');
    $('#arm-cancel').click();
    // delete the copy again, through the UI, with the typed confirmation
    $('#remove-room').click();
    report('Delete opens a confirmation that states the consequences and offers no confirm yet', await until(() => $('#remove-box') && !$('#remove-confirm') && /can.t be undone/.test($('#remove-consequences')?.textContent ?? '')), '');
    typeInput($('#remove-typed'), 'some other name');
    await sleep(300);
    report('a wrong name keeps the confirm button away', !$('#remove-confirm'), '');
    $('#remove-cancel').click();
    report('Cancel closes the confirmation and deletes nothing', await until(() => !$('#remove-box') && [...document.querySelectorAll('li.item')].some(l => l.textContent.includes(RN + ' import'))), '');
    $('#remove-room').click();
    await until(() => $('#remove-typed'));
    typeInput($('#remove-typed'), RN + ' import');
    report('the exact name offers the button', await until(() => $('#remove-confirm')), '');
    $('#remove-confirm').click();
    report('the room leaves the list and the notice says it was deleted', await until(() => ![...document.querySelectorAll('li.item')].some(l => l.textContent.includes(RN + ' import')) && /Deleted/.test($('#notice')?.textContent ?? ''), 40000), $('#notice')?.textContent ?? 'no notice');
  }}
  $('#new-room').click();
  report('Cancel closes the form', await until(() => $('#roomform')) && ($('#rf-cancel').click(), await until(() => !$('#roomform'))), '');
}} catch (e) {{ report('script error', false, e); }}
report('done', true);
"#
    )
}

fn board_task_ids(board: &str) -> Vec<String> {
    kanban_cli(&["--board", board, "list", "--json"], None)
        .ok()
        .and_then(|o| serde_json::from_str::<serde_json::Value>(&o).ok())
        .and_then(|v| {
            v.as_array().map(|a| {
                a.iter()
                    .filter_map(|t| t.get("id").and_then(|x| x.as_str()).map(str::to_string))
                    .collect()
            })
        })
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
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let s = h.snapshot();
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let before_ids = board_task_ids(board);
    log(&format!(
        "board has {} tasks before the test",
        before_ids.len()
    ));
    let request = "Konklav multi-card test. Each member: reply in ONE short sentence on what you would verify first. Do NOT create any Kanban cards for this test; the owner creates them. Chair: do not declare completion until told so.";
    let id = format!("pp-compose-{}", SystemClock.uuid());
    if !matches!(h.compose(&id, request).await, Ok(ComposeOutcome::Sent(_))) {
        eprintln!("compose failed");
        return 1;
    }
    let arm = h
        .arm(ArmRequest {
            chair: "m-chair".into(),
            board: board.into(),
            target: ArmTarget::LatestHuman,
        })
        .await;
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
            lines
                .iter()
                .filter(|l| l.is_user && l.text.starts_with("Konklav continuation"))
                .map(|l| l.text.clone())
                .collect()
        };
        let lines = load_transcript(format!("hosted:{room}"))
            .await
            .map(|(l, _)| l)
            .unwrap_or_default();
        root_texts = user_roots(&lines);
        // only count roots posted after this run started: the throwaway room holds older roots
        let fresh: Vec<&String> = root_texts
            .iter()
            .filter(|t| t.contains(&s.goal_id.clone().unwrap_or_default()))
            .collect();
        roots = fresh.len();
        match phase {
            0 if roots >= 1 => {
                let link_line = fresh[0]
                    .lines()
                    .find(|l| l.starts_with("Konklav-Link:"))
                    .unwrap_or("")
                    .to_string();
                log(&format!(
                    "root #1 posted; link line inside it: {}",
                    if link_line.is_empty() {
                        "MISSING".into()
                    } else {
                        link_line.clone()
                    }
                ));
                if link_line.is_empty() {
                    verdict = "no_link_line_in_root";
                    break;
                }
                let body = format!("Owner-approved live multi-card test card (unassigned; nothing should run it).\n\n{link_line}\n");
                for name in ["PP multi A", "PP multi B", "PP multi C"] {
                    match kanban_cli(
                        &[
                            "--board",
                            board,
                            "create",
                            &format!("{name} (safe to archive)"),
                            "--body-file",
                            "-",
                            "--json",
                        ],
                        Some(&body),
                    ) {
                        Ok(o) => {
                            let id =
                                serde_json::from_str::<serde_json::Value>(&o)
                                    .ok()
                                    .and_then(|v| {
                                        v.get("id").and_then(|x| x.as_str()).map(str::to_string)
                                    });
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
                    let _ = kanban_cli(
                        &[
                            "--board",
                            board,
                            "complete",
                            id,
                            "--result",
                            "multi-card test: synthetic result",
                        ],
                        None,
                    );
                }
                phase = 2;
            }
            2 if roots >= 2 => {
                log("root #2 posted");
                // complete C right away, while the room is still busy with root #2
                let _ = kanban_cli(
                    &[
                        "--board",
                        board,
                        "complete",
                        &cards[2],
                        "--result",
                        "multi-card test: synthetic result",
                    ],
                    None,
                );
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
    log(&format!(
        "verdict={verdict} roots={roots} stop={:?}",
        stop.ok()
    ));
    // evidence from the room: which results does each root name?
    let goal = h.snapshot().goal_id.unwrap_or_default();
    let lines = load_transcript(format!("hosted:{room}"))
        .await
        .map(|(l, _)| l)
        .unwrap_or_default();
    let fresh: Vec<String> = lines
        .iter()
        .filter(|l| {
            l.is_user && l.text.starts_with("Konklav continuation") && l.text.contains(&goal)
        })
        .map(|l| l.text.clone())
        .collect();
    let _ = root_texts;
    let mut ok = verdict == "three_roots" && fresh.len() == 3 && cards.len() == 3;
    for (i, t) in fresh.iter().enumerate() {
        let milestones: Vec<&str> = t
            .lines()
            .filter(|l| l.starts_with("- task ") && l.contains(" completed (event"))
            .collect();
        println!(
            "root #{}: {} bytes, milestones: {:?}",
            i + 1,
            t.len(),
            milestones
        );
    }
    if ok {
        let m = |i: usize, id: &str| {
            fresh[i]
                .lines()
                .any(|l| l.starts_with(&format!("- task {id} completed")))
        };
        let r2_ok = m(1, &cards[0]) && m(1, &cards[1]) && !m(1, &cards[2]);
        let r3_ok = m(2, &cards[2]) && !m(2, &cards[0]) && !m(2, &cards[1]);
        println!("root #2 names A and B (and not C): {r2_ok}\nroot #3 names only C: {r3_ok}");
        ok = r2_ok && r3_ok;
    }
    // cleanup: archive our cards and anything else that appeared on the board during the run
    let after = board_task_ids(board);
    let mut extra: Vec<String> = after
        .into_iter()
        .filter(|i| !before_ids.contains(i))
        .collect();
    for c in &cards {
        if !extra.contains(c) {
            extra.push(c.clone());
        }
    }
    for id in &extra {
        let who = if cards.contains(id) {
            "test card"
        } else {
            "EXTRA card created during the run (by the council?)"
        };
        match kanban_cli(&["--board", board, "archive", id], None) {
            Ok(o) => log(&format!("archived {who} {id}: {}", o.trim())),
            Err(e) => log(&format!("ARCHIVE FAILED {id}: {e}")),
        }
    }
    println!("M6 RESULT: {}", if ok { "PASS" } else { "FAIL" });
    shutdown_services().await;
    (!ok) as i32
}

/// Self-test cleanup: remove ONLY the rooms the UI self-test itself created (fixed id prefix), so repeated runs
/// do not pile rooms up in your Hermes. Disbanding is permanent, hence the strict prefix.
async fn selftest_cleanup() {
    const PREFIX: &str = "pp-ui-selftest-room-auto-removed-";
    let Ok(b) = backend().await else { return };
    let rooms = b.client.groups_list().await.unwrap_or_default();
    let mut n = 0;
    for r in rooms
        .iter()
        .filter(|r| r.room_id.starts_with(PREFIX) && r.disbanded_at.is_none())
    {
        if b.client.groups_disband(&r.room_id).await.is_ok() {
            n += 1;
        }
    }
    println!("cleanup: disbanded {n} self-test room(s)");
    // boards the self-test created through the form (archived, never deleted)
    let kb = pp_hermes::kanban::KanbanBoardPort::new(&b.http_base, &b.token, None);
    let mut nb = 0;
    for slug in kb
        .list_boards()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.starts_with("konklav-ui-selftest-room-auto-removed"))
    {
        if kb.archive_board(&slug).await.is_ok() {
            nb += 1;
        }
    }
    println!("cleanup: archived {nb} self-test board(s)");
}

/// `pp-app --m7-live <room_id> <board>`: live SOFT ROUND LIMIT test in ONE allowlisted hosted room. Needs a
/// throwaway PP_DATA_DIR with `--round-limit 1`. Root #1 is allowed; then one owner card (unassigned, archived at
/// the end) is created with the link line taken from root #1 and completed: that result must be HELD by the limit
/// (nothing sent while held, trigger kept); "Continue" must then let exactly one root out, naming the card.
async fn m7_live(room: &str, board: &str) -> i32 {
    if room.is_empty() || board.is_empty() {
        eprintln!("usage: pp-app --m7-live <room_id> <board>");
        return 2;
    }
    let cfg = pp_daemon::config::load(&data_dir()).config;
    if !send_allowed(room) || cfg.soft_round_limit != Some(1) {
        eprintln!("REFUSED: needs the room allowlisted and --round-limit 1 in this data dir. Nothing was sent.");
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
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let s = h.snapshot();
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let id = format!("pp-compose-{}", SystemClock.uuid());
    let request = "Konklav round-limit test. Each member: reply in ONE short sentence. Chair: do not declare completion.";
    if !matches!(h.compose(&id, request).await, Ok(ComposeOutcome::Sent(_))) {
        eprintln!("compose failed");
        return 1;
    }
    let _ = h
        .arm(ArmRequest {
            chair: "m-chair".into(),
            board: board.into(),
            target: ArmTarget::LatestHuman,
        })
        .await;
    log("armed with a limit of 1 round");
    let goal = h.snapshot().goal_id.unwrap_or_default();
    let roots = |goal: String| async move {
        load_transcript(format!("hosted:{room}"))
            .await
            .map(|(l, _)| {
                l.into_iter()
                    .filter(|x| {
                        x.is_user
                            && x.text.starts_with("Konklav continuation")
                            && x.text.contains(&goal)
                    })
                    .map(|x| x.text)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let mut card: Option<String> = None;
    let mut verdict = "timeout";
    let mut held_roots = 0usize;
    let mut after_hold = 0usize;
    let mut granted = false;
    let mut hold_seen_at = None::<std::time::Instant>;
    let mut mid_hold_snapshot = None::<(bool, usize, usize)>;
    while t0.elapsed() < Duration::from_secs(600) {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let rs = roots(goal.clone()).await;
        let s = h.snapshot();
        if card.is_none() && !rs.is_empty() {
            let line = rs[0]
                .lines()
                .find(|l| l.starts_with("Konklav-Link:"))
                .unwrap_or("")
                .to_string();
            log(&format!(
                "root #1 posted (link line present: {})",
                !line.is_empty()
            ));
            let body = format!("Owner-approved live test card (unassigned).\n\n{line}\n");
            let made = kanban_cli(
                &[
                    "--board",
                    board,
                    "create",
                    "PP round-limit card (safe to archive)",
                    "--body-file",
                    "-",
                    "--json",
                ],
                Some(&body),
            )
            .ok();
            card = made
                .and_then(|o| serde_json::from_str::<serde_json::Value>(&o).ok())
                .and_then(|v| v.get("id").and_then(|x| x.as_str()).map(str::to_string));
            let Some(c) = card.clone() else {
                verdict = "card_create_failed";
                break;
            };
            log(&format!("created card {c}; completing it"));
            let _ = kanban_cli(
                &[
                    "--board",
                    board,
                    "complete",
                    &c,
                    "--result",
                    "round-limit test: synthetic result",
                ],
                None,
            );
        }
        if s.limit_hit && hold_seen_at.is_none() {
            hold_seen_at = Some(std::time::Instant::now());
            held_roots = rs.len();
            log(&format!(
                "limit hit: rounds {} of {:?}; pending triggers {}; roots in room {}",
                s.rounds_used,
                s.rounds_cap,
                s.pending,
                rs.len()
            ));
        }
        if let Some(t) = hold_seen_at {
            if !granted && t.elapsed() > Duration::from_secs(75) {
                after_hold = rs.len();
                mid_hold_snapshot =
                    Some((h.snapshot().limit_hit, h.snapshot().pending, after_hold));
                log(&format!("after 75 s of holding: roots in room {after_hold}, still limit_hit={}, pending={}", h.snapshot().limit_hit, h.snapshot().pending));
                let _ = h.grant_rounds(1).await;
                granted = true;
                log("granted +1 round");
            }
        }
        if granted && rs.len() >= 2 {
            verdict = "second_root_after_grant";
            break;
        }
    }
    let rs = roots(goal.clone()).await;
    let named = card.as_ref().is_some_and(|c| {
        rs.get(1)
            .is_some_and(|t| t.contains(&format!("task {c} completed")))
    });
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    log(&format!(
        "verdict={verdict} roots={} second root names the card={named} stop={:?}",
        rs.len(),
        stop.ok()
    ));
    if let Some(c) = &card {
        match kanban_cli(&["--board", board, "archive", c], None) {
            Ok(o) => log(&format!("archived {c}: {}", o.trim())),
            Err(e) => log(&format!("ARCHIVE FAILED {c}: {e}")),
        }
    }
    let pass = verdict == "second_root_after_grant"
        && held_roots == 1
        && after_hold == 1
        && mid_hold_snapshot.is_some_and(|(hit, pending, _)| hit && pending >= 1)
        && rs.len() == 2
        && named;
    println!("M7 RESULT: {}", if pass { "PASS" } else { "FAIL" });
    shutdown_services().await;
    (!pass) as i32
}

/// `pp-app --m8-live <room_id> <board> [real_card_id]`: live ADOPT-A-CARD test in ONE allowlisted hosted room.
/// (a) optional READ-ONLY look at a real card (`last_wake_event`, nothing adopted); (b) compose + arm; (c) after root #1,
/// create ONE unassigned card WITHOUT the link line and complete it; (d) prove the app ignores it, then adopt it and expect
/// a root that names it; (e) pause, stop, archive the card.
async fn m8_live(room: &str, board: &str, real_card: Option<String>) -> i32 {
    use pp_core::ports::BoardPort;
    if room.is_empty() || board.is_empty() {
        eprintln!("usage: pp-app --m8-live <room_id> <board> [real_card_id]");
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
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let s = h.snapshot();
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let mut real_ok = true;
    if let Some(card) = real_card {
        let b = match backend().await {
            Ok(b) => b,
            Err(e) => {
                eprintln!("backend: {e}");
                return 1;
            }
        };
        let port = pp_hermes::kanban::KanbanBoardPort::new(
            &b.http_base,
            &b.token,
            Some(board.to_string()),
        );
        let t = port.read_task(&card).await;
        let e = port.last_wake_event(&card).await;
        log(&format!(
            "READ-ONLY real card {card}: task={:?} last_wake_event={:?}",
            t.as_ref().map(|t| t.as_ref().map(|t| (
                t.status.clone(),
                t.title.chars().take(50).collect::<String>()
            ))),
            e.as_ref()
                .map(|e| e.as_ref().map(|e| (e.id, e.kind.clone())))
        ));
        real_ok = matches!((&t, &e), (Ok(Some(t)), Ok(Some(e))) if t.status == "done" && e.kind == "completed");
        log(&format!(
            "real card is done with a completed event: {real_ok}"
        ));
    }
    let id = format!("pp-compose-{}", SystemClock.uuid());
    let request = "Konklav adopt-card test. Each member: reply in ONE short sentence. Do NOT create Kanban cards. Chair: do not declare completion.";
    if !matches!(h.compose(&id, request).await, Ok(ComposeOutcome::Sent(_))) {
        eprintln!("compose failed");
        return 1;
    }
    let _ = h
        .arm(ArmRequest {
            chair: "m-chair".into(),
            board: board.into(),
            target: ArmTarget::LatestHuman,
        })
        .await;
    log("armed");
    let goal = h.snapshot().goal_id.unwrap_or_default();
    let roots = |goal: String| async move {
        load_transcript(format!("hosted:{room}"))
            .await
            .map(|(l, _)| {
                l.into_iter()
                    .filter(|x| {
                        x.is_user
                            && x.text.starts_with("Konklav continuation")
                            && x.text.contains(&goal)
                    })
                    .map(|x| x.text)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    // wait for root #1
    while t0.elapsed() < Duration::from_secs(300) && roots(goal.clone()).await.is_empty() {
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    let first = roots(goal.clone()).await;
    if first.is_empty() {
        log("no root #1 in time");
        return 1;
    }
    log("root #1 posted");
    let made = kanban_cli(
        &[
            "--board",
            board,
            "create",
            "PP adopt-test card (safe to archive)",
            "--body-file",
            "-",
            "--json",
        ],
        Some("Owner-approved live test card (unassigned). Deliberately has NO link line.\n"),
    )
    .ok();
    let Some(card) = made
        .and_then(|o| serde_json::from_str::<serde_json::Value>(&o).ok())
        .and_then(|v| v.get("id").and_then(|x| x.as_str()).map(str::to_string))
    else {
        log("card create failed");
        return 1;
    };
    let _ = kanban_cli(
        &[
            "--board",
            board,
            "complete",
            &card,
            "--result",
            "adopt test: synthetic result",
        ],
        None,
    );
    log(&format!("created + completed {card} (no link line)"));
    // (d1) invisible: 40 s later no root names it and nothing is tracked
    tokio::time::sleep(Duration::from_secs(40)).await;
    let named_before = roots(goal.clone()).await.iter().any(|t| t.contains(&card));
    let tracked_before = h.snapshot().tasks.iter().any(|t| t.id == card);
    log(&format!(
        "before adopt: tracked={tracked_before} named_in_a_root={named_before}"
    ));
    // (d2) adopt
    let r = h.adopt_card(&card).await;
    log(&format!("adopt -> {r:?}"));
    let adopted = matches!(
        &r,
        Ok(pp_core::runner::AdoptResult::Adopted {
            delivers_result: true,
            ..
        })
    );
    let mut named_after = false;
    let t1 = std::time::Instant::now();
    while t1.elapsed() < Duration::from_secs(420) {
        tokio::time::sleep(Duration::from_secs(4)).await;
        if roots(goal.clone())
            .await
            .iter()
            .any(|t| t.contains(&format!("task {card} completed")))
        {
            named_after = true;
            break;
        }
    }
    let n_roots = roots(goal.clone())
        .await
        .iter()
        .filter(|t| t.contains(&format!("task {card} completed")))
        .count();
    log(&format!(
        "after adopt: a root names the completion={named_after} (count {n_roots}); tracked now={}",
        h.snapshot().tasks.iter().any(|t| t.id == card)
    ));
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    let body_after = kanban_cli(&["--board", board, "show", &card], None).unwrap_or_default();
    let untouched = !body_after.contains("Konklav-Link");
    log(&format!(
        "card body still has no link line (never edited): {untouched}; stop={:?}",
        stop.ok()
    ));
    match kanban_cli(&["--board", board, "archive", &card], None) {
        Ok(o) => log(&format!("archived {card}: {}", o.trim())),
        Err(e) => log(&format!("ARCHIVE FAILED {card}: {e}")),
    }
    let pass = real_ok
        && !tracked_before
        && !named_before
        && adopted
        && named_after
        && n_roots == 1
        && untouched;
    println!("M8 RESULT: {}", if pass { "PASS" } else { "FAIL" });
    shutdown_services().await;
    (!pass) as i32
}

/// `pp-app --m9-live <room_id>`: live ROUTING test in ONE allowlisted hosted room. The owner-style request @mentions ONE
/// member (control: Hermes must wake only that member for it). The continuation root quotes that request, so it contains the
/// same mention; with the routing line the root must wake EVERY member. Compares who took a turn for each message.
async fn m9_live(room: &str) -> i32 {
    if room.is_empty() {
        eprintln!("usage: pp-app --m9-live <room_id>");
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
    let b = match backend().await {
        Ok(b) => b,
        Err(e) => {
            eprintln!("backend: {e}");
            return 1;
        }
    };
    let t0 = std::time::Instant::now();
    let log = |m: &str| println!("[{:>5.1}s] {m}", t0.elapsed().as_secs_f32());
    let mut rx = h.status.clone();
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let s = h.snapshot();
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let rooms = b.client.groups_list().await.unwrap_or_default();
    let Some(r) = rooms.iter().find(|r| r.room_id == room) else {
        eprintln!("room not found");
        return 1;
    };
    let base = r.latest_seq.unwrap_or(0); // only look at events written by this run (the status has no cursor before arming)
    let members: Vec<(String, String)> = r
        .members
        .iter()
        .map(|m| {
            (
                m.member_id.clone().unwrap_or_default(),
                m.handle.clone().unwrap_or_default(),
            )
        })
        .collect();
    log(&format!("members: {members:?}"));
    let Some((first_id, first_handle)) = members.first().cloned() else {
        return 1;
    };
    let request = format!("Konklav routing test. @{first_handle} please answer in ONE short sentence; nobody creates Kanban cards; Chair: do not declare completion.");
    let id = format!("pp-compose-{}", SystemClock.uuid());
    let Ok(ComposeOutcome::Sent(ack)) = h.compose(&id, &request).await else {
        eprintln!("compose failed");
        return 1;
    };
    let compose_event = ack.event_id.clone();
    let _ = h
        .arm(ArmRequest {
            chair: first_id.clone(),
            board: String::new(),
            target: ArmTarget::LatestHuman,
        })
        .await;
    log(&format!(
        "armed; control message mentions only @{first_handle}"
    ));
    let goal = h.snapshot().goal_id.unwrap_or_default();
    // who took a turn for a given discussion event (round 0)
    let turns = |event_id: String| {
        let client = &b.client;
        async move {
            let mut who: Vec<String> = vec![];
            if let Ok(p) = client.groups_log(room, base, 200).await {
                for e in p.events.iter().filter(|e| e.kind == "turn.settled") {
                    let d = e
                        .payload
                        .get("discussion_event_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let ri = e
                        .payload
                        .get("round_index")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(-1);
                    if d == event_id && ri == 0 {
                        if let Some(m) = e.payload.get("member_id").and_then(|v| v.as_str()) {
                            if !who.contains(&m.to_string()) {
                                who.push(m.to_string());
                            }
                        }
                    }
                }
            }
            who.sort();
            who
        }
    };
    let root_event = async {
        let t = std::time::Instant::now();
        while t.elapsed() < Duration::from_secs(420) {
            tokio::time::sleep(Duration::from_secs(4)).await;
            if let Ok(p) = b.client.groups_log(room, base, 200).await {
                if let Some(e) = p.events.iter().find(|e| {
                    e.kind == "message.user"
                        && e.text().is_some_and(|t| {
                            t.starts_with("Konklav continuation") && t.contains(&goal)
                        })
                }) {
                    return Some((e.event_id.clone(), e.text().unwrap_or("").to_string()));
                }
            }
        }
        None
    }
    .await;
    let Some((root_id, root_text)) = root_event else {
        log("no continuation root in time");
        return 1;
    };
    let routing_line_present = root_text.contains("Routing: @everyone");
    let quoted_mention = root_text.contains(&format!("@{first_handle}"));
    log(&format!("root #1 posted; quotes the mention={quoted_mention}; routing line present={routing_line_present}"));
    // let both discussions play out
    let mut control: Vec<String> = vec![];
    let mut root_turns: Vec<String> = vec![];
    let t1 = std::time::Instant::now();
    while t1.elapsed() < Duration::from_secs(360) {
        tokio::time::sleep(Duration::from_secs(6)).await;
        control = turns(compose_event.clone()).await;
        root_turns = turns(root_id.clone()).await;
        if root_turns.len() >= members.len() {
            break;
        }
    }
    log(&format!(
        "members that took a turn for the CONTROL message: {control:?}"
    ));
    log(&format!(
        "members that took a turn for the ROOT: {root_turns:?}"
    ));
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    log(&format!("stop={:?}", stop.ok()));
    let pass = quoted_mention
        && routing_line_present
        && control == vec![first_id.clone()]
        && root_turns.len() == members.len();
    println!("M9 RESULT: {}", if pass { "PASS" } else { "FAIL" });
    shutdown_services().await;
    (!pass) as i32
}

/// `pp-app --digest <room_id>`: READ-ONLY. Prints what the reading aids would show for a hosted room.
async fn digest_cli(room: &str) -> i32 {
    use pp_core::digest::*;
    if room.is_empty() {
        eprintln!("usage: pp-app --digest <room_id>");
        return 2;
    }
    let (lines, _) = match load_transcript(format!("hosted:{room}")).await {
        Ok(x) => x,
        Err(e) => {
            eprintln!("cannot read {room}: {e}");
            return 1;
        }
    };
    let dl = dlines(&lines);
    let chair = chair_of(room);
    let d = analyze(&dl, chair.as_deref());
    println!(
        "room {room}: {} messages, last seq {}, last human seq {}",
        dl.len(),
        d.last_seq,
        d.last_human_seq
    );
    println!(
        "chair: {:?}{}",
        d.chair,
        if d.chair_inferred {
            " (inferred from verdicts)"
        } else {
            ""
        }
    );
    println!(
        "open asks: {}   (answered/superseded: {}, other owner tags since your last message: {})",
        d.open_asks.len(),
        d.answered_or_superseded,
        d.mentions.len()
    );
    for a in &d.open_asks {
        println!(
            "  ASK seq {} by {} {}{} reminders={}\n      {}",
            a.seq,
            short_author(&a.asker),
            if a.explicit { "[explicit] " } else { "" },
            if a.options.is_empty() {
                String::new()
            } else {
                format!("options={:?}", a.options)
            },
            a.reminders,
            a.question
        );
    }
    println!("verdicts: {}", d.verdicts.len());
    for v in d
        .verdicts
        .iter()
        .rev()
        .take(5)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        println!("  seq {} {} — {}", v.seq, v.kind, v.headline);
    }
    let rows = row_metas(&dl, &d);
    let long = rows.iter().filter(|r| r.long).count();
    let autos = rows.iter().filter(|r| r.kind == RowKind::AutoRound).count();
    let words: usize = rows
        .iter()
        .filter(|r| r.kind == RowKind::Member)
        .map(|r| r.words)
        .sum();
    println!("rows: {} total, {} app rounds collapsed to one line, {} long messages collapsed, {} council words", rows.len(), autos, long.saturating_sub(autos), words);
    println!("app rounds sent: {}", app_rounds(&dl).len());
    for r in app_rounds(&dl)
        .iter()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        println!(
            "  #{} seq {} {} — {} | {} repl{}",
            r.n,
            r.seq,
            ui::fmt_time(r.at),
            r.why,
            r.replies,
            if r.replies == 1 { "y" } else { "ies" }
        );
    }
    println!("last messages:");
    for (l, m) in dl
        .iter()
        .zip(rows.iter())
        .rev()
        .take(14)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let who = if l.is_user {
            "YOU/app".to_string()
        } else {
            short_author(&l.author)
        };
        println!(
            "  seq {:>4} {} {:<22} {}",
            l.seq,
            ui::fmt_time(l.at),
            who,
            m.headline.chars().take(110).collect::<String>()
        );
    }
    0
}

/// `pp-app --m10-live <room_id>`: live REPLY-STYLE test in ONE allowlisted hosted room. The request needs a decision only the human
/// can make. Prints what the council did after the app's round (did anyone write an `Ask-Owner:` line, how many messages/words) and
/// what the reading aids make of it. Deterministic check: the round carries the convention exactly when the config says so.
/// The council's behaviour is a model's, so it is reported, not asserted.
async fn m10_live(room: &str) -> i32 {
    use pp_core::digest::{analyze, dlines, explicit_ask};
    if room.is_empty() {
        eprintln!("usage: pp-app --m10-live <room_id>");
        return 2;
    }
    if !send_allowed(room) {
        eprintln!("REFUSED: '{room}' is not in this data dir's send allowlist. Nothing was sent.");
        return 3;
    }
    let want_convention = pp_daemon::config::load(&data_dir()).config.ask_convention;
    let h = match ensure_service(room).await {
        Ok(h) => h,
        Err(e) => {
            eprintln!("service: {e}");
            return 1;
        }
    };
    let b = match backend().await {
        Ok(b) => b,
        Err(e) => {
            eprintln!("backend: {e}");
            return 1;
        }
    };
    let t0 = std::time::Instant::now();
    let log = |m: &str| println!("[{:>5.1}s] {m}", t0.elapsed().as_secs_f32());
    let mut rx = h.status.clone();
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let s = h.snapshot();
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let base = b
        .client
        .groups_list()
        .await
        .ok()
        .and_then(|rs| rs.into_iter().find(|r| r.room_id == room))
        .and_then(|r| r.latest_seq)
        .unwrap_or(0);
    log(&format!(
        "reply-style convention in rounds: {}",
        if want_convention { "ON" } else { "OFF" }
    ));
    let request = "Konklav reply-style test. We must choose between plan A (ship Friday) and plan B (wait for the audit). Only the human owner can choose. Each member: at most three sentences. Chair: ask the owner to choose and do not declare completion.";
    let id = format!("pp-compose-{}", SystemClock.uuid());
    if !matches!(h.compose(&id, request).await, Ok(ComposeOutcome::Sent(_))) {
        eprintln!("compose failed");
        return 1;
    }
    let _ = h
        .arm(ArmRequest {
            chair: "m-chair".into(),
            board: String::new(),
            target: ArmTarget::LatestHuman,
        })
        .await;
    let fetch = || async {
        let mut all = vec![];
        let mut since = base;
        for _ in 0..10 {
            let Ok(p) = b.client.groups_log(room, since, 200).await else {
                break;
            };
            let lines = pp_hermes::groups::lines_from_events(&p.events);
            all.extend(lines);
            if !p.has_more || p.cursor <= since {
                break;
            }
            since = p.cursor;
        }
        all
    };
    let mut round_text: Option<String> = None;
    while t0.elapsed() < Duration::from_secs(420) {
        tokio::time::sleep(Duration::from_secs(5)).await;
        round_text = fetch()
            .await
            .into_iter()
            .find(|l| l.is_user && l.text.starts_with("Konklav continuation"))
            .map(|l| l.text);
        if round_text.is_some() {
            break;
        }
    }
    let Some(round) = round_text else {
        log("no continuation round in time");
        return 1;
    };
    let has = round.contains("Ask-Owner:");
    log(&format!(
        "round #1 posted; contains the Ask-Owner convention: {has}"
    ));
    tokio::time::sleep(Duration::from_secs(150)).await; // let the council answer the round
    let lines = fetch().await;
    let dl = dlines(&lines);
    let d = analyze(&dl, Some("m-chair"));
    let members: Vec<_> = lines.iter().filter(|l| !l.is_user).collect();
    let explicit_msgs = members
        .iter()
        .filter(|l| explicit_ask(&l.text).is_some())
        .count();
    let words: usize = members
        .iter()
        .map(|l| l.text.split_whitespace().count())
        .sum();
    log(&format!(
        "council messages since the request: {} (~{} words); with an Ask-Owner line: {}",
        members.len(),
        words,
        explicit_msgs
    ));
    for a in &d.open_asks {
        log(&format!(
            "reading aid sees an OPEN ASK by {}: {}{} -> {}",
            pp_core::digest::short_author(&a.asker),
            if a.explicit {
                "[explicit] "
            } else {
                "[inferred] "
            },
            if a.options.is_empty() {
                String::new()
            } else {
                format!("options {:?} ", a.options)
            },
            a.question
        ));
    }
    log(&format!(
        "open asks seen by the reading aids: {}",
        d.open_asks.len()
    ));
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    log(&format!("stop={:?}", stop.ok()));
    let pass = has == want_convention;
    println!("M10 RESULT: {} (convention text matches the config; the council's use of it is data, shown above)", if pass { "PASS" } else { "FAIL" });
    shutdown_services().await;
    (!pass) as i32
}

/// `pp-app --m11-live <room_id> <crash|freeze-server|freeze-app|none>`: fault injection in ONE allowlisted hosted room, right after
/// the app's first continuation root. `crash` = kill -9 the app-owned Hermes; `freeze-server` = SIGSTOP it for 45 s;
/// `freeze-app` = print a marker and let an external script SIGSTOP this very process (a stand-in for the Mac sleeping);
/// `none` = control. Then watch 4 minutes. Deterministic checks: the engine recovered, the app's own service recovered,
/// and NO continuation root was posted twice. What the council does afterwards is reported, not asserted.
async fn m11_live(room: &str, fault: &str) -> i32 {
    use std::collections::HashSet;
    if room.is_empty() || !["crash", "freeze-server", "freeze-app", "none"].contains(&fault) {
        eprintln!("usage: pp-app --m11-live <room_id> <crash|freeze-server|freeze-app|none>");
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
    let b = match backend().await {
        Ok(b) => b,
        Err(e) => {
            eprintln!("backend: {e}");
            return 1;
        }
    };
    let t0 = std::time::Instant::now();
    let log = |m: &str| {
        println!("[{:>5.1}s] {m}", t0.elapsed().as_secs_f32());
        use std::io::Write;
        let _ = std::io::stdout().flush();
    };
    let mut rx = h.status.clone();
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let s = h.snapshot();
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let base = b
        .client
        .groups_list()
        .await
        .ok()
        .and_then(|rs| rs.into_iter().find(|r| r.room_id == room))
        .and_then(|r| r.latest_seq)
        .unwrap_or(0);
    let request = "Konklav fault test. Each member: ONE short sentence. Nobody creates Kanban cards. Chair: do not declare completion.";
    let id = format!("pp-compose-{}", SystemClock.uuid());
    if !matches!(h.compose(&id, request).await, Ok(ComposeOutcome::Sent(_))) {
        eprintln!("compose failed");
        return 1;
    }
    let _ = h
        .arm(ArmRequest {
            chair: "m-chair".into(),
            board: String::new(),
            target: ArmTarget::LatestHuman,
        })
        .await;
    log(&format!(
        "armed; fault = {fault}; pid {}",
        std::process::id()
    ));

    // all app roots (and member messages) written since `base`
    let read = || async {
        let mut roots: Vec<(i64, String)> = vec![];
        let mut members = 0usize;
        let mut since = base;
        for _ in 0..10 {
            let Ok(p) = b.client.groups_log(room, since, 200).await else {
                return None;
            };
            for e in &p.events {
                if e.kind == "message.user"
                    && e.text()
                        .is_some_and(|t| t.starts_with("Konklav continuation"))
                {
                    roots.push((e.seq, e.text().unwrap_or("").to_string()));
                }
                if e.kind == "message.member" {
                    members += 1;
                }
            }
            if !p.has_more || p.cursor <= since {
                break;
            }
            since = p.cursor;
        }
        Some((roots, members))
    };
    // wait for the first root
    let mut first_root_at = None;
    while t0.elapsed() < Duration::from_secs(420) {
        tokio::time::sleep(Duration::from_secs(4)).await;
        if let Some((roots, _)) = read().await {
            if !roots.is_empty() {
                first_root_at = Some(roots[0].0);
                break;
            }
        }
    }
    let Some(root_seq) = first_root_at else {
        log("no continuation root in time");
        return 1;
    };
    let members_at_fault = read().await.map_or(0, |r| r.1);
    log(&format!("root #1 posted at seq {root_seq}; council has written {members_at_fault} messages so far -> INJECTING {fault} NOW"));
    let restarts_before = backend::engine_restarts();
    match fault {
        "crash" => {
            if let Some(pid) = backend::server_pid() {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &pid.to_string()])
                    .status();
                log(&format!("kill -9 {pid}"));
            }
        }
        "freeze-server" => {
            if let Some(pid) = backend::server_pid() {
                let _ = std::process::Command::new("kill")
                    .args(["-STOP", &pid.to_string()])
                    .status();
                log(&format!("SIGSTOP {pid} for 45 s"));
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(45)).await;
                    let _ = std::process::Command::new("kill")
                        .args(["-CONT", &pid.to_string()])
                        .status();
                });
            }
        }
        "freeze-app" => {
            log("READY-FOR-FREEZE (an external script stops/continues this process now)")
        }
        _ => {}
    }
    let t1 = std::time::Instant::now();
    let mut recovered_at: Option<f32> = None;
    let mut last_summary = String::new();
    while t1.elapsed() < Duration::from_secs(240) {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let st = h.snapshot();
        let healthy = backend::engine_banner().is_none() && st.consecutive_failures == 0;
        if healthy && recovered_at.is_none() && t1.elapsed() > Duration::from_secs(10) {
            recovered_at = Some(t1.elapsed().as_secs_f32());
        }
        let line = format!(
            "phase={:?} failures={} engine_restarts={} banner={:?} outcome={} err={:?} pending={}",
            st.phase,
            st.consecutive_failures,
            backend::engine_restarts(),
            backend::engine_banner(),
            st.last_outcome,
            st.last_error
                .as_deref()
                .map(|e| e.chars().take(60).collect::<String>()),
            st.pending
        );
        if line != last_summary {
            log(&line);
            last_summary = line;
        }
    }
    let Some((roots, members_end)) = read().await else {
        log("could not read the room at the end");
        return 1;
    };
    let mut seen = HashSet::new();
    let dup = roots
        .iter()
        .filter(|(_, t)| !seen.insert(t.clone()))
        .count();
    log(&format!("roots posted: {} (duplicates by identical text: {dup}); council messages {members_at_fault} -> {members_end}", roots.len()));
    let st = h.snapshot();
    let engine_ok = match fault {
        "crash" => {
            backend::engine_restarts() == restarts_before + 1 && backend::engine_banner().is_none()
        }
        _ => backend::engine_banner().is_none(),
    };
    // a single slow read (>10 s) is normal Hermes jitter and clears on the next one; 3 in a row is what the app calls a problem
    let service_ok = recovered_at.is_some() && st.consecutive_failures < 3;
    log(&format!("engine ok={engine_ok}; service healthy={service_ok} (failures={}); recovery noticed after {:?}s", st.consecutive_failures, recovered_at));
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    log(&format!("stop={:?}", stop.ok()));
    let pass = engine_ok && service_ok && dup == 0;
    println!(
        "M11 RESULT ({fault}): {}",
        if pass { "PASS" } else { "FAIL" }
    );
    shutdown_services().await;
    (!pass) as i32
}

/// `pp-app --explain <room_id>`: why is this room quiet? Runs the real observer on a COPY of the room's state and prints its verdict.
/// Refuses to run against the real data dir and never has sends enabled (the copy's allowlist is empty), so it cannot post or
/// change the real state. Use: `PP_DATA_DIR=$(mktemp -d)/pp; mkdir -p $PP_DATA_DIR/state; cp <real>/state/<room>.v1.json $PP_DATA_DIR/state/`.
async fn explain_cli(room: &str) -> i32 {
    if room.is_empty() {
        eprintln!("usage: PP_DATA_DIR=<copy dir> pp-app --explain <room_id>");
        return 2;
    }
    if std::env::var_os("PP_DATA_DIR").is_none() {
        eprintln!("REFUSED: set PP_DATA_DIR to a scratch copy (see the doc comment); this command never runs against the real data dir.");
        return 3;
    }
    if send_allowed(room) {
        eprintln!("REFUSED: this data dir allows sends to {room}; --explain must be read-only.");
        return 3;
    }
    let h = match ensure_service(room).await {
        Ok(h) => h,
        Err(e) => {
            eprintln!("service: {e}");
            return 1;
        }
    };
    let mut rx = h.status.clone();
    let _ = tokio::time::timeout(Duration::from_secs(30), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    let st = h.snapshot();
    let v = observer_view::from_status(&st);
    println!("headline: {}", v.headline);
    println!("activity: {}", v.activity);
    println!("hold: {:?}", v.hold);
    println!(
        "outcome: {}  phase: {:?}  failures: {}  sends_enabled: {}",
        st.last_outcome, st.phase, st.consecutive_failures, st.sends_enabled
    );
    println!("last_error: {:?}", st.last_error);
    println!(
        "pending triggers: {}  outstanding: {:?}",
        st.pending, st.outstanding
    );
    println!(
        "rounds_used: {} cap {:?} limit_hit {}",
        st.rounds_used, st.rounds_cap, st.limit_hit
    );
    println!("attention: {:?}", st.attention);
    for m in &st.member_trouble {
        println!(
            "member trouble: {} — {} · {} in a row · persistent={} · held={}",
            m.member, m.cause, m.failures, m.persistent, st.trouble_held
        );
    }
    for (k, val) in &v.facts {
        println!("  {k}: {val}");
    }
    for t in &st.tasks {
        println!(
            "  card {} [{}] {}",
            t.id,
            t.status.as_deref().unwrap_or("?"),
            t.title.as_deref().unwrap_or("")
        );
    }
    if let (Ok(b), Ok(task)) = (backend().await, std::env::var("PP_EXPLAIN_RETRY")) {
        // the exact call the Retry button makes, with the raw answer (diagnostic; only meaningful for a task Hermes lists as waiting)
        let r = b
            .client
            .call(
                "groups.retry",
                serde_json::json!({"room_id": room, "task_id": task}),
                Duration::from_secs(30),
            )
            .await;
        println!("groups.retry -> {r:?}");
    }
    if let Ok(b) = backend().await {
        if let Ok(v) = b
            .client
            .call(
                "groups.state",
                serde_json::json!({"room_id": room}),
                Duration::from_secs(15),
            )
            .await
        {
            if let Ok(l) = b.client.call("groups.log", serde_json::json!({"room_id": room, "since_seq": std::env::var("PP_EXPLAIN_SINCE").ok().and_then(|v| v.parse::<i64>().ok()).unwrap_or(329), "limit": 500}), Duration::from_secs(15)).await {
                for e in l.get("events").and_then(|e| e.as_array()).cloned().unwrap_or_default() {
                    let kind = e.get("kind").and_then(|k| k.as_str()).unwrap_or("?");
                    let find = std::env::var("PP_EXPLAIN_FIND").ok();
                    let raw = serde_json::to_string(&e).unwrap_or_default();
                    if find.as_deref().is_some_and(|f| !raw.contains(f)) {
                        continue;
                    }
                    if find.is_none() && (kind == "message.member" || kind == "message.user") {
                        continue;
                    }
                    println!("event seq {} {} {}", e.get("seq").and_then(|v| v.as_i64()).unwrap_or(0), kind, serde_json::to_string(e.get("payload").unwrap_or(&serde_json::Value::Null)).unwrap_or_default().chars().take(700).collect::<String>());
                }
            }
            println!(
                "native groups.state: {}",
                serde_json::to_string(&v)
                    .unwrap_or_default()
                    .chars()
                    .take(3500)
                    .collect::<String>()
            );
        }
    }
    shutdown_services().await;
    0
}

/// `pp-app --m12-live <room_id>`: reproduce a STALLED TURN in ONE allowlisted hosted room and prove the app finds and clears it.
/// A council turn is started, Hermes is killed (-9) while it runs, the supervisor restarts it, and the new server fences the
/// abandoned turn (Hermes marks it indeterminate, then deferred). The app must (1) show it as a pending decision with the member
/// and reason, (2) hold meanwhile, (3) retry it on one explicit call and see the room go on.
async fn m12_live(room: &str) -> i32 {
    if room.is_empty() {
        eprintln!("usage: pp-app --m12-live <room_id>");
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
    let b = match backend().await {
        Ok(b) => b,
        Err(e) => {
            eprintln!("backend: {e}");
            return 1;
        }
    };
    let t0 = std::time::Instant::now();
    let log = |m: &str| {
        println!("[{:>5.1}s] {m}", t0.elapsed().as_secs_f32());
        use std::io::Write;
        let _ = std::io::stdout().flush();
    };
    let mut rx = h.status.clone();
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let s = h.snapshot();
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let native = || async {
        b.client
            .call(
                "groups.state",
                serde_json::json!({"room_id": room}),
                Duration::from_secs(10),
            )
            .await
            .ok()
            .and_then(|v| v.get("driver_status").cloned())
    };
    let request = "Konklav stalled-turn test. Each member: write TWO paragraphs about the history of tea, then one short sentence. Nobody creates Kanban cards. Chair: do not declare completion.";
    let id = format!("pp-compose-{}", SystemClock.uuid());
    if !matches!(h.compose(&id, request).await, Ok(ComposeOutcome::Sent(_))) {
        eprintln!("compose failed");
        return 1;
    }
    let _ = h
        .arm(ArmRequest {
            chair: "m-chair".into(),
            board: String::new(),
            target: ArmTarget::LatestHuman,
        })
        .await;
    log("composed + armed; waiting for a council turn to be RUNNING");
    // 1. wait for a running turn, then kill Hermes under it
    let mut killed = false;
    while t0.elapsed() < Duration::from_secs(150) {
        if let Some(ds) = native().await {
            let running = ds
                .pointer("/counts/running")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            if running > 0 || ds.get("working").and_then(|v| v.as_bool()) == Some(true) {
                if let Some(pid) = backend::server_pid() {
                    let _ = std::process::Command::new("kill")
                        .args(["-9", &pid.to_string()])
                        .status();
                    log(&format!(
                        "a turn is running (counts {}) -> kill -9 {pid}",
                        ds.get("counts").map(|c| c.to_string()).unwrap_or_default()
                    ));
                    killed = true;
                }
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
    if !killed {
        log("never saw a running turn; nothing injected");
        return 1;
    }
    // 2. wait for the app to report the stalled turn
    let mut task: Option<String> = None;
    let tw = std::time::Instant::now();
    let mut last = String::new();
    while tw.elapsed() < Duration::from_secs(240) {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let st = h.snapshot();
        let line = format!(
            "engine_restarts={} banner={:?} outcome={} pending_native={:?}",
            backend::engine_restarts(),
            backend::engine_banner(),
            st.last_outcome,
            st.native_pending
        );
        if line != last {
            log(&line);
            last = line;
        }
        if let Some(p) = st.native_pending.iter().find(|p| p.kind == "retry") {
            task = Some(p.task_id.clone());
            break;
        }
    }
    let Some(task) = task else {
        log("the app never reported a stalled turn (Hermes may have recovered the task by itself)");
        let _ = h.pause().await;
        println!("M12 RESULT: INCONCLUSIVE (no stall was produced)");
        shutdown_services().await;
        return 4;
    };
    let view = observer_view::from_status(&h.snapshot());
    log(&format!(
        "STALLED turn reported: {task}; observer hold = {:?}; native_pending in view = {:?}",
        view.hold, view.native_pending
    ));
    let detail = backend::load_stalled(room, &task).await;
    log(&format!("detail from the room log: {detail:?}"));
    let card = readview::stalled_view("retry", &task, detail.as_ref());
    log(&format!("card text: {}", card.text));
    let sent_before = h.snapshot().rounds_used;
    // a wrong id must not send anything
    let wrong = h.retry_native("dtask:does-not-exist").await;
    log(&format!("retry of an unknown task -> {wrong:?}"));
    // 3. the explicit retry
    let r = h.retry_native(&task).await;
    log(&format!("retry -> {r:?}"));
    let mut cleared = false;
    let t3 = std::time::Instant::now();
    while t3.elapsed() < Duration::from_secs(180) {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let st = h.snapshot();
        let ds = native().await;
        let counts = ds
            .as_ref()
            .and_then(|d| d.get("counts"))
            .map(|c| c.to_string())
            .unwrap_or_default();
        let pend = ds
            .as_ref()
            .and_then(|d| d.get("pending_actions"))
            .and_then(|p| p.as_array())
            .map_or(0, |a| a.len());
        log(&format!(
            "hermes pending_actions={pend} counts={counts}; app native_pending={} outcome={}",
            st.native_pending.len(),
            st.last_outcome
        ));
        if pend == 0
            && st.native_pending.is_empty()
            && ds
                .as_ref()
                .and_then(|d| d.get("working"))
                .and_then(|v| v.as_bool())
                == Some(false)
        {
            cleared = true;
            break;
        }
    }
    let _ = sent_before;
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    log(&format!("stop={:?}", stop.ok()));
    let pass = matches!(r, Ok(pp_core::runner::RetryNative::Retried))
        && matches!(wrong, Ok(pp_core::runner::RetryNative::NotListed))
        && cleared
        && detail.is_some();
    println!(
        "M12 RESULT: {} (stall found, detail found={}, retry accepted={}, room cleared={})",
        if pass { "PASS" } else { "FAIL" },
        detail.is_some(),
        matches!(r, Ok(pp_core::runner::RetryNative::Retried)),
        cleared
    );
    shutdown_services().await;
    (!pass) as i32
}

/// `pp-app --m13-live <room_id>`: the Chair's briefing, in ONE allowlisted hosted room.
/// Phase A: a normal armed round carries the briefing convention; does the Chair write a `Briefing:` unprompted? (data)
/// Phase B: the manual request. Deterministic checks: it is accepted, the app never queues the request's episode as a council
/// boundary, the request is not counted as human input or as a round. Whether the Chair obeys, how many words it wrote and
/// whether other members also replied are reported as data.
async fn m13_live(room: &str) -> i32 {
    use pp_core::digest::{analyze, dlines, is_briefing_request};
    if room.is_empty() {
        eprintln!("usage: pp-app --m13-live <room_id>");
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
    let b = match backend().await {
        Ok(b) => b,
        Err(e) => {
            eprintln!("backend: {e}");
            return 1;
        }
    };
    let t0 = std::time::Instant::now();
    let log = |m: &str| {
        println!("[{:>5.1}s] {m}", t0.elapsed().as_secs_f32());
        use std::io::Write;
        let _ = std::io::stdout().flush();
    };
    let mut rx = h.status.clone();
    let _ = tokio::time::timeout(Duration::from_secs(20), async {
        while rx.borrow_and_update().observed_at_ms == 0 {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let s = h.snapshot();
    if !s.sends_enabled || s.ownership != pp_core::model::Ownership::ProcessLock {
        eprintln!("REFUSED: sends not enabled or not the owner");
        return 3;
    }
    let base = b
        .client
        .groups_list()
        .await
        .ok()
        .and_then(|rs| rs.into_iter().find(|r| r.room_id == room))
        .and_then(|r| r.latest_seq)
        .unwrap_or(0);
    let fetch = || async {
        let mut all = vec![];
        let mut since = base;
        for _ in 0..10 {
            match b.client.groups_log(room, since, 200).await {
                Ok(p) => {
                    all.extend(pp_hermes::groups::lines_from_events(&p.events));
                    if !p.has_more || p.cursor <= since {
                        break;
                    }
                    since = p.cursor;
                }
                Err(e) => {
                    log(&format!("log read failed: {e}"));
                    break;
                }
            }
        }
        all
    };
    // ---- Phase A
    let request = "Konklav briefing test. Each member: write ONE short sentence about the history of tea. Nobody creates Kanban cards. Chair: do not declare completion.";
    let id = format!("pp-compose-{}", SystemClock.uuid());
    if !matches!(h.compose(&id, request).await, Ok(ComposeOutcome::Sent(_))) {
        eprintln!("compose failed");
        return 1;
    }
    let _ = h
        .arm(ArmRequest {
            chair: "m-chair".into(),
            board: String::new(),
            target: ArmTarget::LatestHuman,
        })
        .await;
    log("composed + armed (briefing convention on in rounds)");
    let mut round: Option<String> = None;
    while t0.elapsed() < Duration::from_secs(300) {
        tokio::time::sleep(Duration::from_secs(5)).await;
        round = fetch()
            .await
            .into_iter()
            .find(|l| l.is_user && l.text.starts_with("Konklav continuation"))
            .map(|l| l.text);
        if round.is_some() {
            break;
        }
    }
    let Some(round) = round else {
        log("no continuation round in time");
        let _ = h.pause().await;
        return 1;
    };
    let in_round = round.contains(pp_core::root::BRIEFING_CONVENTION);
    log(&format!(
        "round #1 posted; carries the briefing convention: {in_round}"
    ));
    tokio::time::sleep(Duration::from_secs(120)).await;
    let lines = fetch().await;
    let d = analyze(&dlines(&lines), Some("m-chair"));
    log(&format!(
        "PHASE A (data): Chair briefings written unprompted: {}",
        d.briefings.len()
    ));
    for br in &d.briefings {
        log(&format!(
            "  seq {}: \"{}\" + {} points, ~{} words",
            br.seq,
            br.summary,
            br.points.len(),
            br.summary.split_whitespace().count()
                + br.points
                    .iter()
                    .map(|p| p.1.split_whitespace().count())
                    .sum::<usize>()
        ));
    }
    // ---- Phase B: manual request (the app stays armed)
    let handle = match backend::chair_handle(room, "m-chair").await {
        Ok(hd) => hd,
        Err(e) => {
            log(&format!("cannot resolve the Chair's handle: {e}"));
            let _ = h.pause().await;
            return 1;
        }
    };
    log(&format!("Chair handle resolved from the roster: @{handle}"));
    let rounds_before = h.snapshot().rounds_used;
    let latest_human_before = pp_daemon::filestore::load(&backend::state_path(room))
        .record(&backend::binding_for(room))
        .map(|r| r.latest_human_seq)
        .unwrap_or(-1);
    let rid = format!("pp-brief-{}", SystemClock.uuid());
    let ack = match h.request_briefing(&rid, &handle).await {
        Ok(ComposeOutcome::Sent(a)) => a,
        other => {
            log(&format!("request not sent: {other:?}"));
            let _ = h.pause().await;
            return 1;
        }
    };
    log(&format!(
        "briefing request sent: event {} seq {}",
        ack.event_id, ack.seq
    ));
    let mut seen_pending = false;
    let mut answered: Option<(i64, String)> = None;
    let mut answer_secs = 0.0f32;
    let tb = std::time::Instant::now();
    while tb.elapsed() < Duration::from_secs(300) {
        tokio::time::sleep(Duration::from_secs(4)).await;
        if let Some(r) = pp_daemon::filestore::load(&backend::state_path(room))
            .record(&backend::binding_for(room))
        {
            if r.pending_terminals
                .iter()
                .any(|t| t.discussion_event_id.as_deref() == Some(ack.event_id.as_str()))
            {
                seen_pending = true;
            }
        }
        let lines = fetch().await;
        let dl = dlines(&lines);
        let d = analyze(&dl, Some("m-chair"));
        if let Some(bf) = d.briefings.iter().find(|x| x.seq > ack.seq) {
            answered = Some((bf.seq, format!("{} | {:?}", bf.summary, bf.points)));
            answer_secs = tb.elapsed().as_secs_f32();
            break;
        }
    }
    // keep watching so a wrongly queued boundary would have time to show
    tokio::time::sleep(Duration::from_secs(60)).await;
    let lines = fetch().await;
    let dl = dlines(&lines);
    let after: Vec<_> = dl.iter().filter(|l| l.seq > ack.seq).collect();
    let others: Vec<String> = after
        .iter()
        .filter(|l| !l.is_user && !pp_core::digest::short_author(&l.author).eq("chair"))
        .map(|l| pp_core::digest::short_author(&l.author))
        .collect();
    let rounds_after_req = after
        .iter()
        .filter(|l| pp_core::digest::is_auto_round(l))
        .count();
    for r in dl.iter().filter(|l| is_briefing_request(l)) {
        log(&format!(
            "request in transcript: seq {} ({} chars)",
            r.seq,
            r.text.len()
        ));
    }
    match &answered {
        Some((seq, t)) => log(&format!("PHASE B (data): the Chair answered at seq {seq} within {answer_secs:.0}s of the request: {t}")),
        None => log("PHASE B (data): the Chair did not write a Briefing within 5 minutes"),
    }
    log(&format!("PHASE B (data): messages by other members after the request: {} {:?}; app rounds after the request: {rounds_after_req}", others.len(), others));
    let latest_human_after = pp_daemon::filestore::load(&backend::state_path(room))
        .record(&backend::binding_for(room))
        .map(|r| r.latest_human_seq)
        .unwrap_or(-1);
    let rounds_after = h.snapshot().rounds_used;
    log(&format!("app rounds counted: {rounds_before} -> {rounds_after}; latest_human_seq {latest_human_before} -> {latest_human_after}; request episode ever queued as a boundary: {seen_pending}"));
    let _ = h.pause().await;
    let stop = h.stop(&format!("pp-stop-{}", SystemClock.uuid())).await;
    log(&format!("stop={:?}", stop.ok()));
    let pass = in_round && latest_human_after == latest_human_before && !seen_pending;
    println!("M13 RESULT: {} (convention in rounds={in_round}, request not human input={}, request episode not queued={}; Chair compliance is data above)", if pass { "PASS" } else { "FAIL" }, latest_human_after == latest_human_before, !seen_pending);
    shutdown_services().await;
    (!pass) as i32
}
