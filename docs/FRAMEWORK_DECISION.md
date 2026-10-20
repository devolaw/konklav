# Patch Parliament App — framework decision (draft, 2026-10-20)

Status: PROPOSED, awaiting owner confirmation. No code yet.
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
