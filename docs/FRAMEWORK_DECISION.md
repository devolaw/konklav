# Patch Parliament App — framework decision (draft, 2026-10-20)

Status: CONFIRMED by owner 2026-10-20 (Dioxus). M1 implemented; spike results below.
Relationship: the existing `patch-parliament` Desktop plugin is kept as is. This is a separate, standalone app that talks to Hermes over its backend API.

## Requirements (from owner)
- Standalone app with its own UI; connects to the Hermes agent backend (like hermes-browser-extension).
- Rust in both backend and frontend.

## Requirements (derived)
- R1 Continuation observer must outlive any window (the plugin's weakness: window lifetime != controller lifetime).
- R2 Live room log + board UI, markdown, streaming updates; seven-surface workspace.
- R3 Typed contracts shared by backend and UI (port `src/contracts.ts` once, to serde structs).
- R4 Keep the Hermes boundary thin: JSON-RPC over WebSocket (`/api/ws?token=`) for groups.* / kanban; REST on API server (8642, API_SERVER_KEY) for sessions/chat/jobs only.
- R5 macOS first; Linux/Windows nice-to-have.

## Hermes connection facts (source-inspected, hermes-agent local checkout)
- `hermes serve [--port N]` = JSON-RPC/WebSocket gateway the Desktop uses. Auth: session token, header `X-Hermes-Session-Token` or `?token=` on `/api/ws`. Token is per-process unless `HERMES_DASHBOARD_SESSION_TOKEN` is set at spawn.
- API server (`gateway/platforms/api_server.py`, default 8642, `API_SERVER_KEY`) exposes sessions/chat/responses/jobs/capabilities. No `groups.*`.
- `groups.*` RPCs (list/create/state/send/log/...) live in `tui_gateway/methods_groups.py` (hosted rooms, `shared-state.db`).
- Consequence: the app should spawn and own its own `hermes serve` with a token it mints, rather than scrape the Desktop's ephemeral token.
- Open P0: Desktop "Bots" groups (hermes-bots plugin storage) are NOT hosted rooms; whether the app can see/drive them is unproven.

## Candidates
| Option | Fit | Main cost |
|---|---|---|
| Dioxus 0.7 (desktop + optional web) | Pure Rust UI compiled native (no WASM needed for desktop), RSX components, hot-patching, same crate builds to web | Younger ecosystem; tray/autostart less polished than Tauri |
| Leptos 0.8 + axum (+ Tauri shell) | Mature web, fine-grained reactivity, SSR | Needs wasm32 target + trunk/cargo-leptos; desktop needs Tauri as second layer |
| Tauri 2 + Yew/Leptos | Best shell (tray, autostart, updater, single-instance, signing) | UI is WASM + JS glue; two build pipelines |
| egui/eframe | Simplest pure Rust | Weak rich text/markdown/accessibility for a chat-heavy UI |
| Iced / Slint / GPUI | Native rendering | Rich-text chat, markdown, selection/copy are costly to build |

## Decision (proposed)
- Daemon core: tokio + axum 0.8, tokio-tungstenite (Hermes WS), reqwest, rusqlite (local state), serde.
- UI: Dioxus 0.7 (desktop first), talking to the core through typed in-process calls (desktop) or HTTP/WS (web build).
- Workspace: `pp-contracts` (serde types shared) / `pp-core` (state machine + observer, no IO) / `pp-hermes` (client) / `pp-daemon` (axum, SQLite) / `pp-ui` (Dioxus) / `pp-app` (shell, tray, `--headless`).
- Runner-up if Dioxus fails the spike: Leptos CSR + axum, wrapped in Tauri 2.

## Spikes before committing
1. S1 Rust client spawns `hermes serve` with minted token, calls `groups.list` over `/api/ws`.
2. S2 Dioxus desktop: window + tray, close-to-tray, observer task keeps running.
3. S3 Render a streamed room log (~2k messages) with markdown without jank.
4. S4 Decide Desktop-Bots-group visibility (P0 above).

## Spike results (2026-10-20)
- S1 PASS: `pp-hermes` spawns `hermes serve --isolated` on a free port with a minted token, connects to `/api/ws?token=`, `groups.list` returns hosted rooms; `groups.log` pages read (431 lines from a throwaway room). Live test: `PP_LIVE=1 cargo test -p pp-hermes --test live`.
- S4 RESOLVED: Desktop bot groups ARE readable through `profiles.list` -> default profile `ui_meta["hermes-bots-groups"]` (v3 envelope; bounded, head-trimmed, may lag). The user's "Patch Parliament Throwaway Room" is visible this way. They are READ-ONLY for this app: the Desktop orchestrates those rounds client-side, so the app cannot drive them. Driving requires hosted rooms (`groups.send`).
- S2 PARTIAL: Dioxus desktop window opens (verified via CoreGraphics window list: 1100x792, on-screen). Tray icon + close-to-tray + Show/Quit are implemented; click-through behaviour not interactively verified (no display automation). Process lifecycle verified by `scripts-lifecycle.sh`: SIGTERM leaves no hermes server; a SIGKILL leftover is reaped (pid + start-time match) on next start.
- S3 PASS (VDOM level only): 2,000 markdown messages -> 663 KiB HTML in ~12 ms (release) / <0.1 s (debug). Webview layout/scroll cost not measured; add virtualisation if needed.

## Decisions taken during M1
- D-A: The app owns its `hermes serve`; never reads the Desktop's token.
- D-B: Mirror rooms are labelled "Desktop · read-only" with a lag/omitted banner; hosted rooms "Hosted · live".
- D-C: Room text is untrusted: raw HTML shown as text, only http(s)/mailto links, images never load (tested).
- D-D: Child lifecycle = kill_on_drop + signal handler + LoopDestroyed hook + pid-file reaping.

## Milestones
- M1 (done): read-only workspace (rail, transcript, markdown, tray).
- M2 (done, see M2_PORT_MAP.md): decision controller + change observer in `pp-core`, `HostedRoomPort` in `pp-hermes`; read-only, live gates closed.
- M3 (done, see M3_RESIDENT.md): resident observation service, owner lock, atomic per-room state files, live transcript, observer panel. (rusqlite dropped: one JSON `state.v1` file per room with atomic replace keeps plugin/Rust state compatible.)
- M4: compose door (`groups.send`) on hosted rooms only, behind an explicit enable switch.
- M5: Kanban/board plane, Decisions/Tasks surfaces, packaging (.app bundle, icon, autostart).
