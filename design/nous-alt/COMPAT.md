# Compatibility audit — Nous Alt v2 vs the current Patch Parliament app

Audited against `main` @ `fb788ef` (read-only; nothing under `crates/` touched, the running app untouched).

## Verdict
**Not 100 % compatible yet.** The visual system, layout technique and data needs fit the app. But the v2 *spec* gets 9 behaviours wrong or missing (section B) and removes 8 groups of information (section C). None needs new backend data; all are fixable in the design. Items marked **DECIDE** need your call because I removed them on purpose.

## How it was checked
1. Read the code that produces every screen: `ui.rs`, `main.rs` (App + `selftest_js`), `observer_view.rs`, `readview.rs`, `roomform.rs`, `roomremove.rs`, `markdown.rs`, `uistore.rs`, tray/digest/notifier wiring.
2. Extracted every element id: **87** in production `rsx!`, **44** used by `scripts-ui-selftest.sh`, **61** asserted by `ui.rs` unit tests (38 tests, 126 asserts).
3. Ran the prototype's test in **WKWebView — the engine the app really uses** (small Swift runner, `tools/wkwebview-runner.swift`), at 1440×900 and 390×844.
4. Probed the prototype with the app's own rules (live, in a browser) to see where behaviour differs.

## A. Confirmed compatible
- **Engine support (WKWebView, macOS 26.6):** `container-type`, `@container`, `cqw`, `:has()` all supported. The container-query layout works in the app's own engine.
- **Test result in WKWebView:** 46 of 47 checks pass at both widths; the one failure is B9 below (a real bug that Chrome hid).
- **No new data needed.** Every value the prototype shows exists in `ObserverView`, `ReadView`, `StalledView`, `RoomForm`, `RemoveForm`, `GroupSummary`.
- **Outside the window, unaffected:** tray icon/tooltip, notifications, autostart, single-instance, `digestwatch` badges (drive the filled room row), `uistore` (dismissals, last-seen, default board), engine-restart notification.
- **CSS delivery:** `include_str!` of one stylesheet; Courier Prime as base64 adds ~30 KB. No network, no JS framework.
- **Existing ids can be kept** in a port (see D); hidden elements simply don't exist in the DOM, which is what the current tests assume for `#arm`/`#pause`.

## B. Behaviours the v2 spec gets wrong or lacks (must fix)
1. **Arm unreachable while a question is open.** App: `can_arm = !armed`, always. v2: Arm is hidden whenever a Needs-you/hold/trouble/stuck block exists, *including on the Observer page* → an unarmed room with an open question cannot be armed. *(Proven live: Arm absent on both pages.)* Same family: **Check now** (app: always shown on the observer panel) and **Stop discussion** (app: whenever sends are on) are hidden in v2 when the room is unarmed.
2. **Allow +N hidden by priority.** App shows it whenever the cap is reached and sends are on (`limit_hit` / `rounds_cap`). v2 draws it only in the `roundsfull` phase, so any higher-priority state hides it. *(Proven live.)* Also v2 assumes a numeric cap; the app has "no limit" (`rounds_cap = None`).
3. **Feedback is a 2-second toast; the app uses a persistent notice** (`#notice`) with long, meaningful text: "Not confirmed … sending the same text again will not duplicate it", "Hermes refused: another process runs this room's turns", "Created … sending is OFF", "Removed … (but: …)", adopt results, native-Stop result, stalled/release/briefing messages. Send outcomes (Sent / Uncertain / Disabled / Rejected) keep the draft on failure; v2 always clears it. The Idle pane also shows the notice after Remove; v2's "Pick a room." has no slot.
4. **States the app has that v2 doesn't draw:** Fulfilled (`DisarmReason::ChairDone`) and Stopped (`UserStop`) as distinct from Paused; ownership *Unverified* ("this app only reads"); `save_uncertain`; repeated read failures with next-try; `held_board` / `held_ownership` / `incomplete` outcomes; an outstanding root "prepared but NOT sent" / "send unconfirmed — appends are held"; room-level **Loading…** and **Failed(error)** panes; **ignored stalled turns → "Hold for it again"** (the app keeps listing them after Carry on; v2 deletes them).
5. **Remove-room copy is wrong in v2.** The app lists consequences from `RemoveForm::consequences()`: room id stays taken forever; messages stay in Hermes' DB; allowlist entry removed and state file moved to `removed/`; **linked cards will no longer wake any room**; plus "currently armed" and "N cards still running" warnings, the members/messages/room-id line, "Removing…" busy state and an inline error. v2 shows one generic sentence and says cards "stay as they are".
6. **New-room form rules.** App starts with **zero** members and rejects "at least one member"; refuses a board slug that **clashes with an existing (even archived) board** and reuses a board it created if the room step failed; shows "Creating…" and a server error next to Create; display name is a first-class field. v2 starts with two blank members, validates slugs by regex only, replaces the Create button with a hint (no place for a server error), hides display name.
7. **Status priority differs.** App's one-sentence order: Hermes holding → members failing (only when *armed*) → open questions → round limit → cards running → activity. v2 puts questions first and ignores "armed" for trouble. The page still shows every block, but the sentence, row label and the "who owns the action" rule would disagree with the app's own `status_line`.
8. **Engine banner.** App shows backend text (`engine_banner()`: down / reconnecting / restarting). v2 hard-codes "Reconnecting…" and only draws it in the room list, so on a phone (list hidden while in a room) it is invisible.
9. **WKWebView renders `<select>` at 25 px** (native appearance ignores `min-height`) → profile, chair and board pickers miss the 44 px tap target on the real engine. Fix: `appearance:none` + drawn arrow.

## C. Information v2 removed — **DECIDE** which to restore
| Removed | In the app today | Cost of keeping |
|---|---|---|
| Transcript filters (All / Chair / Needs you / Cards, hide speaker) | `#filters`, asserted by the self-test | A single "Only questions & Chair" toggle would keep the useful 80 %. You asked for less filtering → suggest drop, and update the self-test. |
| Rule-based fallback when the Chair hasn't written a summary | `rule_briefing()`: latest decision, open questions, cards, hold, rounds sent, council active/quiet | Free (already computed). I recommend restoring — v2 shows an empty sentence instead. |
| Chair's latest verdict detail + who + "show" | status strip | One line under Where things stand. |
| Chair line and "guessed from who issues GREEN/BLOCK" | `chair-line` | Matters: Ask-the-Chair uses that guess. Show only when inferred. |
| Ask chips: reminded N×, marked as a question, from the Chair's summary; "Also tagged you N× without a question" | Needs-you inbox | Small text under each question. |
| Transcript cues: "asks you" / "tags you" chips and highlight; full `DD-MM-YYYY HH:MM` time with tz tooltip | `.msg.asks`, `fmt_time` | v2 shows only HH:MM (ambiguous across days). Restore. |
| Earlier summaries, Track chips for card ids named in the room, "unreadable right now" cards, `sends_note`/ownership note, why-Ask-the-Chair-is-unavailable line | observer/briefing panels | Fits inside Observer drawers. |
| Markdown styling (code blocks, lists, tables, links, strikethrough) | `markdown::render` output in every message | Not designed in v2 — needs a small prose style set. |

## D. Test and tooling impact (what a port must touch)
- Prototype defines **3 of 87** app ids (it uses `data-act`) — expected; the port reuses the app's ids.
- `ui.rs` unit tests: 38 tests / 126 asserts, 61 ids. Those asserting a section is on the *summary page* (`#observer`, `#stop`, `#chair`, `#board`, `#compose`) need a navigation step because v2 moves them to the Observer page; `#filters`/`.fchip` tests go if filters are dropped.
- `scripts-ui-selftest.sh` (44 ids, 17 selectors): `li.item` → room row, `#observer` right after select, `#filters`, `.log` after "open transcript" change; 24 of its 75 steps touch a selector that moves, is renamed or disappears (grep-based count). Only `ui.rs` and `main.rs` reference the DOM; no other script or crate does.
- Add a pure `phase()` next to `status_line()` with unit tests, so state naming is tested like the rest of `readview.rs`.

## E. Proposed fix list (design-only, then re-run the audit)
Fix B1–B9 in the prototype and spec; restore C items you approve; add a persistent notice area; add Loading/Failed/Fulfilled/Stopped/Unverified/Idle-with-notice screens; correct Remove copy from `consequences()`; align form rules with `roomform`; make the status sentence follow `status_line` order; re-run WKWebView tests; add a coverage check that every app id maps to a drawn element or an explicit "removed" entry.
