//! Process-wide backend: the app-owned `hermes serve`, the owner lock, and one observation
//! service per hosted room (each with its own state file so services never overwrite each other).
use pp_contracts::{GroupSummary, Line};
use pp_core::engine::Engine;
use pp_core::model::{Binding, Ownership};
use pp_core::runner::Runner;
use pp_daemon::clock::SystemClock;
use pp_daemon::filestore::{self, FilePersist};
use pp_daemon::lock::OwnerLock;
use pp_daemon::service::{self, Handle};
use pp_hermes::kanban::KanbanBoardPort;
use pp_hermes::room::HostedRoomPort;
use pp_hermes::{groups, HermesServer, RpcClient};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::OnceCell;

pub struct Backend {
    server: Arc<HermesServer>,
    pub health: tokio::sync::watch::Receiver<pp_hermes::supervisor::Health>,
    pub client: RpcClient,
    pub http_base: String,
    pub token: String,
    _lock: Option<OwnerLock>,
    pub ownership: Ownership,
}

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("PP_DATA_DIR") {
        return PathBuf::from(d);
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return std::env::temp_dir();
    };
    let dir = home.join("Library/Application Support/Konklav");
    migrate_legacy_data_dir(
        &home.join("Library/Application Support/PatchParliament"),
        &dir,
    );
    dir
}

/// The app was called Patch Parliament before; move its data folder once so rooms, allowlist and state carry over.
/// Only when the new folder does not exist yet; a failed move leaves both folders as they were (the app then starts fresh).
fn migrate_legacy_data_dir(old: &std::path::Path, new: &std::path::Path) {
    if !new.exists() && old.is_dir() {
        if let Err(e) = std::fs::rename(old, new) {
            eprintln!("could not move {} to {}: {e}", old.display(), new.display());
        }
    }
}

#[cfg(test)]
mod data_dir_tests {
    use super::migrate_legacy_data_dir;

    #[test]
    fn legacy_folder_moves_once_and_never_overwrites() {
        let t = std::env::temp_dir().join(format!("konklav-mig-{}", std::process::id()));
        let (old, new) = (t.join("PatchParliament"), t.join("Konklav"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("config.json"), "{}").unwrap();
        migrate_legacy_data_dir(&old, &new);
        assert!(new.join("config.json").exists() && !old.exists());
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("config.json"), "OLD").unwrap();
        migrate_legacy_data_dir(&old, &new);
        assert_eq!(
            std::fs::read_to_string(new.join("config.json")).unwrap(),
            "{}",
            "an existing Konklav folder is never replaced"
        );
        std::fs::remove_dir_all(&t).unwrap();
    }
}

/// The GUI claims the owner lock at startup (single instance); `backend()` then reuses it.
static INSTANCE_LOCK: Mutex<Option<OwnerLock>> = Mutex::new(None);

/// Ok = this process is now THE instance. Err(Some(pid)) = another instance is running; Err(None) = lock I/O problem.
pub fn claim_instance() -> Result<(), (Option<String>, String)> {
    match OwnerLock::acquire(&data_dir().join("owner.lock")) {
        Ok(l) => {
            *INSTANCE_LOCK.lock().unwrap() = Some(l);
            Ok(())
        }
        Err(pp_daemon::lock::LockError::Held(pid)) => {
            Err((Some(pid.clone()), format!("pid {pid}")))
        }
        Err(e) => Err((None, e.to_string())),
    }
}

/// `pp-app --status`: who is running, and is the app-owned `hermes serve` alive? (pid files, not `ps | grep`.)
pub fn status_report() -> String {
    use std::process::Command;
    let dir = data_dir();
    let mut out = format!("data dir: {}\n", dir.display());
    let app_pid = match OwnerLock::acquire(&dir.join("owner.lock")) {
        Ok(_) => {
            out.push_str("Konklav: NOT running\n");
            None
        }
        Err(pp_daemon::lock::LockError::Held(pid)) => {
            out.push_str(&format!("Konklav: RUNNING (pid {pid})\n"));
            Some(pid)
        }
        Err(e) => {
            out.push_str(&format!("Konklav: unknown ({e})\n"));
            None
        }
    };
    let pf = std::fs::read_to_string(dir.join("hermes-serve.pid")).unwrap_or_default();
    match pf.lines().next().map(str::trim).filter(|s| !s.is_empty()) {
        None => out.push_str("hermes serve (app-owned): none recorded\n"),
        Some(pid) => {
            let ps = Command::new("ps")
                .args(["-p", pid, "-o", "ppid=,etime=,stat="])
                .output()
                .ok();
            let line = ps
                .as_ref()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            if line
                .split_whitespace()
                .nth(2)
                .is_some_and(|st| st.starts_with('Z'))
            {
                out.push_str(&format!("hermes serve (app-owned): pid {pid} is DEFUNCT (crashed; the running app restarts it within seconds)\n"));
            } else if line.is_empty() {
                out.push_str(&format!("hermes serve (app-owned): pid {pid} is NOT alive (stale pid file; cleaned on next start)\n"));
            } else {
                let ppid = line.split_whitespace().next().unwrap_or("");
                let note = match &app_pid {
                    Some(a) if a == ppid => "child of the running app — expected",
                    Some(_) => "NOT a child of the running app — leftover?",
                    None => "STILL ALIVE while the app is not running — leftover (next start will reap it)",
                };
                out.push_str(&format!(
                    "hermes serve (app-owned): pid {pid} alive ({line}) — {note}\n"
                ));
            }
        }
    }
    out
}

static BACKEND: OnceCell<Arc<Backend>> = OnceCell::const_new();
static SERVICES: Mutex<Option<HashMap<String, Handle>>> = Mutex::new(None);

/// Stop the app-owned `hermes serve` (statics are never dropped, so exit paths call this).
/// Banner text while the Hermes engine is down / reconnecting / restarting (None when fine or not started yet).
pub fn engine_banner() -> Option<String> {
    BACKEND
        .get()
        .and_then(|b| pp_hermes::supervisor::banner(&b.health.borrow()))
}

/// Pid of the app-owned Hermes (fault-injection tests only).
pub fn server_pid() -> Option<u32> {
    BACKEND.get().and_then(|b| b.server.child_pid())
}

/// Why Hermes set a turn aside, from the room log (read-only; None if the event is out of reach or the read fails).
pub async fn load_stalled(room_id: &str, task_id: &str) -> Option<crate::readview::StalledDetail> {
    let b = backend().await.ok()?;
    let latest = b
        .client
        .groups_list()
        .await
        .ok()?
        .into_iter()
        .find(|r| r.room_id == room_id)
        .and_then(|r| r.latest_seq)
        .unwrap_or(0);
    let mut since = (latest - 600).max(0);
    let mut found = None;
    for _ in 0..8 {
        let p = b.client.groups_log(room_id, since, 200).await.ok()?;
        if let Some(d) = crate::readview::find_stalled(&p.events, task_id) {
            found = Some(d);
        }
        if !p.has_more || p.cursor <= since {
            break;
        }
        since = p.cursor;
    }
    found
}

pub fn engine_restarts() -> u32 {
    BACKEND.get().map_or(0, |b| b.health.borrow().restarts)
}

pub fn kill_backend() {
    if let Some(b) = BACKEND.get() {
        b.server.kill_now();
    }
}

pub async fn backend() -> Result<Arc<Backend>, String> {
    BACKEND
        .get_or_try_init(|| async {
            // Only the lock holder may make automatic decisions; others read only.
            let claimed = INSTANCE_LOCK.lock().unwrap().take();
            let (lock, ownership) = match claimed
                .map(Ok)
                .unwrap_or_else(|| OwnerLock::acquire(&data_dir().join("owner.lock")))
            {
                Ok(l) => (Some(l), Ownership::ProcessLock),
                Err(_) => (None, Ownership::Unverified),
            };
            // Only the lock holder tracks/reaps a leftover server: the lock proves the previous owner
            // is dead. A non-owner reaping the shared pid file would kill the live owner's server.
            let pid_file = data_dir().join("hermes-serve.pid");
            let pf = (ownership == Ownership::ProcessLock).then_some(pid_file.as_path());
            let configured = pp_daemon::config::load(&data_dir()).config.hermes_bin;
            let bin = pp_hermes::locate::resolve_from_env(configured.as_deref())?;
            let server = Arc::new(
                HermesServer::spawn(&bin.to_string_lossy(), None, pf)
                    .await
                    .map_err(|e| e.to_string())?,
            );
            server.install_signal_cleanup();
            let client = RpcClient::connect(&server.ws_url())
                .await
                .map_err(|e| e.to_string())?;
            // only the owner supervises: a read-only diagnostic process must not respawn anything
            let health = if ownership == Ownership::ProcessLock {
                pp_hermes::supervisor::supervise(server.clone(), client.clone())
            } else {
                tokio::sync::watch::channel(pp_hermes::supervisor::Health::up()).1
            };
            let (http_base, token) = (server.http_base(), server.session_token().to_string());
            Ok::<_, String>(Arc::new(Backend {
                server,
                health,
                client,
                http_base,
                token,
                _lock: lock,
                ownership,
            }))
        })
        .await
        .cloned()
}

#[derive(Clone, PartialEq)]
pub struct Catalog {
    pub groups: Vec<GroupSummary>,
    /// hosted room_id -> (member_id, label)
    pub members: HashMap<String, Vec<(String, String)>>,
    /// Kanban boards of this Hermes (for the Arm picker).
    pub boards: Vec<String>,
}

pub async fn load_catalog() -> Result<Catalog, String> {
    let b = backend().await?;
    let hosted = b.client.groups_list().await.map_err(|e| e.to_string())?;
    let mirror = b
        .client
        .bot_group_mirror()
        .await
        .map_err(|e| e.to_string())?;
    let members = hosted
        .iter()
        .map(|r| {
            (
                r.room_id.clone(),
                r.members
                    .iter()
                    .filter_map(|m| m.member_id.clone().map(|id| (id, m.label())))
                    .collect(),
            )
        })
        .collect();
    let boards = KanbanBoardPort::new(&b.http_base, &b.token, None)
        .list_boards()
        .await
        .unwrap_or_default();
    Ok(Catalog {
        groups: groups::summaries(&hosted, &mirror),
        members,
        boards,
    })
}

pub fn binding_for(room_id: &str) -> Binding {
    Binding::hosted("local-serve", "default", "default", room_id)
}

pub fn state_path(room_id: &str) -> PathBuf {
    let safe: String = room_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    data_dir().join("state").join(format!("{safe}.v1.json"))
}

/// The Chair bound when the room was armed (None = never armed / no Chair chosen). Reads the state file only.
pub fn chair_of(room_id: &str) -> Option<String> {
    let store = filestore::load(&state_path(room_id));
    store
        .record(&binding_for(room_id))
        .map(|r| r.chair_member_id.clone())
        .filter(|c| !c.is_empty())
}

/// The `@handle` Hermes routes to the Chair (the roster handle; the member id without its `m-` prefix when the roster has none).
pub async fn chair_handle(room_id: &str, chair_member_id: &str) -> Result<String, String> {
    let b = backend().await?;
    let rooms = b.client.groups_list().await.map_err(|e| e.to_string())?;
    let room = rooms
        .iter()
        .find(|r| r.room_id == room_id)
        .ok_or("room not found")?;
    // `chair` may be the bound member id, or the short name the transcript shows (the id without its `m-` prefix)
    let short = chair_member_id
        .strip_prefix("m-")
        .unwrap_or(chair_member_id);
    let m = room
        .members
        .iter()
        .find(|m| {
            m.member_id.as_deref().is_some_and(|id| {
                id == chair_member_id || id.strip_prefix("m-").unwrap_or(id) == short
            }) || m.handle.as_deref() == Some(short)
        })
        .ok_or("the Chair is not a member of this room")?;
    Ok(m.handle
        .clone()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| short.to_string()))
}

/// Local profiles for the member picker (read-only).
pub async fn load_profiles() -> Result<Vec<pp_hermes::groups::ProfileInfo>, String> {
    let b = backend().await?;
    b.client.profiles_list().await.map_err(|e| e.to_string())
}

/// A Desktop group from the mirror, by the key used in the rail (`mirror:<key>` without the prefix).
pub async fn mirror_room(key: &str) -> Result<(String, pp_contracts::MirrorRoom), String> {
    let b = backend().await?;
    let m = b
        .client
        .bot_group_mirror()
        .await
        .map_err(|e| e.to_string())?;
    let r = m
        .rooms
        .get(key)
        .cloned()
        .ok_or_else(|| "That Desktop group is no longer there.".to_string())?;
    Ok((r.name.clone().unwrap_or_else(|| key.to_string()), r))
}

/// WRITE (explicit owner action in the form): create the hosted room; optionally allow sends in it.
/// Returns the new room id. A failed allowlist write is reported but the room still exists.
/// A board requested by the plan is created FIRST (nothing else exists yet if that fails). If the room then fails, the board is kept
/// (`board_created` tells the form so a retry reuses it instead of clashing with it).
pub struct CreateFailure {
    pub message: String,
    pub board_created: Option<String>,
}

/// Every board slug Hermes has, archived ones included (for the New room form). Empty when it cannot be read.
pub async fn all_board_slugs() -> Vec<String> {
    let Ok(b) = backend().await else {
        return vec![];
    };
    KanbanBoardPort::new(&b.http_base, &b.token, None)
        .list_all_boards()
        .await
        .unwrap_or_default()
}

pub async fn create_room(plan: &crate::roomform::Plan) -> Result<String, CreateFailure> {
    let fail = |message: String, board_created: Option<String>| CreateFailure {
        message,
        board_created,
    };
    let b = backend().await.map_err(|e| fail(e, None))?;
    let mut made: Option<String> = None;
    if let Some((slug, name)) = &plan.board {
        KanbanBoardPort::new(&b.http_base, &b.token, None)
            .create_board(
                slug,
                name,
                &format!("Created by Konklav for the room “{name}”."),
            )
            .await
            .map_err(|e| {
                fail(
                    format!("the board '{slug}' could not be created ({e}); no room was created"),
                    None,
                )
            })?;
        made = Some(slug.clone());
    }
    let room = b
        .client
        .groups_create(&plan.room_id, &plan.name, &plan.members)
        .await
        .map_err(|e| {
            fail(
                format!(
                    "{e}{}",
                    made.as_ref()
                        .map(|s| format!(
                            " (the board '{s}' was created and is kept for the retry)"
                        ))
                        .unwrap_or_default()
                ),
                made.clone(),
            )
        })?;
    if let Some(db) = &plan.default_board {
        crate::uistore::set_default_board(&format!("hosted:{}", room.room_id), db);
    }
    if plan.allow_sends {
        let dir = data_dir();
        let mut cfg = pp_daemon::config::load(&dir).config;
        cfg.allow(
            &room.room_id,
            &format!("ALLOW {} via the New room form", room.room_id),
        );
        cfg.save(&dir).map_err(|e| {
            fail(
                format!(
                    "room {} was created but the allowlist could not be saved: {e}",
                    room.room_id
                ),
                None,
            )
        })?;
    }
    Ok(room.room_id)
}

/// Name, member count and message count of a live hosted room (for the removal confirmation).
pub async fn room_facts(room_id: &str) -> Option<(String, usize, i64)> {
    let b = backend().await.ok()?;
    let r = b
        .client
        .groups_list()
        .await
        .ok()?
        .into_iter()
        .find(|r| r.room_id == room_id && r.disbanded_at.is_none())?;
    Some((r.name, r.members.len(), r.latest_seq.unwrap_or(0)))
}

/// Remove a hosted room (owner action, typed confirmation in the UI). Order matters: the app stops observing first (no automatic
/// send can race the disband), then Hermes disbands, then the room list is read back. If Hermes refuses, or still lists the room as
/// live, the observation is restarted and the app's own state is left alone. Returns notes about anything the tidy-up could not do.
pub async fn remove_room(room_id: &str) -> Result<Vec<String>, String> {
    let b = backend().await?;
    let had = SERVICES
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|m| m.remove(room_id));
    if let Some(h) = &had {
        h.shutdown().await;
    }
    let was_running = had.is_some();
    let restore = |why: String| async move {
        if was_running {
            let _ = ensure_service(room_id).await;
        }
        why
    };
    if let Err(e) = b.client.groups_disband(room_id).await {
        return Err(restore(format!(
            "Hermes would not delete the room. Nothing changed. Technical: {e}"
        ))
        .await);
    }
    match b.client.groups_list().await {
        Ok(rooms) if rooms.iter().any(|r| r.room_id == room_id && r.disbanded_at.is_none()) => {
            return Err(restore("Hermes accepted the request but still lists the room as live; the app's own state was left alone".to_string()).await);
        }
        Ok(_) => {}
        Err(e) => return Err(restore(format!("could not read the room list back to confirm ({e}); the app's own state was left alone")).await),
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let notes = crate::roomremove::tidy(&data_dir(), room_id, stamp);
    crate::uistore::forget(&format!("hosted:{room_id}"));
    Ok(notes)
}

/// Every running service's latest status (for the tray summary).
pub fn all_statuses() -> Vec<pp_daemon::service::Status> {
    SERVICES
        .lock()
        .unwrap()
        .as_ref()
        .map(|m| m.values().map(|h| h.snapshot()).collect())
        .unwrap_or_default()
}

/// Owner allowlist (config.json). Default and fail-closed: nothing may be sent.
pub fn send_allowed(room_id: &str) -> bool {
    pp_daemon::config::load(&data_dir())
        .config
        .allows_sends(room_id)
}

/// One service per hosted room, started on demand and kept running (observation outlives selection).
/// The room port's send gate comes from the owner allowlist (default: closed).
pub async fn ensure_service(room_id: &str) -> Result<Handle, String> {
    if let Some(h) = SERVICES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|m| m.get(room_id))
        .cloned()
    {
        return Ok(h);
    }
    let b = backend().await?;
    let path = state_path(room_id);
    let store = filestore::load(&path);
    let board = store
        .record(&binding_for(room_id))
        .map(|r| r.board.clone())
        .filter(|b| !b.is_empty());
    let mut runner: Runner<SystemClock, HostedRoomPort, KanbanBoardPort, FilePersist> = Runner::new(
        Engine::new(store, SystemClock),
        binding_for(room_id),
        HostedRoomPort::new(b.client.clone(), room_id, send_allowed(room_id)),
        Some(KanbanBoardPort::new(&b.http_base, &b.token, board)),
        FilePersist::new(&path),
    );
    let cfg = pp_daemon::config::load(&data_dir()).config;
    runner.set_round_limit(cfg.soft_round_limit);
    runner.engine.ask_convention = cfg.ask_convention;
    runner.engine.briefing_convention = cfg.briefing_convention;
    let h = service::spawn(runner, b.ownership);
    let existing = {
        let mut g = SERVICES.lock().unwrap();
        let m = g.get_or_insert_with(HashMap::new);
        match m.get(room_id).cloned() {
            Some(e) => Some(e), // another caller raced us; keep the first
            None => {
                m.insert(room_id.to_string(), h.clone());
                None
            }
        }
    };
    if let Some(e) = existing {
        h.shutdown().await;
        return Ok(e);
    }
    // notifications for this room (first status is the baseline, so nothing fires for pre-existing state)
    let name = b
        .client
        .groups_list()
        .await
        .ok()
        .and_then(|rs| {
            rs.into_iter()
                .find(|r| r.room_id == room_id)
                .map(|r| r.name)
        })
        .unwrap_or_else(|| room_id.to_string());
    crate::notifier::spawn_watcher(
        name,
        h.status.clone(),
        pp_daemon::config::load(&data_dir()).config.notifications,
    );
    Ok(h)
}

/// Rooms whose persisted record is armed must be observed again after a restart.
pub async fn resume_armed() -> Vec<String> {
    let dir = data_dir().join("state");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return vec![];
    };
    let mut resumed = vec![];
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let store = filestore::load(&p);
        for rec in store
            .all_records()
            .filter(|r| r.armed && r.binding.route == "hosted")
        {
            if ensure_service(&rec.binding.room_id).await.is_ok() {
                resumed.push(rec.binding.room_id.clone());
            }
        }
    }
    resumed
}

pub async fn shutdown_services() {
    let hs: Vec<Handle> = SERVICES
        .lock()
        .unwrap()
        .take()
        .map(|m| m.into_values().collect())
        .unwrap_or_default();
    for h in hs {
        h.shutdown().await;
    }
}

// ───────────── transcripts ─────────────

/// Incremental reader of one hosted room's transcript.
pub struct HostedTail {
    pub room_id: String,
    pub cursor: i64,
    pub lines: Vec<Line>,
}

impl HostedTail {
    pub fn new(room_id: &str) -> Self {
        Self {
            room_id: room_id.into(),
            cursor: 0,
            lines: vec![],
        }
    }

    /// Pull everything after `cursor`; returns true if the transcript changed.
    pub async fn advance(&mut self) -> Result<bool, String> {
        let b = backend().await?;
        let mut changed = false;
        for _ in 0..1000 {
            let p = b
                .client
                .groups_log(&self.room_id, self.cursor, 200)
                .await
                .map_err(|e| e.to_string())?;
            let new = groups::lines_from_events(&p.events);
            if !new.is_empty() {
                self.lines.extend(new);
                changed = true;
            }
            let advanced = p.cursor > self.cursor;
            self.cursor = self.cursor.max(p.cursor);
            if !p.has_more || !advanced {
                break;
            }
        }
        Ok(changed)
    }
}

pub async fn load_mirror(key: &str) -> Result<(Vec<Line>, Option<u64>), String> {
    let b = backend().await?;
    let mirror = b
        .client
        .bot_group_mirror()
        .await
        .map_err(|e| e.to_string())?;
    let room = mirror
        .rooms
        .get(key)
        .ok_or_else(|| "That Desktop group is no longer there.".to_string())?;
    Ok((groups::lines_from_mirror(room), room.omitted))
}

/// Full transcript for either source (used by `--smoke`).
pub async fn load_transcript(key: String) -> Result<(Vec<Line>, Option<u64>), String> {
    if let Some(room_id) = key.strip_prefix("hosted:") {
        let mut t = HostedTail::new(room_id);
        t.advance().await?;
        Ok((t.lines, None))
    } else if let Some(k) = key.strip_prefix("mirror:") {
        load_mirror(k).await
    } else {
        Err(format!("unknown group key {key}"))
    }
}
