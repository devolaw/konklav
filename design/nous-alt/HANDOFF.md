# Handoff — Patch Parliament Nous Alt v5 (v3 + graphics, no redundant outlines; see DESIGN.md "v4" and "v5")

Prototype: `index.html` (single file, offline). Deep links: `index.html#needs,light,phone,sim` (any of the 50 named states in `JUMP`, theme, phone-width frame, open the Sim drawer). Source `src.html`; `./build.sh` inlines the font.
Earlier versions: `v1/`, `v2/`. Compatibility evidence: `COMPAT.md`. No file under `crates/` was changed.

## Run the checks
`tools/run-wk.sh` — rebuilds, re-extracts the app's ids from the current source (`tools/extract-app-ids.py` → `app-ids.json`), runs `test.js` in WKWebView at 1440 / 820 / 390 px and runs the id-coverage gate (`tools/coverage.py` against `removed-ids.json`). Needs Xcode's Swift toolchain (compiles `tools/wkwebview-runner.swift` on first use). Exit code 1 if any check fails or any app id is neither drawn nor listed as removed.

## Model (mirrors the app's structs)
- **catalog / engine:** `Rail::Starting` → catalog loading; `Rail::Failed(e)` → catalog failed (full-screen message with the error); `engine_banner()` text → strip above the app.
- **room pane:** ready · loading · failed(error) (`Pane`).
- **observer (`ObserverView`):** armed, hasRecord, disarm reason (user / stop / chairDone), ownership, sends, chair (+inferred), board, target, outstanding root, lastOutcome/lastError, readFailures, saveUncertain, rounds used/cap(None)/by, native_pending, native_ignored, member_trouble + trouble_held, stuck_work, tasks, mentioned cards.
- **read (`ReadView`):** asks (reminders, explicit, from_briefing), mentions, verdicts, unread/words/marker, briefing (+stale, older), ask state, sent log, rows.
- `phase(room, engineOk)` = mirror → loading/failed → offline → holding → trouble(armed ∧ held) → needs → stuck → roundsfull → fulfilled/stopped/paused/off → working/quiet.

## Events (state changes from outside) and owner actions
Events: Hermes starting / unreachable / engine restarting / back; no rooms; room loading / failing; council asks you; new messages; cards finish; Chair writes a summary / summary stale / none / only guessed / unknown / declares done; members failing (held / not held) / recover; Hermes holds a turn (retryable / Desktop-only) / clears; card stuck / moves; ownership lost; save fails; prepared round not sent; rounds hit the cap / no limit; `--allow-sends` run / revoked. Sim also pre-sets the next send / create / remove result (not confirmed, rejected, fails).
Owner actions: select room, open page, arm (sheet: Chair, board), pause, check now, stop, answer / reply / dismiss, carry on, retry, hold again, resume, release / wait on a stuck card, allow +N, ask the Chair, mark read, adopt / track, new room / import, remove (typed name).

## Drawn only when
Single source of truth: `REG` in `index.html` (id, page, predicate, reason, DOM selector). The Sim drawer lists, for the page in view, what is drawn and why the rest is not; `test.js` section F asserts registry == DOM for every entry in every state and page. Summary of the rules:
- Rail: `+ New room` — engine ok, catalog ready, not already creating. Hot row — questions waiting.
- Header (room page): primary — Arm / Arm again (off, paused, stopped, fulfilled), Pause (working, quiet), Import (mirror); none while a needs / holding / trouble / stuck / roundsfull block is on the page, the pane is not ready, or the engine banner is up.
- Blocks: holding (per pending turn), ignored note, ownership unverified, member trouble (+ Resume only if held), needs you (+ options/Reply only if posting on), tagged-you line, stuck work, round allowance (+ Allow only if posting on).
- Where things stand: summary or rule list; stale chip; earlier summaries; Chair line (+ "guessed"); waiting/overdue note; Ask the Chair (hosted, posting on, engine ok, Chair known, no pending turn, none in flight) else a reason line only for "no Chair" / "Hermes holding".
- Composer: hosted, posting on, engine ok, pane ready, room or transcript page; Send only with text.
- Observer page: Arm (not armed), Pause (armed), Check now (always while engine ok), Stop (posting on), posting-off note with `--allow-sends`, Details (always), Linked cards (cards, or board), Link line (record + board), Adopt (armed + board; Track only with text), History (anything sent or ≥ 2 verdicts), Remove (engine ok).
- Form: Create only when valid (rules from `roomform.rs`), board field only when ticked, board clash message, server error beside Create.

## Port notes (Dioxus)
- Keep the app's ids: the prototype marks every drawn element with `data-appid="<existing id>"` (dynamic ids as prefixes). In the port these become the real `id`s; hidden elements must not exist in the DOM.
- Selftest selectors kept as classes: `li.item`, `.opt`, `.expand`/`.collapse`, `.log`, `.msg`, `.msg.auto .autoline`, `.obs-card`, `.rf-member/.rf-profile/.rf-handle/.rf-display`.
- Replace `View` with `RoomList`, `RoomPage`, `TranscriptPage`, `ObserverPage`, `RoomForm`, `Notice`, plus a pure `phase()` beside `status_line()` with unit tests. All predicates exist today.
- Layout: `container: app / inline-size` on the shell, `@container (min-width: 960px)` split view; works in the Dioxus webview.
- Tokens + fonts: `DESIGN.md`; embed Courier Prime 400/700.
- Test impact: see `COMPAT.md` ("Not verified").

## v4 port notes
- Icons: port `icons.svg` as one inline `<svg>` sprite (an `Icon { name }` component rendering `<svg class="ic"><use href="#i-name">`), keep `aria-hidden`.
- Add `Glyph(phase)` next to `phase::blurb` (table `PG` in src.html), `Hemicycle(members, asking, failing, speaker, chair)` as an SVG component, `Meter`, `Pips`.
- All v3 element ids are kept (125 ids; coverage gate 124 drawn + 1 removed). Icon buttons keep their ids; self-test text lookups (`textContent` of buttons) must use `aria-label` instead for icon-only ones.
- v3 files are in `v3/`. Motion from the Dioxus port still applies; add `spin` for the loader icon.


## v6–v7 (current; v7 = block layout + answer grid, see DESIGN.md)
Source: `src.html` (logic from v3 + the v6 stylesheet and render layer), build `./build.sh` → `index.html`. Tests: `tools/run-wk.sh` (130 checks × 3 widths + id coverage). Earlier versions are in `v1/`..`v5/`; the directions board is `directions.html`. Screens and rules: see DESIGN.md "v6". Port to Dioxus is **not** done; it needs the owner's go, and `ui.rs`, `assets/app.css` and `selftest_js` must follow the five screens.
