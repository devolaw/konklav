# Handoff — Patch Parliament Nous Alt v2

Prototype: `index.html` (single file, offline). Deep links: `index.html#needs,light,phone,sim` (state name, theme, phone-width frame, open the Sim drawer). Source: `src.html`; `./build.sh` inlines the font. `test.js` is the in-page test (paste into the console at any width; prints PASS/FAIL). v1 is kept in `v1/`.

No file under `crates/` was changed.

## Model
- **engine:** ok · starting · failed · reconnecting
- **room (hosted):** armed · paused · sends(posting) · chair · asks[] · unread · briefing(none/fresh/stale) · askChair(idle/waiting/overdue) · rounds used/cap · trouble(held?) · stuck[] · stalled(canRetry?) · cards[] · verdict · sent[] · decisions[]
- **room (mirror):** read-only, messages only
- **navigation (owner):** selected room · page (room / transcript / observer) · form (new / import) · sheet (arm / remove)
- `phase(room, engineOk)` collapses the room into one name: mirror → offline → needs → holding → trouble → stuck → paused/off → roundsfull → working/quiet. Everything on screen derives from it plus flags.

## Events (the only things that change state from outside)
Hermes starting / unreachable / connection drops / back; council asks you; new messages; all cards finish; Chair writes a summary; summary goes stale; member keeps failing / recovers; Hermes holds a turn (retryable / Desktop-only) / hold clears; linked card stuck / moves; rounds hit the cap; `--allow-sends` run / revoked.
Owner actions: select room, open page, arm (sheet), pause, check now, stop, answer / reply / dismiss, carry on, retry, resume rounds, release / wait stuck card, allow +N, ask the Chair, mark read, new room / import, remove (typed name).

## Drawn only when (registry in `index.html`, `REG`)
- `+ New room` — engine ok. Room list — engine ok and ≥ 1 room.
- Primary button — Arm/Arm again (off/paused), Pause (working/quiet), Import (mirror); none while a needs/holding/trouble/stuck/roundsfull block is on the page or the engine is not ok.
- "Posting off" tag — hosted and posting off.
- Needs you — asks > 0. Option buttons + Reply — posting on and engine ok. Dismiss / Show message — always.
- Hermes holding — stalled. Carry on — retryable and engine ok. Ask Hermes to retry — also posting on.
- Member trouble — trouble. Resume rounds — rounds held.
- Stuck work — stuck > 0. Round allowance block — used ≥ cap. Allow +N — also posting on.
- Where things stand — hosted. "May be out of date" — stale. Ask the Chair — posting on, engine ok, Chair known, not on hold, none in flight. Waiting line — request in flight.
- Round/cards line — armed. Observer row — hosted. Composer — hosted, posting on, engine ok, room or transcript page; Send button — text present.
- Transcript: Mark all read + new marker — unread > 0.
- Observer: Arm — not armed and no block owning the action; Pause — armed and none; Check now — armed; Stop discussion — posting on and armed; Linked cards/link line/adopt — armed; History — anything sent or ≥ 2 decisions; Remove — hosted and engine ok.
- Form: Create room — all fields valid (else the first problem is shown); board name — board switch on; member Remove — > 1 member.

## Port notes (Dioxus)
- `ui.rs::View` today draws every section in one scroll. Replace with: `RoomList`, `RoomPage`, `TranscriptPage`, `ObserverPage`, `RoomForm`, plus a `phase()` function (pure, unit-testable like `status_line`) next to `readview.rs`. The existing predicates (`can_arm`, `can_pause`, `sends_on`, `limit_hit`, `read.asks`, `stalled`, `member_trouble`, `trouble_held`, `stuck_work`, `ask_state`, `unread_messages`, `sent_total`, `is_mirror`) map 1:1 onto the registry.
- Layout: a CSS container query on the shell (`container: app / inline-size`) works in the Dioxus webview as well as in a browser, so the same CSS serves the desktop window and a future web/mobile build.
- Keep existing element ids (`#arm`, `#pause`, `#compose`, `#send`, `#retry`, …) so `scripts-ui-selftest.sh` keeps working; hidden elements must simply not exist in the DOM.
- Dropped from the UI (still available in data): per-speaker hide and Chair/Needs-you/Cards filters, source labels, member counts in the list, display-name column in the form (behind a link).
- Replace `assets/app.css` variables with the token table in `DESIGN.md`; embed Courier Prime 400/700.

## Verification (self-check, not independent review)
- `node --check` on the extracted script: OK.
- `test.js`: 47 PASS / 0 FAIL at 1440, 820 and 390 px frame widths (mobile emulation for the last two). It covers: no state controls inside the app; each event changes the screen as specified; answer/composer/ask controls vanish and return with posting; trouble/hold/stuck/rounds/ask-Chair flows; observer controls per state; typed-name removal; mirror; import and new-room form; transcript; connection screens; **every tap target ≥ 44 px and no horizontal overflow in 14 key states**; and registry == DOM across all 26 named states.
- Rendered and inspected: phone (390×844, 6 states + list/needs/working/form), desktop 1440×900 (4 states, dark and light).
- Not done: native Dioxus render, screen-reader pass, landscape phone, real device.
