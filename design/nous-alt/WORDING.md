# Patch Parliament — plain-words plan (v8 proposal)

Goal: every word on screen is understandable by a 9-year-old. Nothing here changes behaviour, ids or layout; it changes words, and removes explanation text that only exists because the old words were unclear.

Baseline measured on v7 (every state × every screen, fixture text excluded): **239 strings, 89 (37%) contain app jargon, 31 sentences are longer than 14 words.** Reading-level scores are not the problem (grade 4.3); the problem is internal words: arm, observer, native, continuation, allowlist, hosted, mirror, kanban, ownership, root, reconcile…

## 1. Rules (each one is checkable)
1. **One word per idea, everywhere.** A state has one name; the room list, header, big word and sentence all use it.
2. **Everyday words only.** A banned-word list (below) must not appear in any visible string.
3. **Buttons are 1–2 plain verbs** that say what happens: Start, Pause, Stop, Skip, Try again, Send, Delete. No “…”, no (brackets), no “— explanation”.
4. **If the word is clear, there is no sentence under it.** A sentence appears only when it tells the user what is wrong or what to do. Max 10 words, one idea.
5. **Never explain how the app works.** (“the app only reads…”, “owner-allowlisted”, “binds the latest request”.) Say what the user can do now.
6. **Numbers beat words**: “7 of 20”, “12 min ago”.
7. **Errors say what happened and what happens next** in ≤ 2 short sentences. The raw system text goes in one small grey “Technical” line.
8. **Developer facts live at the bottom of Autopilot under “Technical”**, still in plain words, and are only shown when they matter.

## 2. The core words (concept → old → new)
- Observer (the thing that keeps the council going) → **Autopilot**. It does exactly this: it sends the next round by itself.
- Armed / Not armed / Observer off → **On / Off**
- Arm, Arm again → **Start**, **Start again**; after a Pause → **Continue**
- Pause observer → **Pause**
- Stop discussion (native) → **Stop the council** (red). Pause = autopilot waits; Stop = the council stops now.
- Fulfilled → **Done** · Stopped stays **Stopped** · Paused stays **Paused**
- Follow-up round / continuation round → **Round**
- Card(s) → **Task(s)**; Kanban board / Board → **Task board**; Linked cards → **Tasks**; Adopt a card → **Add a task**
- Posting on/off, sends allowed → **Can write / Can’t write**
- Hosted room → **room**; Mirror / Read-only copy → **View only** (a copy of a Desktop group)
- Hold / On hold (Hermes waiting on a turn) → **Waiting** (for an OK)
- Members having trouble / On hold (a member can’t run) → **Problem**
- Ownership unverified / Decisions are held → **Another copy of this app may be in charge**
- Dismiss → **Ignore** · Show message → **See message**
- Remove room / Disband → **Delete room**
- Where things stand → **Summary**
- Profile, Chair, Council, Room, Member: kept — they are the product’s own names. *Chair* is also the member’s real name in the chat, so renaming it would make the chat disagree with the UI; it gets a crown icon so it explains itself.

## 3. State words — one vocabulary for the list, header, big word
- Needs you · Working · Quiet · Paused · Off · Done · Stopped
- Waiting (was Holding) · Problem (was On hold) · Stuck · Limit reached (was Needs more rounds / Rounds used up)
- View only (was Read-only copy) · Offline · Loading · Can’t open (was Could not open / Failed)

State sentences (only where they help):
- Needs you → none on the question screen; Summary: “2 questions for you.”
- Working → none (the task tiles show it: “1 of 3 tasks”)
- Quiet → “Nothing for you to do.” / when busy: “The council is talking.”
- Paused, Off → none; the button (Continue / Start) says it
- Stopped → “You stopped the council.”
- Done → “The Chair says the job is done.”
- Stuck → “1 task is stuck.”
- Limit reached → “20 of 20 rounds used. Add more to keep going.”
- Problem → “Forge can’t work: out of credits. Fix it, then continue.”
- Waiting → “Scout is waiting for an OK in Hermes.” (only Desktop can OK: “Only Hermes Desktop can say OK. We will wait.”)
- View only → “A copy of a Desktop group. You can look, not write.”
- Offline → “Hermes is off. You can read, not send.”
- Can’t open → “Tap the room to try again.”
- Other copy in charge → “Another copy of this app may be in charge. Nothing is sent from here.”

## 4. Buttons and icon labels
- Arm observer / Arm on latest request → **Start** · Pause observer → **Pause** · Stop discussion (native) → **Stop the council** · Check now → **Check now**
- Observer (icon) → **Autopilot** · Conversation (icon) → **Chat**
- Resume rounds — I have fixed it → **Fixed — continue**
- Allow +10 more → **Add 10 rounds**
- Carry on without it → **Skip it** · Wait for it again / Hold for it again → **Wait again**
- Ask Hermes to retry / Or ask Hermes to retry it… → **Try again**
- Reply · Dismiss · Show message / Show → **Reply · Ignore · See message / See**
- Ask the Chair for an update… → **Ask for an update**; Send the request → **Send**; Edit first → **Edit**
- Mark read → **Mark as read** · Track / Track this card → **Add task**
- Import / Import as hosted room → **Make a copy**
- Create room → **Create** · Remove this room… → **Delete room…** · Remove this room for good → **Delete for good** · Removing… → **Deleting…**

## 5. Autopilot page — before → after
Before: cap “Observer”, big “Armed”, block “Armed — watching for the next settled discussion”, block “Posting is on for this room (owner-allowlisted): your messages and automatic continuation rounds are posted here.”, three buttons, then 6–9 detail blocks.
After: cap **Autopilot**, big **On**, [Pause] [Check now] [Stop the council]. The “Can’t write” block appears only when writing is off: “Writing is off for this room.” + the one command to turn it on in a small code line. Problems (member can’t run, round limit, other copy in charge) appear as one red block each.
Details, renamed:
- Activity → **Last check** (“Nothing new.” / “Could not read the room. Trying again.”)
- Bound request → **Working on**
- Hold → **Problem** · State file → **Saving problem** (only when failing) · Read failures → **Could not read room** (only when > 0)
- Ownership → shown only when another copy may be in charge (see above)
- Room position, Pending triggers, Root (continuation root), cursor numbers → moved to the bottom under **Technical**, small; no toggle.
- Rounds: “7 of 20” tile only; the three sentence variants are removed. Unlimited: “7 ∞”.

## 6. Summary, chat and rooms
- “Where things stand” → **Summary**. Chair meta: “Chair · 12 min ago (03-11-2026 18:58) · 2 council messages since” → **“12 min ago · 2 new messages”** (exact time in the tooltip only).
- “may be out of date” → **maybe old** · “Earlier summaries” → **Older summaries**
- No summary: “The Chair has not written a summary yet. What the app can tell you from what it sees:” → **“No summary yet. Here is what we see:”** with lines like “Chair said GREEN 12 min ago”, “3 of 3 tasks running”, “5 rounds sent”, “Quiet for 2 h”.
- “Chair’s latest verdict” → **Chair says** · Chair line “(guessed from who issues GREEN/BLOCK verdicts)” → **“(our guess)”**
- Chips: “reminded 1×” → **asked again 1×** · “from the Chair’s summary” → **from the Chair** · “marked as a question” → **marked question** · “Also tagged you 2× without a question.” → **Mentioned you 2 times.**
- “New since you last looked · 3 messages” → **3 new messages**; “≈180 words from the council since you last looked” → removed (noise).
- Ask the Chair confirm: “This posts one short message in the room, addressed to the Chair only. It does not count as a round and does not restart the council.” → **“Sends the Chair one short message.”** Waiting: **“Asked the Chair 4 min ago. Waiting…”** / overdue **“Asked 18 min ago. No answer yet.”**
- Answer confirm: “This will be posted to the room as you:” → **“Send this as you:”**
- Room-list rows: the state word from §3 (same word as the big word). Hot rooms keep the big number.
- Empty states: “A room is a group of Hermes profiles that talk to each other. You read the summary; they do the arguing.” → **“A few AI helpers talk it over. You read the summary.”** · “Starting Hermes… Rooms appear as soon as it answers.” → **“Starting Hermes… Your rooms will show up soon.”** · “Cannot reach Hermes. Nothing can be read or sent. The app keeps trying on its own.” → **“Can’t reach Hermes. We keep trying.”**
- Time: relative (“12 min ago”) everywhere except chat message stamps. **Decision needed:** chat stamps are `dd-mm-yyyy hh:mm` today because the app shows them that way; proposed “15:22” for today and “3 Nov 15:22” otherwise.

## 7. Field screens (waiting / problem / stuck / limit)
- Hermes is holding this room → **Waiting**; text “Scout’s turn is held: Hermes is waiting for an approval nobody answered.” → **“Scout is waiting for an OK in Hermes. Nobody has answered.”**; “The app can stop waiting for this turn and carry on with the council. Nothing is changed in Hermes…” → **“You can skip it. Nothing changes in Hermes.”** Retry confirm (60 words) → **“Hermes will run that turn again. It may say no.”** [Try again] [Cancel]
- Members having trouble → **Problem**; “The app has stopped starting new rounds, because another round would only fail again for the same reason. Discussion in the room is not affected.” → **“No new rounds until this is fixed. Chat still works.”** Advice lines from the app (“Top up the provider key, then resume rounds.”) → **“Add credit, then continue.”** (the app’s own advice strings are rewritten the same way).
- Stuck: “Work the room is waiting on is stuck / Nobody is making these cards progress, so waiting for them would hold the room indefinitely. The app has told the council once…” → **“Some tasks are stuck. The council was told once. You can skip a task; the board is not changed.”**
- Limit reached: “20 of 20 follow-up rounds used. The app won’t send more rounds on its own.” → **“20 of 20 rounds used.”** + [Add 10 rounds]
- Ignored turns: “Carrying on without 1 stalled turn that Hermes still lists.” → **“Skipping 1 turn.”** [Wait again]

## 8. Sheets, forms, notices, errors
- Arm sheet: “Arm observer / Watch the latest request. / Read-only: arming reads the room log and binds the latest human request. It posts nothing.” → **“Start autopilot”** / **“It keeps the council going until the job is done.”** Fields: Chair → **“Who says it’s done?”**; Board → **Task board** (“(none)” + hint “Without one, tasks are not tracked.”); button **Start**.
- Delete sheet: title **Delete “X”?** Consequences: **“The room closes for good. This can’t be undone.”** · **“Messages stay in Hermes but leave your lists.”** · **“Tasks stay, but stop talking to this room.”** · if on: **“Autopilot is on and will stop.”** · if tasks run: **“2 tasks are still running and will finish with nobody to tell.”** Removed as pure internals: “removes it from the send allowlist, moves its state file to the ‘removed’ folder…”. Confirm field: **“Type the name to confirm”**.
- Form: “Own Kanban board — Keeps its cards apart from your other work. Ticked by default; untick to use an existing board (choose it when arming).” → **“Own task board — keeps its tasks apart.”** · “Let this app post here — Your messages and automatic continuation rounds. Off by default; you can also allow it later with pp-app --allow-sends.” → **“Let the app write here — needed to answer and send.”** · “@handle / Display name” → **“@name / Name”** · “Choose a profile” → **“Pick a profile”** · Import note “Chat history is not copied: the new room starts empty. The Desktop group is left unchanged.” → **“The new room starts empty. The Desktop group stays as it is.”**
- Form problems: “Member 1: the handle must start with a letter or digit and use only letters, digits, . _ : -” → **“Member 1: use letters and numbers only.”** · “…the handle “x” is already used by another member.” → **“Member 2: “x” is taken.”** · “A board named “default” already exists (it may be archived). Pick another name, or untick this box…” → **“A board called “default” already exists. Pick another name.”**
- Notices: “Not sent: the room is busy with another turn.” → **“Not sent. The room is busy. Try again.”** · “Not confirmed (Hermes did not answer in time). Sending the same text again will not duplicate it.” → **“Hermes did not answer. Send again — it will not be sent twice.”** · “Reply drafted in the box below — edit it and press Send.” → **“Reply started below. Edit it, then Send.”** · “Retry requested — Hermes is running that turn again. The council carries on once it settles.” → **“Trying again. The council goes on when it is done.”** · “Created “X”” → **“Room “X” created.”** · “Removed “X”” → **“Deleted “X”.”** · “Could not arm: <reason>. Nothing was sent.” → **“Could not start. Nothing was sent.”**
- Stop results (from `main.rs`, not drawn in the prototype yet): “Native Stop requested; the driver reads back idle.” → **“Stopped. The council is quiet.”** · “Native Stop requested; cessation NOT confirmed — continuation stays held.” → **“Stop sent, but Hermes has not confirmed it. Nothing more is sent for now.”** · Autopilot headline “Stopped — native Stop disarmed continuation” → **“Stopped”** (big word only).
- Global banners: “The Hermes engine stopped and is restarting. Rooms carry on; nothing is lost.” → **“Hermes is restarting. Nothing is lost.”** · “Hermes is slow; the app will retry.” → **“Hermes is slow. We will try again.”**
- Raw system text (“connection refused (127.0.0.1:9119)”, “groups.state timed out after 60 s”, “402 insufficient_quota”) stays, but only as one small grey line labelled **Technical** under a plain sentence (“Hermes did not answer in time.”).
- Tooltips: “The Chair’s summary says only you can decide this. It is the Chair’s claim; answering in the room or Dismiss clears it.” → **“The Chair thinks only you can decide this.”**

## 9. How I will check it (before anything is called done)
1. **Banned-word lint in the test suite**: all visible text, aria-labels, titles and placeholders, every state × every screen × 3 widths. Fixture content (council messages, names, task titles, raw system text) is marked `data-fixture` and exempt. Banned: arm/armed/arming, observer, native, continuation, allowlist, hosted, mirror, kanban, card(s), token, ownership/owner, root, seq, trigger, reconcile, backoff, disband, handle, engine, gateway, process, tagged, posting, “sends”, stalled, dismiss, adopt, bound, unverified, queued, delivered, pending, fulfil*, settled, boundary.
2. **Length lint**: sentences ≤ 12 words; button and icon labels ≤ 3 words; no label contains “…”, “(”, “—”.
3. **One-word consistency test**: for every state the list row, header and big word use the same word.
4. **Mutation checks**: put “Armed” back, put a 20-word sentence back, rename one list label — each must turn the suite red.
5. Update the ~45 existing assertions that look for old words; id coverage must stay 121 + 4 of 125.
6. Report the same metrics again: jargon strings (89 → 0 target), strings over 14 words (31 → 0), total words on Autopilot and Summary.
Not verifiable by me: whether real children or non-technical adults understand it. Suggest 3 quick tests with non-technical people before the Dioxus port.

## 10. Known gap in this inventory
The 365 strings were collected from the prototype’s DOM. The Dioxus app also has strings the prototype never draws (e.g. the Stop results above, engine/transport error texts, advice lines from `observer_view.rs`). Before the port, run one more pass over the Rust string literals and add them to this list; I have not done that pass yet.

## 11. Port impact (if approved later)
Strings live in `ui.rs`, `phase.rs` (`blurb`, sentences), `readview.rs`, `observer_view.rs` (advice, attention lines), `roomform.rs` (problems), `roomremove.rs` (consequences), `main.rs` (notices, selftest labels). This file doubles as the checklist; the selftest’s label lookups must be updated with it.
