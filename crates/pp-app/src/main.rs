mod markdown;
mod ui;

use dioxus::desktop::trayicon::{init_tray_icon, menu::{Menu, MenuItem}, TrayIconEvent, MouseButton, MouseButtonState};
use dioxus::desktop::{use_tray_icon_event_handler, use_tray_menu_event_handler, use_window, use_wry_event_handler, WindowCloseBehaviour};
use dioxus::prelude::*;
use pp_contracts::{GroupSummary, Line};
use pp_hermes::{groups, HermesServer, RpcClient};
use std::sync::Arc;
use tokio::sync::OnceCell;

use ui::{Pane, Rail, View};
/// App-owned Hermes server + client (spawned once; killed on drop at exit).
struct Backend {
    server: HermesServer,
    client: RpcClient,
}

fn data_dir() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join("Library/Application Support/PatchParliament"))
        .unwrap_or_else(std::env::temp_dir)
}

/// Stop the app-owned `hermes serve` (statics are never dropped, so exit paths call this).
fn kill_backend() {
    if let Some(b) = BACKEND.get() {
        b.server.kill_now();
    }
}

static BACKEND: OnceCell<Arc<Backend>> = OnceCell::const_new();

async fn backend() -> Result<Arc<Backend>, String> {
    BACKEND
        .get_or_try_init(|| async {
            let pid_file = data_dir().join("hermes-serve.pid");
            let server = HermesServer::spawn("hermes", None, Some(&pid_file)).await.map_err(|e| e.to_string())?;
            server.install_signal_cleanup();
            let client = RpcClient::connect(&server.ws_url()).await.map_err(|e| e.to_string())?;
            Ok::<_, String>(Arc::new(Backend { server, client }))
        })
        .await
        .cloned()
}

#[derive(Clone, PartialEq)]
struct Catalog {
    groups: Vec<GroupSummary>,
}

async fn load_catalog() -> Result<Catalog, String> {
    let b = backend().await?;
    let hosted = b.client.groups_list().await.map_err(|e| e.to_string())?;
    let mirror = b.client.bot_group_mirror().await.map_err(|e| e.to_string())?;
    Ok(Catalog { groups: groups::summaries(&hosted, &mirror) })
}

async fn load_transcript(key: String) -> Result<(Vec<Line>, Option<u64>), String> {
    let b = backend().await?;
    if let Some(room_id) = key.strip_prefix("hosted:") {
        let mut since = 0;
        let mut lines = Vec::new();
        loop {
            let p = b.client.groups_log(room_id, since, 200).await.map_err(|e| e.to_string())?;
            lines.extend(groups::lines_from_events(&p.events));
            if !p.has_more || p.cursor <= since {
                break;
            }
            since = p.cursor;
        }
        Ok((lines, None))
    } else if let Some(k) = key.strip_prefix("mirror:") {
        let mirror = b.client.bot_group_mirror().await.map_err(|e| e.to_string())?;
        let room = mirror.rooms.get(k).ok_or_else(|| "room no longer in the Desktop mirror".to_string())?;
        Ok((groups::lines_from_mirror(room), room.omitted))
    } else {
        Err(format!("unknown group key {key}"))
    }
}

#[component]
fn App() -> Element {
    let mut selected = use_signal(|| None::<String>);
    let catalog = use_resource(load_catalog);
    let transcript = use_resource(move || async move {
        match selected() {
            Some(k) => Some(load_transcript(k).await),
            None => None,
        }
    });

    let rail = match &*catalog.read_unchecked() {
        None => Rail::Starting,
        Some(Err(e)) => Rail::Failed(e.clone()),
        Some(Ok(c)) => Rail::Ready(c.groups.clone()),
    };
    let pane = match (selected(), &*transcript.read_unchecked()) {
        (None, _) => Pane::Idle,
        (Some(_), None) | (Some(_), Some(None)) => Pane::Loading,
        (Some(_), Some(Some(Err(e)))) => Pane::Failed(e.clone()),
        (Some(_), Some(Some(Ok((lines, omitted))))) => Pane::Ready { lines: lines.clone(), omitted: *omitted },
    };
    // Tray: closing the window only hides it, so the app (and later the observer) keeps running.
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
    rsx! { View { rail, selected: selected(), pane, on_select: move |k| selected.set(Some(k)) } }
}

/// `pp-app --smoke`: exercise the exact loaders the UI uses, print a summary, exit 0/1.
async fn smoke() -> i32 {
    match load_catalog().await {
        Err(e) => {
            eprintln!("SMOKE FAIL catalog: {e}");
            1
        }
        Ok(c) => {
            let mut bad = 0;
            for g in &c.groups {
                match load_transcript(g.key.clone()).await {
                    Ok((lines, omitted)) => println!("ok  {:?} {:<40} lines={} omitted={:?}", g.source, g.name, lines.len(), omitted),
                    Err(e) => {
                        bad += 1;
                        println!("ERR {} -> {e}", g.name)
                    }
                }
            }
            println!("SMOKE {} groups, {} errors", c.groups.len(), bad);
            (bad > 0) as i32
        }
    }
}

fn main() {
    if std::env::args().any(|a| a == "--smoke") {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let code = rt.block_on(smoke());
        // BACKEND's server is kill_on_drop; make sure it is gone before exiting.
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
