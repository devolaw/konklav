# Round 1 — making the app usable day to day

## 1. Create a room / import a Desktop group (no more command-line examples)
- **Rail → "+ New room"**: name, members (profile picker from your local Hermes profiles, handle, display name), and an
  explicit **"Allow this app to post in this room"** box (OFF by default; ticking it adds the room to the send allowlist
  immediately — the only place the UI can change the allowlist, and only as part of creating that room).
- **Desktop group → "Import as hosted room…"**: same form, prefilled. Real Desktop members carry no `profile`, so a local
  member's handle/name is matched to a local profile; remote/peer members and unmatched members are flagged and block creation
  until you fix or remove them (nothing is guessed). **History is not copied** and the Desktop group is left untouched (it keeps
  running its own rounds); the form says so.
- Validation mirrors the gateway (identifier shape, unique handles, ≤200-char names, ≥1 member, known profiles) and reports every
  problem at once. Room id = `pp-<name-slug>-<random>`; member id = `m-<handle>`.
- Code: `roomform.rs` (pure, unit-tested), `backend::create_room`, `pp-hermes::groups::{profiles_list, groups_create}`.

## 2. Notifications and tray state
- macOS notifications (via `osascript`, text passed as arguments — hostile room/card text cannot inject script) for: Chair declared
  done, a linked card became done/blocked/review, and new attention rows (holds, errors, round limit, send unknown, …).
  First status of a room is a baseline (nothing fires for pre-existing state); each event once; attention kinds throttled to one
  per 10 min. `pp-app --notify-test` fires one; `pp-app --notifications on|off` toggles.
- Tray icon is generated per state: plain (idle), green dot (watching N rooms), orange dot (needs attention: round limit, repeated
  read failures, unsaved state, error while armed). Tooltip says how many rooms. Refreshes every 2 s.

## 3. Soft round limit (optional, on by default at 20)
- Counts accepted continuation roots per goal. At the limit the next root is **held, nothing dropped**: pending triggers are kept,
  one attention row + notification, headline "Paused at the round limit (N of N rounds used)", and a **Continue +10 rounds**
  button (grants are stored in the record as `rounds_granted`, only present once used). The observation signature includes the
  grant so a held trigger goes out right after Continue.
- `pp-app --round-limit N|off` (config `soft_round_limit`; missing = 20, `null` = unlimited). The panel shows "Rounds: used of cap".
- Your earlier "no cap" decision still works: `--round-limit off`.

## Evidence
See the end of this file (filled in after the live runs).

### Round 1 evidence (2026-10-21, real Hermes, throwaway data dirs, only `pp-throwaway-hosted` allowlisted)
- **Window self-test** (`./scripts-ui-selftest.sh`, real webview clicks/typing): now 40 steps incl. the form — empty-member and
  missing-profile errors, profile→handle autofill, send box unticked by default then ticked, Create lists + selects the new room with
  compose enabled and a surviving "Created…" notice, Chair default = the member labelled chair; Desktop group → Import (history note,
  3 members carried over, creates a hosted room, sending stays OFF), Cancel. PASS 40/40. The test removes only the rooms it created
  (id prefix `pp-ui-selftest-room-auto-removed-`, `groups.disband`, permanent) so runs don't pile rooms up (each leaves a tombstone).
  Real finding on the way: Desktop members have no `profile` field (only handle/name), so the first import version refused every
  member; fixed by matching handle/name to a local profile, tests added.
  Harness lesson: macOS throttles web timers of an occluded window, which stalled the driver for minutes; the self-test now keeps the
  window on top.
- **Round limit, live** (`pp-app --m7-live pp-throwaway-hosted default`, limit 1): root #1 allowed; a card created with the link line
  (taken from root #1) and completed; the app held the card's root — `limit_hit`, 2 pending triggers kept, still 1 root in the room after
  75 s; Continue +1 → exactly one more root, naming the card; card archived. PASS.
  (First attempt used limit 2 and a chatty prompt: the council went idle after 2 roots, so the app correctly waited — the idle
  logic already prevents most runaway loops; the limit is the backstop for councils that keep talking.)
- **Notifications:** pure transition logic unit-tested (chair done, card states, new attention, baseline, hostile text, throttle);
  `osascript` argument construction tested against injection; `pp-app --notify-test` exits 0 (delivery on screen is for you to
  confirm — N1 in MANUAL_TESTS.md).
- **Tray:** icon pixels per state unit-tested; the OS-level result is for you to eyeball (T4).
- Unit/integration: 175+ tests, clippy clean.

## 4. Adopt a card that has no link line
Why: the app only tracks cards whose body carries the goal's link line. Cards made before arming, or by agents that ignored the
instruction in the root, were invisible, so the council waited forever for a result that had already arrived (seen in the
duplicated "Absolute Development" room: a card finished at 23:03, nobody told the council).
- Observer panel, when armed with a board: **Adopt a card** (type an id like `t_5ecd3019`, "Track this card") and a **Named in the
  room** list — card ids found in recent room messages that are not tracked yet, each with a one-click "Track".
- Adopting is **read-only on the board** (`GET /tasks/{id}` only; the card is never edited). Refused with a clear message when not
  armed, no board, wrong board, unknown id (404), unreadable (transport error — never reported as "not found"), or malformed id.
  Idempotent: adopting twice, or a card the council already linked, says "already tracked".
- If the card has already finished (done/blocked/review/… event), that result is delivered to the council in the next root
  (once; later ticks and restarts do not repeat it) and the idle wait is ended. A running card is tracked and delivers when it finishes.
- State: `adopted_task_ids` on the room record (absent from the file until used, so plugin-compatible). Later board events for an
  adopted card pass the same linkage check as link-line cards.
- Code: `Engine::adopt_task`, `Runner::adopt_card` / `mentioned_cards`, `BoardPort::last_wake_event` (card events from the same
  GET), `service::Handle::adopt_card`, panel in `ui.rs`.

## 5. Routing: a continuation round must reach the whole council
Found in the duplicated "Absolute Development" room: after Track, the app's round (seq 105) was accepted, but only McGonagall
took a turn, passed, and the round ended. Cause (verified from the state file and Hermes source, not guessed): Hermes routes the
**first round** of a hosted-room message by the `@handles` in its text — no mention = every member, any member mention = **only
those members** (`resolve_mentions` in `gateway/hosted_room_discussion.py`; later rounds are opt-in by member mentions). All three
roots the app had sent there quote the owner's own words "I authorize @wizengamot-mcgonagall to route…", so each round was
silently addressed to McGonagall alone; the Chair never got a turn. (My earlier explanation — "the Chair is only woken when
addressed" — was incomplete: the quoted mention is what narrowed the round.)
- Fix (`root.rs`): when the root text contains any `@mention`, a final line `Routing: @everyone — …` is appended
  (`@everyone` is Hermes' reserved handle for the whole roster). The quotes stay verbatim; a mention-free root is unchanged.
  Same rule covers mentions in card titles. Unit-tested.
- Live (`pp-app --m9-live pp-throwaway-hosted`, throwaway room, 3 members): a control message that mentions only `@chair`
  woke only `m-chair`; the continuation roots that quote that very mention (with the routing line) woke all three members.
  Raw log from the first run: seq 377 control → only m-chair; seq 381 and 387 roots → m-chair, m-scout, m-scribe.
