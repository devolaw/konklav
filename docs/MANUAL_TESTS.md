# Manual test checklist (things automation cannot do)

Send/arm only in **Patch Parliament Throwaway (hosted)**. Check the app/server state any time with:

    "/path/to/Patch Parliament.app/Contents/MacOS/pp-app" --status
    (or from source: ./target/debug/pp-app --status)

It prints whether the app is running and whether the app-owned `hermes serve` is alive (and whether it is the app's child).
Do NOT use `ps ax | grep serve`: the server runs under a Python wrapper whose command line does not say "serve".

## Single instance (enforced)
- S1. With the app running, launch it again (Finder double-click, `open -n`, or the binary). Expected: no second window or
  tray icon; the first window comes to the front (even if it was hidden in the tray); the second launch exits at once.
- S2. `--status` shows exactly one app pid.

## Tray
- T1. Menu-bar icon appears. **Left-click** = show window. **Right-click (or Ctrl-click)** = menu.
- T2. Menu → "Show Patch Parliament" shows/raises the window after you closed it with the red button.
- T3. Menu → "Quit": app exits; `--status` says "NOT running" and "hermes serve (app-owned): none recorded".
  (If the menu items still do nothing, tell me: macOS version + whether the menu appears at all.)

## Card trigger (the old step 15)
1. Select the throwaway room, set **Board = default**, **Arm**.
2. In the observer panel click the **Link line** (it selects itself), press **Cmd+C**.
3. Terminal, in the project folder: `./scripts-test-card.sh create` → prints a card id (e.g. `t_ab12cd34`).
4. Panel shows the card under "Linked cards" only after it has an event; now run `./scripts-test-card.sh done t_ab12cd34`.
5. Expected within ~10 s: the card shows `done`. When the room's current round has ended, ONE new "Patch Parliament
   continuation" message appears that mentions "task t_ab12cd34 completed".
6. Clean up: `./scripts-test-card.sh archive t_ab12cd34`.
7. Negative check: create a normal card by hand (no link line) and complete it — it must never appear in the panel.

## Look and feel
- Window size/layout, scrolling a long room (e.g. "TC Acceptance Throwaway"), markdown rendering, narrow window.
- Hostile text: send `<b>bold?</b> [click](javascript:alert(1)) ![img](https://example.com/x.png)` → literal `<b>`, dead link, no image.
- Desktop groups are read-only: no compose box, "read-only" label.
- Compose/Stop/Arm/Pause/Check-now/board picker/Chair default: covered by `./scripts-ui-selftest.sh`; eyeball them once.

## Real continuation round
- Send a request, Arm (Chair set, no board): members answer, then exactly ONE "Patch Parliament continuation" message.
- Let the Chair declare done → app disarms with a Chair-done message.

## Lifecycle
- Close window (red button): app keeps running (`--status`), a continuation still fires while closed.
- Force-quit (Activity Monitor) while armed → relaunch: `--status` first shows the leftover server (before launch), after launch it is
  gone/replaced, and the room is armed again.
- Sleep the Mac ~1 min while armed, wake: no duplicate roots.

## Packaging
- Quarantined copy: `xattr -w com.apple.quarantine "0081;00000000;Safari;" "copy.app"` → double-click blocked, right-click → Open works.
- Autostart: `pp-app --install-autostart` (from the final location), log out/in → starts hidden, tray icon present, armed room watched.
  Undo with `--remove-autostart`. Log: `~/Library/Application Support/PatchParliament/logs/app.log`.

## Round 1 additions (things automation cannot see)
- N1. `pp-app --notify-test` → a macOS notification "Patch Parliament — test" appears (if not: System Settings → Notifications →
  allow "Script Editor"/osascript; tell me what you see).
- N2. Real notification on events: arm the throwaway room, let the Chair declare done (or set `--round-limit 2` in a throwaway
  `PP_DATA_DIR` and wait) → a notification appears while the window is closed.
- T4. Tray icon: plain when nothing is armed; green dot while a room is armed; orange dot when the round limit holds.
  Hover → tooltip says how many rooms.
- R1. "+ New room": create a 2-member room, tick/untick "Allow this app to post" and confirm the compose box appears only when ticked.
- R2. Open a Desktop group → "Import as hosted room…": names/members prefilled, history note visible; create it; the original
  Desktop group is unchanged.
- R3. Round limit: `pp-app --round-limit 3`, arm a chatty room: after 3 roots the headline says "Paused at the round limit";
  "Continue +10 rounds" resumes.
- A1. Armed room with a board: type a card id in "Adopt a card" → "Now tracking …" and the card appears under Linked cards; a
  finished card's result reaches the council in the next round. The card itself is unchanged (check `hermes kanban show <id>`).
- A2. A card id mentioned by a council member appears under "Named in the room"; Track adopts it and the suggestion disappears.

## Reading aids
- Q1. Open a busy room: the strip under the room name says whether anything needs you; app rounds are one-liners; long messages show a
  headline with "Show full message"; the filter chips (All / Chair / Needs you / Cards) narrow the thread.
- Q2. When a council member asks you something (Chair tagging @user with a question, or an `Ask-Owner:` line): a red "Needs you" card
  appears, the room gets a red badge in the list, the tray dot turns red and one notification appears (also while the window is closed).
  Reply drafts into "Send as you"; answering in the room (or Dismiss) clears it.
- Q3. Close the app window for a while, reopen: a blue "New since you last looked" line marks where the new messages begin.
- Q4. `pp-app --ask-convention off` then restart: rounds no longer contain the "Reply style" paragraph.
- Q5. With the app open, kill the app's own Hermes engine (its pid is in `hermes-serve.pid` in the data dir): a banner appears in the left column, then clears, and one notification says the engine was restarted.
- Q6. Open a room where the app has posted rounds: status strip -> "What the app sent (N rounds)" lists time, why, cards, and how the council answered.
- Q7. On a "Needs you" card with option buttons (an `Ask-Owner: ... | A / B` line): click an option -> the exact text appears with Send / Edit first / Cancel; Cancel sends nothing.

## Summary page (Round 4)
- S1. Open a room: the main page is "Where things stand" plus whatever needs you; there is no chat. The "Full transcript (N messages)" button opens the
  chat as its own page; "← Back to the summary" returns. "show message" on a question or decision jumps into the transcript at that message.
- S2. In a room the Chair has written a `Briefing:` in: the card shows the Chair's sentence and Done / Now / Next / Blocked lines, its age and how many
  council messages came after it, plus "may be out of date" when a newer decision or question exists. Older ones are under "Earlier summaries".
- S3. In a room with no briefing yet: the card says so and lists what the app itself knows (latest decision, open questions, cards, quiet time).
- S4. "Ask the Chair for an update…" → the confirm text appears → "Send the request" posts ONE message in the room that mentions only the Chair.
  Within a minute or two the Chair's summary appears. While waiting the card says "Asked the Chair at …"; after 5 min it says there is no answer yet.
  The button is absent in rooms where sending is off, in read-only Desktop groups, and while Hermes holds the room on a stalled turn.
- S5. The request does not start a council round: the "What the app sent" count does not go up because of it.
- S6. `pp-app --briefing-convention off` + restart: rounds no longer carry the briefing paragraph (the manual button still works).

## Board per room (Round 4b)
- B1. "+ New room": a ticked box "Create a Kanban board for this room" and a board name `parliament-<room-name>` that follows the room name until you edit it.
  Untick it to keep using an existing board (pick it when arming). A name that already exists (archived boards count) is refused before anything is created.
- B2. After Create: the notice says which board was created; the room's Arm picker already has that board selected. `hermes kanban boards list` shows it; the
  active board of your CLI/Desktop is unchanged. Archiving a board leaves its slug permanently taken.
- B3. If creating the room fails after the board was made, the board is kept and the retry reuses it (no clash).

## Members having trouble (Round 4c)
- M1. A hosted room whose member's model has no credits: the summary page shows "Members having trouble" with the member, "out of credits or quota", how many turns failed in a row, since when, and what to do. A content-filter failure is listed too but marked intermittent.
- M2. After two failed turns of a persistent cause the status line reads "The app is not starting new rounds: <member> … cannot run", the card shows "Resume rounds — I have fixed it", and no further automatic round is posted (check the room: no new "App round" lines). Messages you write yourself still go through.
- M3. Fix the member's model in Hermes, press Resume: the next due round goes out. If the member still fails, ONE failure holds the rounds again. If the member speaks (a settled turn), the hold clears by itself.

## Remove this room (Round 4d)
- R1. Select a hosted room: a quiet "Remove this room…" link sits at the bottom of the room page (never for Desktop bot groups).
- R2. Click it: a red box names the room, members, messages and id, lists the consequences (including "currently armed" and running linked cards) and keeps "Remove this room for good" disabled until you type the room's name exactly.
- R3. Confirm: the room leaves the list, the page says "Removed “…”", `hermes` no longer lists it, the room is gone from `pp-app --show-config`'s allowlist and its state file is in `<data dir>/removed/`.
- R4. If Hermes refuses, the box stays open with the reason and the room keeps being observed.

## Stuck work (Round 5)
- S1. A card the room waits on is `ready` with no worker for over an hour (Hermes shows "Ready for Nh with no worker"): the room page shows "Work the room is waiting on is stuck" with the card id, assignee, age and Hermes' sentence. A card that is merely slow (warning level) or `todo` is never listed.
- S2. The council gets ONE round that names the stuck card ("Stuck linked work …", asking the Execution Manager to unblock it). No second round follows for the same card; if it recovers and gets stuck again it is reported again.
- S3. "Carry on without it": the room stops waiting for that card (the next round goes out without the stuck-card notice), the board is untouched, the choice survives an app restart, and "Wait for it again" undoes it. If the card finishes later, its result still reaches the council.
- S4. The Chair writes "@member, do X" and the member answers `(pass)`: the next round names the open request ("Requests still open … Do not pass on it") once. If the member then acts, nothing more is sent; a request the member answered with a message is never reported.
