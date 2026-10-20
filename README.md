# Patch Parliament App (standalone, Rust)

Standalone Rust app (Dioxus 0.7 desktop UI + tokio core) that connects to Hermes through its own `hermes serve`.
Separate from the Desktop plugin in `../patch-parliament`.

- `crates/pp-contracts` shared serde types
- `crates/pp-hermes` spawn/own `hermes serve`, JSON-RPC client, read-only groups/mirror wrappers
- `crates/pp-core` domain core (M2)
- `crates/pp-app` Dioxus UI, tray, `--smoke`

Run: `cargo run -p pp-app`   Headless check: `cargo run -p pp-app -- --smoke`
Tests: `cargo test --workspace`; live read-only: `PP_LIVE=1 cargo test -p pp-hermes --test live`; lifecycle: `./scripts-lifecycle.sh`
UI demo HTML: `PP_DUMP_HTML=evidence/demo.html cargo test -p pp-app dump_demo -- --ignored`

Status/decisions: `docs/FRAMEWORK_DECISION.md`. Pinned against hermes-agent checkout at `~/.hermes/hermes-agent` (groups_bot_relay.py contracts).
Nothing here sends to any room; M1 is read-only.
