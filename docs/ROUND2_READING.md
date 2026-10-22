# Reading aids — follow a busy council and know when it needs you

Why: in a real 6-member room (the duplicated "Absolute Development" group) the council wrote 55 messages (median 1,539 chars, ~93,000 in
total) in about a day; 14 more (~4,300 words) arrived between two of the owner's messages. The question that needed the owner
was in the Chair's messages ("@user, yes or no: …", seq 32 and again 56), while five other `@user` tags were just the router logging
"still unanswered". Nothing was wrong with the app's continuation — it was hard for a person to see what mattered.

All of this is **read-only, deterministic (no model calls)**, and only decides what to *highlight*; the full message is always one click away.

## 1. "Needs you" inbox
- An **ask** is: the Chair (the one bound at arming, otherwise guessed as the member who opens most messages with GREEN/BLOCK) tags
  `@user`/`@owner` *and* asks (a `?`, "yes or no", authorize/approve/confirm) — or ANY member writes an explicit
  `Ask-Owner: <question> | <option A> / <option B>` line (see step 4).
- Other members tagging you while a question is open are **reminders** (a counter on that question, "reminded 2×"), not new questions.
  Tags with no open question are a quiet "also tagged you N×" line.
- A new question from the same asker replaces their older one (repeat). **A message from you closes every older question**
  (automatic app rounds do not). A Chair verdict does *not* close a question — it often is not an answer. You can **Dismiss** any question.
- Each question card: who asked, how long it has waited, the question (extracted, markup stripped, escaped), option buttons
  (explicit asks), **Reply** (drafts into "Send as you" — only offered when sending is allowed for the room), **Show message**
  (scrolls to it) and **Dismiss** (never needs send permission; remembered in `ui-state.json`).
- Everywhere else: a red **badge** with the count on the room in the left list (computed by a background reader of every hosted
  room, every 10 s), a red status dot on the **tray** icon ("N rooms waiting for your answer") and ONE macOS notification per new
  question ("<room>: needs your input"). Questions already waiting when the app starts show as badges but do not notify.
- Side fix found on the way: an idle council (`no_change_wait`/`waiting_native`/`catching_up` holds) no longer turns the tray orange.

## 2. Status strip (top of each room)
One sentence answering "do I need to do anything?": *Waiting for you — N open questions* / *Paused at the round limit* /
*Nothing needs you — waiting on N running cards* / *the council is active* / *quiet*. Under it: the Chair's latest verdict as a
coloured chip (GREEN/BLOCK/YELLOW/RED) + its headline sentence, who the Chair is (and whether that was guessed), "N new ≈ W words since
you last looked" with **Mark all read**, and a collapsible **Chair's decisions** list (up to 12 verdicts, each with "show").

## 3. Readable transcript
- Messages longer than 600 characters collapse to their **headline** (the bold opening, else the first sentence) + word count;
  **Show full message** / **Collapse**. Automatic app rounds collapse to one line ("App round · t_5ecd3019 completed").
- Chips on messages: verdict, "asks you", "tags you"; open questions and Chair messages get a coloured left edge.
- **New since you last looked** marker (blue) before the first unread council message. "Last looked" advances only while the window
  is visible and shows that room (every 6 s), or when you press Mark all read. Desktop (mirror) groups get no marker (their positions are unstable).
- Filters: **All / Chair / Needs you / Cards** plus a per-member hide toggle. Your own messages always stay so the thread still reads.

## 4. Reply-style convention in the app's rounds (on by default)
Each round now ends its question with: *if a decision needs the human owner, write ONE line exactly like
`Ask-Owner: <question> | <option A> / <option B>` and don't re-ask it later; if you agree with a point already made, say so in one
line instead of restating or re-attesting it.* This makes questions reliable to detect and nudges the council toward fewer
near-duplicate attestations. Switch: `pp-app --ask-convention on|off` (config `ask_convention`). It changes what the council is told, so
it is deliberately a switch. The text contains no `@mention` (that would change Hermes' round routing).

## Checking it against a real room
`pp-app --digest <room_id>` (read-only) prints what the aids make of any hosted room: chair, open questions, the last verdicts, how many
app rounds / long messages would collapse. On the Absolute Development copy: 12 verdicts found, 10 app rounds + 72 long messages collapsed
(23,000 words), and — correctly — no open question while the council was working on its own.

## Files
`pp-core/src/digest.rs` (rules + tests), `pp-daemon/src/uistate.rs` (ui-state.json), `pp-app/src/{readview,digestwatch,uistore}.rs`, panels in `ui.rs`.
