# Port of Nous Alt v3 into the Dioxus app — branch `ui-nous-alt`

Nothing here touches `dist/` or the running bundle. Build, tests and the live self-test ran from `target/debug` with a throwaway `PP_DATA_DIR`.

## What changed
- `crates/pp-app/src/phase.rs` (new): one pure `phase()` (Mirror, Loading, Failed, Offline, Holding, Trouble, Needs, Stuck, RoundsFull, Fulfilled, Stopped, Paused, Off, Working, Quiet) in the app's own priority order, plus `primary()` (the one header button for calm phases) and the room-list wording. 6 unit tests.
- `ui.rs`: rewritten around the phase. Three pages per room (Room summary, Transcript, Observer), a persistent notice bar, engine banner above everything, Arm and Remove as sheets, hidden-not-disabled controls. All production element ids are kept (see `app-ids.json`).
- `app.css` + `fonts.css`: the Nous Alt stylesheet (Courier Prime embedded, dark/light by `prefers-color-scheme`, split view at 960 px container width, bottom sheets under 700 px).
- `observer_view.rs`: `has_record`, `disarm`, `ownership_unverified`, `needs_look` added to the view.
- `roomform.rs`: `problems()` lists every form problem in form order (name, members, board); `plan()` reuses it.
- `main.rs`: `on_back`, `on_dismiss_notice`; a refused Arm is now reported ("Could not arm: <reason>") instead of silently doing nothing; the UI self-test re-pointed to the new pages.
- `readview.rs`: dead code removed (`Filter`, `visible`, `Tone`, `status_line` and their tests).

## Checks run
- `cargo test --workspace`: pp-app 89 passed (+2 ignored dump helpers), pp-core 166, pp-daemon 37, pp-hermes 25, pp-contracts 4; 0 failed.
- Live self-test (`scripts-ui-selftest.sh`, real window, real Hermes, throwaway room + throwaway rooms/boards that it removes): **60 PASS, 1 FAIL**. The failure is the same step that fails with today's bundle (see below).
- Real DOM + real CSS dumped from the Dioxus tests (`PP_DUMP_DIR=… cargo test -p pp-app dump_states -- --ignored`) and viewed in a browser at 1440 px dark and 390 px light.

## Known issue found while testing (not caused by this port)
In the throwaway room, Arm is refused with `catching_up`: "Malformed or foreign room fact" (`pp-core/src/catchup.rs` `ForeignFact`, cursor 0). The room log holds an event whose room id / authority epoch the app does not accept. `dist/Patch Parliament.app` (the current build) fails at the same step. Consequence: self-test steps for adopt / Check now / Pause / re-Arm / Stop are reported as SKIPPED, not passed. The UI side is covered by unit tests; the live path needs a healthy throwaway room.

## Deliberate differences (same as COMPAT.md)
- No transcript filters. Create room is drawn only when the form is valid (`#rf-problem` shows the first problem; `#rf-error` is server-side only).
- Self-test: `#observer`, `#board`, `#chair` moved (Observer page, Arm sheet); `Send`, `Track`, `Create`, `Remove` confirm are absent instead of disabled; switches use `aria-checked`.
- Room list shows each room's blurb from what the app knows without opening it: the open room's phase, other rooms' open-question count; otherwise "Live room" / "Read-only copy".

## Not verified
Real device / touch, screen reader, landscape phone, window resize in the live webview, Arm→Pause→Stop live (blocked above).
