# M5 — board, binary discovery, bundle, autostart

## Board (read-only)
Hermes' Kanban lives behind `hermes serve`'s dashboard plugin routes, authenticated with the session token the app
minted for its own server (`X-Hermes-Session-Token` header for HTTP, `?token=` for the WebSocket).
- `KanbanBoardPort` (pp-hermes::kanban) implements `BoardPort`:
  - `tail_after(cursor, limit)` → WS `/api/plugins/kanban/events?since=&board=&token=`; drains frames until idle (first frame
    ≤1.2 s, then 0.9 s), honours `limit`, errors are errors (never an empty "all clear").
  - `read_task(id)` → `GET /tasks/{id}?board=`; 404 = confirmed missing (`None`), 5xx/transport = error.
  - `list_boards()` for the Arm picker (archived skipped). **No write route is ever called.**
- Unconfigured port (`configured()==false`) ⇒ runner behaves exactly as with no board. Arm selects the board slug
  (`BoardPort::select_board`); the slug is persisted in the record and restored on restart.
- UI: Board picker beside the Chair picker; the panel shows the goal's **link line**
  (`Patch-Parliament-Link: {"v":1,"goal_id":…,"room_id":…,"board":…}`, selectable) to paste into a card body, and the linked
  cards with live status (read-only; unreadable cards are labelled as such). Card text is escaped.
- Cards only enrol when their body carries this goal's link line (tested: an unrelated card is never enrolled or shown).

## Finding `hermes`
GUI launches (Finder, LaunchAgent) have no shell PATH. `locate::resolve_hermes_bin`: `PP_HERMES_BIN` → `config.json`
`hermes_bin` → PATH → `~/.local/bin/hermes` → `~/.hermes/hermes-agent/.hermes/bin/hermes` → Homebrew → `/usr/local/bin`.
Failure message lists every path tried. Verified with `env -i PATH=/usr/bin:/bin` (smoke passes).

## Bundle
`./scripts-bundle.sh [outdir]` → `dist/Patch Parliament.app` (release binary, generated .icns, Info.plist `com.patchparliament.app`,
ad-hoc codesign; `codesign --verify --deep --strict` passes). Ad-hoc signed ⇒ not notarized: first open from Finder may need
right-click → Open. `dist/` is git-ignored.

## Autostart (explicit owner action only)
`pp-app --install-autostart` writes `~/Library/LaunchAgents/com.patchparliament.app.plist` (RunAtLoad, `--background` ⇒ window
starts hidden, tray + observer run), pointing at the executable you ran it from — run it from the bundle in its final location.
`--remove-autostart` deletes it. It does not call `launchctl`; it takes effect at next login. Tested only against a throwaway
`PP_LAUNCH_AGENTS_DIR`; **nothing was installed into your real LaunchAgents.**

## Evidence
- 155 tests pass; clippy clean; `scripts-lifecycle.sh` 9/9.
- Live (read-only): `PP_LIVE=1 cargo test -p pp-hermes --test live live_kanban` — 1 board, 50 events ascending, one real task read,
  unknown id ⇒ `None`. Smoke arm with `PP_SMOKE_BOARD=default` in a throwaway data dir: board selected, link line produced.
- Bundle executable: `--smoke` from a Finder-like env passes; `--background` runs with no window and the hermes server up; SIGTERM exits clean.

## Not done / limits
- Board is only exercised read-only against your real board. A full "linked card completes ⇒ continuation fires" run needs a
  card written to the board — that is a write to your Kanban, so it's covered by fixtures (daemon + core tests), not live.
- The `--isolated` server still sees the global Kanban DB (it listed your real `default` board).
- Notarization / Developer-ID signing, auto-update, Windows/Linux: not attempted.
- Click-through of the new Board picker not driven (no display automation).

## Live board test (owner-approved: ONE unassigned card on the `default` board, archived afterwards)
`pp-app --m5-live pp-throwaway-hosted default` (throwaway data dir; refuses with exit 3 unless the room is allowlisted):
1. composed a human request, armed with board `default` → link line produced (goal `0b599aed…`)
2. created card `t_596b03a5` through `hermes kanban create` with the link line in its body (no assignee — nothing executed it)
3. members answered; root #1 sent (`episode_bounded_continuation`, accepted); room then idle
4. `hermes kanban complete t_596b03a5` → the app read the board event over the real WS route, matched the link line,
   enrolled the card, showed it as `done`, **waited for the room to finish its native round (`waiting_native`, ~2.5 min)**,
   then sent root #2 (`combined`, accepted) listing "task t_596b03a5 completed (event 6145)" and "done — PP live test card"
5. the Chair acknowledged the delivered card result; pause + native stop → `Confirmed`; card archived (`status: archived`)
Persisted: both intents accepted, `enrolled=[t_596b03a5]`, `board_cursor=6145`, disarmed. No orphan server.
Side effects on your real Hermes data: 1 card created → completed → archived (it remains in the archive; 3 task events), 2 roots + 1 request in the throwaway hosted room.
Observed, not a bug: the board-result root is deliberately deferred until the room's current native round ends (no interleaving).

## Follow-up: UI click-through + Finder launch (known issues #1 and #2)
- **Window self-test** (`PP_UI_SELFTEST=<group name>`, `./scripts-ui-selftest.sh [binary]`): a JS driver injected with
  `document::eval` clicks and types in the REAL webview and reports each step to stdout (no OS-level automation).
  18 steps: rail → observer panel → compose box/Stop only for allowlisted rooms → Send disabled when empty → typing enables →
  Send posts ("Sent.", draft cleared, message appears in transcript) → board picker lists boards and sticks → Chair default →
  Arm (board in link line) → Check now → Pause → re-Arm → native Stop (disarms).
  Result: 18/18 PASS from the dev binary AND from `Patch Parliament.app` launched through LaunchServices
  (`open -n --env … --stdout …`, i.e. the Finder path, no shell PATH).
- **Bug found by it and fixed:** the Chair picker's default was computed once on the first render (before any room was
  selected), so in the real UI the Chair was always "(no Chair)" unless picked by hand. Now derived from the current members
  each render; an explicit pick wins. The live harnesses had hard-coded the Chair, which hid this. (A test expectation was also
  wrong: native Stop disarms continuation, so the panel shows Arm afterwards.)
- Finder launch: server spawned (child of the app), data dir populated, SIGTERM → app and its `hermes serve` exit, pid file cleared.
- Gatekeeper: `spctl` says "rejected" (ad-hoc signature, not notarized). The bundle built here has no quarantine attribute and opens
  fine; a copy that is downloaded/AirDropped gets quarantined and needs right-click → Open once. Fixing that needs a paid
  Developer ID + notarization (not attempted).
- Side effects: two more short test messages in the throwaway hosted room (+ member replies). Nothing else touched.

## Follow-up: single instance, tray menu, --status (from the user's manual test)
- **Single instance is now enforced.** The GUI takes the owner lock at startup; a second launch pings the first over
  `ui.sock` ("show"), prints "already running (pid N)" and exits 0, so the first window is raised (verified: a hidden
  `--background` instance goes hidden → visible when a second copy is launched). `open -n` and raw-binary launches are covered
  because the lock is the authority, not LaunchServices. Diagnostic modes (`--smoke`, `--status`, `--m4-live`…) are not GUI
  instances: they still start read-only (`Unverified`) next to a running app.
- **Tray menu fix.** Dioxus installs one global muda menu handler (first setter wins) and delivers tray-menu clicks as
  `MudaMenuEvent`; my code only listened for `TrayMenuEvent`, so "Show"/"Quit" never fired. Now both are handled.
  Left-click still shows the window; the menu opens on right/Ctrl-click (`menu_on_left_click=false`).
  NOT verified by automation (a tray menu cannot be clicked without OS accessibility automation) → T2/T3 in `MANUAL_TESTS.md`.
- **`pp-app --status`** reads the owner lock and the server pid file (not `ps | grep`; the server runs under a Python wrapper
  whose command line never contains "serve"). `scripts-lifecycle.sh` now judges liveness by pid file, so a real running app can't
  disturb it, and has 17 checks (was 9).
- `scripts-test-card.sh` and `docs/MANUAL_TESTS.md` added.

## Follow-up: several cards at once; the root teaches the council the link line
- **Gap fixed:** the link line used to be shown only in the UI, so cards created by the Chair/agents were never tracked. When a
  board is selected, every root now contains the exact line (alone on its own line, single source `root::link_line`, parsed by the
  same code that matches cards) plus one instruction: "if you create cards for this work, put this exact line in each card body;
  cards without it are not tracked". No board selected ⇒ no such text.
- **Multi-card behaviour (fixture tests):** results arriving together coalesce into ONE root; a result arriving while a root is
  outstanding is queued (not lost, not interleaved) and goes out with the next root; every root lists ALL linked cards with status;
  a 40-card burst is one ~3.5 KB root naming all 40 (hard limit 64 KB ⇒ explicit overflow hold + attention, never truncation).
- **Live (`pp-app --m6-live pp-throwaway-hosted default`, throwaway data dir):** link line read OUT OF the posted root text;
  harness created 3 unassigned cards with it, completed A+B back-to-back while the room was busy and C right after root #2.
  Result: root #2 named A and B in one root (and not C); root #3 named only C. No extra cards appeared on the board; the 3 test
  cards were archived. (First attempt failed because of the harness, not the app: the Chair never declares done, so the room never
  went idle and the app kept sending its normal decision roots about once a minute — by design, no round cap.)
