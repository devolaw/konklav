# M3 — resident observation

Status: implemented + locally verified. Automated sends remain OFF (the room port is built with the gate closed);
arming is local state only.

## Pieces
- `pp-daemon::service` — one tokio task per hosted room owns its `Runner` (operations serialized by ownership).
  Cadence 5 s, doubling to 60 s on consecutive *incomplete* reads; held/waiting/quiet are healthy reads.
  Commands: arm (target: none / event / latest human), pause, stop, refresh, shutdown. Publishes `Status` on a `watch` channel.
  No outer timeout around a decision cycle (cancelling a send mid-flight would strand a `pending` root); per-call deadlines
  live in the RPC client (10 s reads, 30 s send).
- `pp-daemon::lock` — exclusive `owner.lock` (std `File::try_lock`, dropped by the OS on any exit incl. SIGKILL).
  Holder ⇒ `Ownership::ProcessLock` (may decide); others ⇒ `Unverified` (read-only, decisions held with an Attention row).
- `pp-daemon::filestore` — `state.v1` JSON, atomic replace (tmp → fsync → rename → fsync dir); corrupt file is moved to
  `.corrupt` and reported as recovery-needed. One file per room (`state/<room>.v1.json`) so services never overwrite each other.
- `pp-app` — `backend.rs` (server + lock + service registry + `resume_armed`), `observer_view.rs` (status → human text),
  observer panel in `ui.rs`, live transcript (hosted: incremental `groups.log` every 3 s; mirror: re-read every 10 s),
  tray keeps services running when the window is hidden.

## Decisions / findings
- The send gate is part of the change signature (`observe(ownership, gate_open)`) and its single source of truth is
  `RoomPort::sends_enabled()`. Found by the restart test: after the gate opened, a persisted *refused* attempt was never retried
  because the facts hadn't changed. Opening the gate is now a change; the SAME intent is sent once (no second mint).
- Pid-file reaping must be owner-only. A second process used to reap the shared `hermes-serve.pid` and kill the live owner's
  server (found while checking cross-process ownership). Now only the lock holder tracks/reaps; non-owners rely on
  kill_on_drop + signal handler.
- Attention text is rendered as text (escaped); markup in room content cannot reach the DOM.

## Evidence (all local; real Hermes only for read paths)
- `cargo test --workspace`: 129 tests; clippy clean.
- Service tests use tokio paused time: immediate first observation; 5 s cadence decides once and never re-sends; backoff
  5/10/20/40/60/60 s then recovery; refresh bypasses the timer; pause immediate; unverified owner never decides; closed gate ⇒
  refused + zero sends; restart over the state file resumes the same intent and sends it exactly once after the gate opens.
- `pp-app --smoke` (real Hermes, throwaway data dir): service observed, armed locally, `sends_enabled=false`, no outstanding root.
  Re-run on the same dir ⇒ `resumed armed rooms: [tc-acceptance-throwaway]`, armed before re-arm.
- `./scripts-lifecycle.sh` (9 checks): SIGTERM clean; SIGKILL leftover reaped by next owner; second process Unverified and does
  not kill the owner's server; ownership passes on exit.

## Not done / next
- No interactive click-through of the Arm/Pause/Check-now buttons (no display automation); their handlers call the tested service API.
- Stop (native `groups.stop`) is in the service but deliberately not exposed in the UI yet (it acts on the room).
- Board (B) is still absent; Chair must be chosen at arm time (default: a member labelled "chair", else none).
- M4: compose door + enabling sends (owner approval required); M5: Kanban/Decisions/Tasks, .app bundle, autostart.
