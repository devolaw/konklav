# Round 4 — the summary page (the full chat moves out of the way)

Most of the time the owner does not need the council's chat. The main page of a room is now **Where things stand**; the full chat is one
button away ("Full transcript"), as its own page, with all the earlier aids (collapse, filters, new marker, per-member hide).

## What the main page shows
1. A held room (stalled turn) — unchanged.
2. **Needs you** — open questions with Reply / option buttons — unchanged.
3. **Where things stand** — the Chair's own plain-language summary (below), its age, how many council messages came after it,
   "may be out of date" when a newer decision/question exists, earlier summaries in a collapsed list, and the manual button.
   With no Chair summary yet it shows what the app itself knows (latest decision, open questions, cards, quiet time) and says so.
4. The status strip, the observer panel and the compose box, as before.

## How the Chair writes the summary (app level, not a profile change)
Every continuation round the app sends carries one paragraph (`root::BRIEFING_CONVENTION`, on by default;
`pp-app --briefing-convention on|off`): when something meaningful changed the Chair — and only the Chair — writes one block

    Briefing: <one plain sentence on where things stand>
    - Done: …
    - Now: …
    - Next: …
    - Blocked: …

in everyday words, at most 80 words. The app reads the Chair's blocks from the transcript (`digest::parse_briefing`); a member's, a quoted
`>` line or a mention in prose is ignored, and the text is shown as plain text (never rendered as HTML).
It is display-only: **what needs you is still decided by `Ask-Owner:` / tags / stalled-turn rules, never by the summary.**
It is the Chair's claim and is labelled that way; the app cannot check it.

## Ask the Chair now
Button "Ask the Chair for an update…" → confirm → the app posts one short message (`root::briefing_request_text`) that mentions only the Chair
(Hermes routes a message's first round to the mentioned members, so one turn, not a council round). It repeats the format, and asks for no new work.

Safety and bookkeeping:
- Same gate as every send: the room must be on the allowlist; the button is hidden for read-only Desktop groups, with no known Chair,
  while a request is outstanding, and while Hermes is holding the room.
- The request is the app's own traffic. It is posted as the owner (Hermes' only seam) but is **not human input**: it is recorded as app-issued and
  recognised by its header (`done::is_app_request`), so it never becomes a target, a follow-up or a trigger, and does not answer an open question
  (`digest::is_briefing_request`). It is not a continuation round and is not counted against the round limit.
- The end of the Chair's briefing episode (`room.activity` for the request's event) is **not queued as a council boundary** — otherwise every
  status request would make the app send the council a "settled without decision" round. Proven RED/GREEN in
  `a_briefing_request_is_app_traffic_not_human_input_and_the_chairs_answer_triggers_nothing`.
- Waiting / overdue state comes from the transcript (the last request vs. the last briefing), so it survives a restart.

## Evidence
See the end of this file after the live run (`--m13-live`).

## Board per room
"+ New room" and "Import as hosted room" offer, ticked by default, a new Kanban board named `parliament-<room-name>` (kebab-case, editable). Why: one shared `default`
board mixed unrelated work, so a blocked card could not be tied to a project.
- Created through the dashboard endpoint `POST /api/plugins/kanban/boards` with `switch:false` (the active board of the CLI/Desktop is never changed). Hermes treats
  an existing slug as "return the existing board", so the app first lists ALL boards (archived ones included: an archived board keeps its tombstone and the slug
  stays taken) and refuses a clash, and reads the list back afterwards to confirm the board really exists (`KanbanBoardPort::create_board`).
- The board is created BEFORE the room, so a failure leaves nothing behind. If the room then fails, the board is kept and the retry reuses it.
- The choice is remembered per room (`ui-state.json`, `default_board`) and pre-selected in the Arm picker. Existing rooms and cards are untouched.
- Self-test: creates one real board with a unique slug and archives it afterwards (never deletes).

## "Needs you" from the briefing, and the round count (found on Absolute Development)
The council had finished its piece and was waiting for the owner, but the Chair never wrote an `Ask-Owner:` line, so the status strip said "nothing needs you".
- The briefing format now has an optional `- Needs you: <decision only the owner can give>` line. When the Chair's latest briefing has one, it appears in the
  Needs-you list as a question labelled "from the Chair's summary" (it is the Chair's claim). It is not shown if a real question is already open, if you have
  written in the room since, or if you dismissed it.
- The summary card shows "Follow-up rounds the app may send: N of M used". When the allowance is used up the status line says so (the app will not start new
  rounds) and an "Allow +N more" button appears; pressing it only raises the allowance.

## Members having trouble (found on Absolute Development)
The council's router (McGonagall) ran out of provider credits; every one of her turns failed with HTTP 402, so no card could be routed, yet the app spent three rounds
asking again. Another member (Ginny) was refused by her provider's content filter in 5 of the last 7 discussions, invisibly.
- `pp-core/health.rs` reads `turn.failed` / `turn.settled` from the room log (pure): per member the failed turns in a row, classified from the error text into
  credits/quota, key, content filter, timeout, other. A settled turn clears the member. Persistent causes (credits, key) can hold rounds; intermittent ones never do.
- The summary page lists them ("Members having trouble"), with cause, advice (switch the profile's model in Hermes), the escaped provider text, and since when.
- Build 2: after 2 failed turns in a row of a persistent cause the engine holds the AUTOMATIC rounds (`member_trouble:`), keeps the pending triggers, and the status
  line says why. "Resume rounds" sets a mark in the record (`trouble_ack_seq`): older failures no longer count and a single new failure holds again.
  The log keeps being read while held, so a member that works again clears the hold without a click. Your own messages and the briefing request are never held.
- Content-policy failures are only displayed: the model refuses some inputs intermittently (five failures, two successes in the same period, same kind of root
  message), the text that triggers it cannot be seen from the room log, and the room works without that member.

## Remove this room
Duplicate rooms happen (a form submitted twice, a typo in the name, one created without the send box). Hermes cannot rename a room, only disband it (`groups.disband`:
stops queued and running turns, revokes routes, leaves a tombstone; the id stays taken).
- UI: "Remove this room…" at the bottom of a hosted room's page opens a confirmation with the consequences and a box where the room's name must be typed.
- Order (`backend::remove_room`): stop observing the room (no automatic send can race the disband) → `groups.disband` → read the room list back. If Hermes refuses or
  still lists the room as live, observation is restarted and nothing of the app's own state is touched. Only after the read-back: take the room off the send allowlist,
  forget its saved UI state, and MOVE its state file to `<data dir>/removed/<file>.<time>` (never deleted).
- Never touched: Kanban cards and boards (cards linked to the room just stop waking any room), other rooms, Desktop bot groups.
- Self-test: imports a throwaway room, opens the box, checks wrong name / Cancel / exact name, removes it, checks the list and the notice.
