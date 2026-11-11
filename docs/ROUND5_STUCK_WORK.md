# Round 5 — stuck work (found on Absolute Development, 2026-10-24/25)

## What happened
The room went quiet for 19 hours. Its last round ended at the message cap and the app was armed and running, but it never sent the next round. Cause: the engine
holds a round while linked work is "in flight" (any card not done / blocked / archived), expecting the card to finish or block. Card `t_10824a04` (Atelier) was
`ready` and nobody could start it: the dispatcher kept skipping it (a stale "quota wall" error text on the card), and Atelier itself had asked, 12 times, for a
transport step only McGonagall could do — who only runs when the room wakes her. Room waits for card, card waits for McGonagall, McGonagall waits for the room.

## What the app does now
1. **Detect** (`pp_core::stuck`): a linked card is *stuck* when Hermes' own diagnostics (`task.diagnostics` from the kanban dashboard API) carry an `error`/`critical`
   entry of kind stranded_in_ready, stale_running, repeated_crashes, repeated_failures, review_dependency_deadlock or block_unblock_cycling; or, with no diagnostic,
   when a `ready`/`running` card has had no board event for 3 hours. `todo`, `done`, `blocked`, `archived` and warning-level diagnostics are never stuck.
2. **Stop waiting forever**: a stuck card no longer counts as "work in flight", so the held round goes out. The root text gains a "Stuck linked work" section
   (card id, assignee, status, age, Hermes' words) asking the Execution Manager to find out why and fix it, or report that it cannot be fixed. A stuck card that appears
   while the room is idle gets its own round (`RootReason::StuckWork`). Each stuck card is told once (`stuck_notified`; forgotten when the card recovers). It goes through the same
   round limit and member-trouble gates as every other round, and an unanswered notice never repeats (no-change wait still applies).
3. **Owner control**: the room page lists stuck cards with "Carry on without it" / "Wait for it again". Releasing writes only app state (`released_cards`); the card is never
   touched and a later result from it still wakes the room. Survives restart.

## What it deliberately does not do
It never writes to the board (no re-queue, reassign, reclaim, comment). Fixing a stuck card is the council's job (McGonagall owns the board) or the owner's in Hermes;
the app only makes sure the council is told and the room is not frozen. Auto-repair of the board would be a separate, opt-in decision.

## Not fixed here (Hermes itself)
The dispatcher's respawn guard parks a card forever when a *stale* quota/auth sentence sits in `last_failure_error` while the latest run's outcome is no longer
`rate_limited` (log: "kanban dispatcher stuck … blocker_auth", thousands of ticks). That is Hermes core; not changed.

## Evidence
`cargo test --workspace`: all green (baseline 293 → 307). New: stuck.rs unit tests (5), scenario tests (a stranded card releases the held round and is told once; idle room woken once and told
again only after recovery; held settled round goes out with the notice; warning is not stuck; carry-on without it survives reload and is undoable; a released card that finishes still wakes
the room; stuck_view), `read_task` parses diagnostics/activity, UI render test. Not exercised against the live room (the running bundle is not rebuilt).

## Follow-up found on first live run (same day)
The first build never acted on the live room: the observer re-decides only when its *signature* of the facts changes, and the signature did not include card
health or the owner's release choice. The old app run had already recorded the same signature, so every poll said "unchanged" and the held round stayed held;
an idle room with a newly stuck card (no pending trigger) was filtered out as "nothing pending" before the engine ever ran. The scenario tests called `tick()` directly
and missed it. Fix: `observe` reads the waited-for cards, treats an unreported stuck card as pending, and the signature now carries the stuck ids, released cards and
reported cards. Three observer-level tests reproduce it (RED on the first build, GREEN now).

## Second quiet period (2026-10-26): a request the member passed on
With the fix above the room ran 35 rounds overnight, then went idle for 10 hours. At 00:00 the Chair wrote "@wizengamot-mcgonagall, release `t_1cbf42f9` now …" a moment
before the round hit its message cap. The next continuation reached McGonagall, whose model answered `(pass)` (nothing *new* to say), so the cards stayed blocked, every
member passed, and the app waited (no-change wait) for a result that could not come.
- `pp_core::directive::open_requests`: a Chair message that *addresses* a member (`@handle,` / `@handle —` / a mention starting a line) among the newest 40 events, where that member
  has sent no message since (a pass is not an answer). Newest request per member, at most 3 per round, never a peer's mention, an unknown handle, a self-mention or a mere reference.
- At a round boundary the engine puts the open requests into the continuation root ("Requests still open … carry it out now, or say specifically why you cannot. Do not pass on it.")
  and an open request bypasses the no-change wait and the work-in-flight hold. Told once per request (`requests_told`). The observer signature carries the open requests, so an
  otherwise unchanged room is looked at again.
- Checked against the real room log (713 events): finds exactly seq 701 → wizengamot-mcgonagall and nothing else.

## Third quiet period (2026-10-28 15:12 → 2026-10-29): the host was swapping
Room events stopped at seq 1636 (round hit its message cap; Chair had ordered McGonagall to route Forge). The app was running, the driver lease was healthy and the open
request (seq 1632) was detected, yet nothing was sent. Cause: the Mac was out of memory (swap 43 GB of 44 GB, load average ~300), and a healthy `hermes serve` needed
**15-21 s** per `groups.state` (measured) while the app's read deadline was **10 s**.
- Bug 1 (app): when the room read timed out *inside the decision*, the observer stored the failed attempt as "attempted signature"; every later poll then answered "unchanged"
  and nothing was retried until some other fact moved. Fix: a decision that held for a read failure (CatchingUp / BoardGap / TickAborted) and sent nothing is not remembered;
  the pass is `Incomplete`, so the normal back-off retries it. RED test: `a_decision_that_could_not_read_the_room_is_retried_not_remembered_as_attempted`.
- Bug 2 (app): read deadline 10 s → 60 s (`READ_DEADLINE_MS`), Kanban HTTP 10 s → 45 s.
- Not an app bug: the host itself. Free memory (VideoProc ffmpeg, the iOS Simulator runtimes, ~60 browser helpers) or the whole council slows down.

## Fourth quiet period (2026-11-02): the room's authority moved
Hermes restarted (18:41) and the room's authority went epoch 1 (`install:...`) -> 2 (`...:gateway-store`, `authority.lost`) -> 3 (back to `install:...`, `authority.claimed`).
The app refuses any authority change ("recovery needed, no cursor reset"), so it sat in a permanent hold. The log itself proves the hand-off, so catch-up now follows an
authority change **only** when the page carries an unbroken chain of `authority.lost` / `authority.claimed` records, each naming the owner we know as `previous_gateway_id`
with epoch + 1, ending at the page's authority. Another lineage, a skipped epoch, a broken link or no record still means "recovery needed".
Tested in `catchup::tests` (1-step, 2-step, 5 refusals) and live read-only against the real room (authority epoch 3, cursor 1638, decision reached).

## Fifth quiet period (2026-11-02 23:22 -> 11-03): Hermes failed every turn with `runtime_draining`
The authority fix worked (the app sent its round, seq 1639), but all six members' turns failed with `runtime_draining` (Hermes was restarting / the Mac was swapping:
56 of 57 GB swap, load ~200, `control_timeout` "gateway is not ready yet"). The round then settled with no message, and the engine read that as a *silent council*
and parked it in the no-change wait for good.
- `health::ErrorClass::Transient` (`runtime_draining`, `control_timeout`, "not ready yet", `storage_unavailable`): a failure where the turn never ran.
- `health::transient_failed_round`: a round with transient failures and no member message / settled turn.
- Engine: such a round is never parked in the no-change wait; it is asked again after `TRANSIENT_RETRY_SECS` (5 min), at most `TRANSIENT_MAX_ROUNDS` (4) rounds in a row, then it holds for the owner.
- Observer: the signature carries a 5-minute clock bucket while such a round is pending, so the idle room is looked at again.
- Tests: health unit test + 2 scenarios (RED on the old behaviour). A genuinely silent round still waits.
Not an app bug: the host. VideoProc ffmpeg and a VM were running again while swap was full.

## Sixth: "Hermes is waiting for an OK" made into a plain choice (2026-11-11)
Hermes lists a member turn it set aside (`turn.deferred`, reason `member_unavailable`) as a `retry` action. The old screen showed one card per turn ("set aside ... The council waits.",
"Skip it", "Try again", "Only Hermes Desktop can say OK") and nobody could tell what to do. Now:
- One card, "Your call": "N turns did not run", one plain line per turn, then two buttons: **Carry on** (the council goes on without them) and **Run again** (Hermes tries once more; only when writing is on).
- An approval only Hermes can give gets numbered steps: open Hermes Desktop, open this room, tap OK; the council continues by itself.
- The app skips by itself a set-aside turn whose member has spoken or settled a later turn (`Engine::skip_superseded_native`): the council already went on without it, so it never needs asking.
- Room list word `Waiting` -> `Your call`; the summary sentence says "N turns did not run. Choose how to go on."
