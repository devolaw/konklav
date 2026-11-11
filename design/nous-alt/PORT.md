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

## Motion (added on the same branch)
Principle: motion explains a change the app made by itself; it never decorates. CSS only (no JS), `transform` / `opacity` / `clip-path` / colour only, no shadow, blur or bounce. Tokens: `--t-fast` 120 ms (feedback), `--t` 200 ms (arrival), `--t-slow` 320 ms (needs you), one easing `cubic-bezier(.2,.7,.2,1)`.
- Feedback: hover/press on buttons, rows and nav rows (1 px press, arrow nudges 6 px), the room-list selection bar, the checkbox tick.
- A new room or page: the page node is replaced (keyed), so its children rise in with a 40 ms stagger. Room-list rows stagger in once.
- The state changed by itself: the state sentence and the room-list blurb are keyed by their phase/label, so they re-enter instead of changing silently.
- Needs you: the solid block and bordered alerts are wiped in left to right (320 ms); a hot room row is wiped in the same way.
- Results: a notice arrives inverted (accent flash) and drops in; each new message is a new node, so it replays. The engine banner drops in. "New since you last looked" wipes in. Drawers fade their rows in. Sheets: scrim fades, sheet rises from the edge (phone) or just below (wide).
- Only entrances animate (a removed node is simply gone). The loading dots are the only loop.
- `prefers-reduced-motion: reduce` switches every animation and transition off.

Checks: unit test `motion_is_defined_cheap_short_and_switched_off_for_reduced_motion` (every animation has keyframes, no shadow/blur, nothing animates layout properties, only the loader is a long loop, reduced-motion block present); two live self-test steps prove the page node and the notice node are really replaced in the Dioxus webview (a plain `key` on one element did not do it; the fix is a keyed one-item `for`). Browser check of the real DOM+CSS: 15 animations on mount, 0 once settled, 0 with reduced motion; a frame frozen at 35 % looks right. Not checked: how it feels on a real device, dropped frames under load.

---

## v7 + plain-words port (2026-11-04)

The app now draws the v7 design (Field / Chat / Summary / Autopilot, filled `.blk` blocks, icon sprite, 3-tile answer grid) and uses the words in `WORDING.md`.

- CSS is generated: edit `src.html`, run `tools/gen-app-css.py` (never hand-edit `crates/pp-app/assets/app.css`).
- Wording lives in Rust too: `pp-core/health.rs`, `pp-hermes/supervisor.rs`, `pp-app/{phase,observer_view,readview,roomform,roomremove,main,backend}.rs`. Raw system text is kept only under a "Technical" label.
- `ago()` in `readview.rs` makes sure nothing reads "just now ago".
- App tests lint every screen and state for jargon, label length, unnamed icon buttons and fold controls (all mutation-checked), plus an update-render test (Dioxus keyed siblings panic if keyed by repeating text).
- Live self-test (`scripts-ui-selftest.sh`): 61 pass, 1 fail. The failure is Start → `catching_up` (room log fact refused), present in the old bundle too, independent of the UI. Add task / check now / pause / continue / stop therefore were not exercised live.
- Not done: the prototype (`src.html`, `test.js`) still shows the pre-wording words; the app is the source of truth for wording. Rust sweep left alone on purpose: dev CLI output and text sent *to* Hermes (`root.rs`).
- Bundle swapped into `dist/` after the user's "go"; backup in `dist/backup-*-prewords/`.

---

## Navigation: home hub (2026-11-04)

- A hosted room opens on **Home** (`Page::Room`, the former Summary page, no "Summary" heading). Header: room name, `Autopilot <state>` (opens Autopilot's page) and the one control (Pause icon / Start / Continue, hidden while something needs the owner or an action is running).
- Messages (`Page::Chat`) and Tasks (`Page::Tasks`, split out of the Autopilot page) open from two bars under the state. What needs the owner (`Page::Field`) opens from a `1 needs you` bar. Every sub-page goes back to Home (`#back-home`); a Desktop copy has no home and its conversation goes back to the room list.
- The conversation no longer carries autopilot controls (only a Desktop copy keeps "Make a copy").
- The design prototype (`src.html`) was not updated; the app is the reference.
