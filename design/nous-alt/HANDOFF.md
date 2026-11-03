# Handoff — Patch Parliament Nous Alt redesign

Prototype: `index.html` (single file, offline). Open it with a hash to jump to a state, e.g. `index.html#needs,light`. Source is `src.html`; `./build.sh` inlines the font. `test.js` is the behaviour test (run it in the page console; prints PASS/FAIL per check).

Nothing in `crates/` has been changed. This is a design deliverable; porting is a separate step.

## State model (what the UI is a function of)
- **engine:** ok · starting · failed · reconnecting (→ `Rail::Starting` / `Rail::Failed` / `engine` banner)
- **selection:** none · hosted room · Desktop mirror · form (new / import)
- **page:** summary · transcript · observer (hosted); transcript only (mirror)
- **room flags:** armed · paused · sends (posting on) · chair known · asks[] · unread · briefing (none / fresh / stale) · askChair (idle / waiting / overdue) · rounds used/cap · trouble (held or not) · stuck[] · stalled (retryable or Desktop-only) · board · cards[] · sent[] · decisions[]

## Visibility rules (element → drawn only when)
Header / rail
- `+ New room` — engine ok and not already on the new-room form
- Room list — engine ok and ≥1 room
- Tabs — hosted room (mirror: one Transcript tab, no tab bar choice)
- **Arm observer / Arm again** — hosted, engine ok, not armed, and no attention block (asks / hold / held trouble / stuck) on the page
- **Pause observer** — hosted, armed, no attention block
- **Import as hosted room** — Desktop mirror and engine ok
- POSTING OFF tag — hosted and sends off

Summary
- Needs you — asks > 0; option buttons + Reply — sends on and engine ok; Show message / Dismiss always
- Hermes is holding — stalled; Carry on without it — retryable and engine ok; Ask Hermes to retry — also sends on
- Members having trouble — trouble; Resume rounds — held only
- Stuck work — stuck > 0 (Carry on ↔ Wait again)
- Where things stand — hosted; "may be out of date" chip — stale only; rule-based fallback list — no Chair summary yet
- Ask the Chair — hosted, sends on, engine ok, Chair known, not held, no request in flight; otherwise the waiting/overdue line, or nothing
- Latest verdict cell — a verdict exists; Rounds cell — armed; **Allow +N** — armed, sends on, cap reached
- New since you looked + Mark all read — unread > 0
- What the app sent — ≥1 sent; Chair's decisions — ≥2

Transcript
- Filters — hosted and ≥1 message (not on a mirror: no reading aids)
- New-since marker — unread > 0

Observer (hosted only)
- Chair + board picker + Arm — in the Arm sheet, only while not armed
- Pause / Check now — armed (Pause not repeated when the header already has it)
- Stop discussion — sends on and armed
- Link line — armed and a board attached; Adopt a card — armed; Linked cards — ≥1
- Remove this room — hosted and engine ok (typed-name confirm; confirm button drawn only on exact match)

Composer — hosted, sends on, engine ok, Summary or Transcript page. Send button — text present.

Forms
- Create room — all required fields valid, otherwise the first problem is shown in its place
- Board name field — "own Kanban board" ticked; member Remove — >1 member

## Mapping to the Dioxus code (for the port)
- `View` in `ui.rs` becomes three route-like panes (Summary / Transcript / Observer) plus form; today's single scrolling pane with `if` blocks is the source of the "everything on screen" feeling.
- The registry maps to existing predicates: `can_arm`, `can_pause`, `sends_on`, `limit_hit`, `read.asks`, `stalled`, `observer.member_trouble/trouble_held`, `observer.stuck_work`, `ask_state()`, `read.unread_messages`, `read.sent_total`, `read.verdicts.len()`, `is_mirror`.
- `Pane::Failed` / `Rail::Failed` / `engine` banner → the three connection states.
- Tokens: replace the CSS variables in `crates/pp-app/assets/app.css` with the table in `DESIGN.md`; embed Courier Prime 400/700 (OFL) as the app already ships offline.
- Existing ids (`#arm`, `#pause`, `#send`, `#compose`, `#retry`, …) should be kept so `scripts-ui-selftest.sh` keeps working; hidden elements simply must not exist in the DOM in those states.

## Verification done (self-check, not independent review)
- JS syntax check passes (`node --check` on the extracted script).
- `test.js`: 45 PASS / 0 FAIL, including a registry-vs-DOM comparison over all 27 states and a no-console-errors check.
- Rendered and inspected in a browser at 1560×900, dark and light; states viewed: working, needs-you, trouble, holding, stuck, rounds-used-up, observer, observer-off, mirror, transcript, new-room form, import form, arm sheet, remove sheet, reconnecting.
- Not done: native Dioxus rendering, keyboard-focus audit beyond visible focus rings, narrow-width (<1100 px) layout.
