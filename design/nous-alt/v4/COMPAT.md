# Compatibility audit — Nous Alt v3 vs the current Patch Parliament app

Audited against `main` @ `fb788ef`. Read-only on the app: nothing under `crates/` was changed and the running app was not touched.
The first audit (v2) found 9 behaviour gaps and 8 groups of removed information. This file records the fixes and the evidence. The previous audit text is in `v2/COMPAT.md`.

## Verdict
At the design level the prototype now accounts for **every one of the 112 things the app renders or its UI self-test drives**: 110 are drawn, 2 are removed on purpose (transcript filters). All 9 behaviour gaps are fixed and each has an explicit test, run **inside WKWebView (the engine the app uses) at 1440, 820 and 390 px: 96 checks pass at each width, 0 fail**.

"100 % compatible" cannot be proven before the port exists. What is still unproven is listed in "Not verified" below.

## Evidence
| Check | Result |
|---|---|
| Real engine | WKWebView on macOS 26.6: container queries, `cqw`, `:has()` supported |
| In-page tests (`test.js`) | 96 PASS / 0 FAIL at 1440, 820, 390 |
| Id coverage gate (`tools/coverage.py`) | 87 static ids + 8 dynamic id prefixes + 17 self-test selectors = 112; **110 drawn, 2 deliberately removed, 0 unaccounted** |
| Registry vs DOM | Every registered element is checked in every named state (50 states, 40 registered elements) and every page it can be on |
| Mutation check | Re-introducing the v2 bug (Arm hidden while a block owns the page) makes `B1` fail, so the tests do detect it |
| Tap targets / overflow | ≥ 44 px incl. `<select>` (now `appearance:none`) and no horizontal overflow in 18 states |

## B1–B9 (behaviour gaps) — fixed
1. **Arm / Check now / Stop** follow the app's rules (`can_arm = !armed`; Check now whenever the observer exists; Stop whenever sends are on). The Observer page offers them in every state, including an unarmed room with an open question. The header button still yields to the block that needs you.
2. **Allow +N** is drawn whenever the cap is reached and sends are on, independent of other states; "no limit" is supported (`rounds_cap = None`).
3. **Persistent notice** replaces toasts, using the app's own texts: Sent. / Not confirmed… will not duplicate / Not sent: … / Refused / Native Stop requested… / Created… / Removed… / adopt results / stalled, release and briefing messages. A send that is not confirmed keeps the draft; sending the same text again succeeds once. The notice is also visible on the phone's room list and the idle screen.
4. **States added:** Fulfilled (Chair done), Stopped, Paused (distinct); ownership unverified; save failure / read failures / unsent root / hold reason in an Observer *Details* drawer; room Loading… and Failed(error); stalled turns carried on → "Hold for it again".
5. **Remove room** lists the app's consequences verbatim (room id stays taken, messages stay in Hermes, allowlist/state file, linked cards no longer wake any room, armed and running-card warnings), shows members · messages · id, "Removing…" and an inline error; the confirm button exists only on the exact name.
6. **New room form** copies `roomform.rs`: starts with zero members; name / member / handle rules and messages; duplicate handles; board slug rules and clash with existing or archived boards; profile pick fills handle and display name; "Creating…"; server error shown beside Create and the form stays.
7. **Status order** follows `status_line`: Hermes holding → members failing (only when armed) → questions → round limit → cards → activity; the rail label and "who owns the action" rule follow the same order.
8. **Engine banner** shows the backend's text in a strip above the whole app, so it is visible inside a room on a phone; sending controls are not drawn while it is up.
9. **`<select>` height** fixed for WebKit.

## Restored information (owner decision: restore all except filters)
Rule-based "what the app can tell you" list; Chair's latest verdict with detail, who and Show; Chair line with "(guessed from who issues GREEN/BLOCK verdicts)"; ask chips (reminded N×, marked as a question, from the Chair's summary) and "Also tagged you N×"; transcript "asks you" / "tags you" cues and full `dd-mm-yyyy hh:mm` times with offset tooltip; Earlier summaries; Track chips for card ids named in the room; "unreadable right now" cards; ownership and sends notes; reason line when Ask the Chair is unavailable for an actionable reason (no Chair, Hermes holding); full markdown prose styles (lists, code, quotes, tables, links, strikethrough).

## Deliberate differences from today's UI (not bugs)
- Transcript filters and per-speaker hide are not drawn (owner decision). Data is untouched.
- **Create room is not drawn until the form is valid**; the first problem is shown in its place. Consequence for the self-test: the steps "empty member list is rejected" and "a member without a profile is rejected" become "the hint says …". `#rf-error` now means a *server* error only; `#rf-problem` is new.
- While the engine banner is up, send-type controls are hidden rather than failing.
- "Ask the Chair is unavailable" lines are shown only for the two actionable reasons; posting-off and mirror are explained by the tag / header.
- "Check now" shows no toast; its result appears in Observer → Details → Activity.

## Not verified (needs the port)
- Rendering through Dioxus itself (same WKWebView engine, but not exercised).
- `scripts-ui-selftest.sh` against the new DOM (24 of its 75 steps touch a selector that moves page, is renamed or is removed — grep-based count; ids are preserved).
- `ui.rs` unit tests (38 tests / 126 asserts): those asserting Observer controls on the summary page need a navigation step; filter tests go.
- Screen reader, landscape phone, real device.

## v4 note
v4 changes presentation only: same registry, same ids (coverage 124 drawn + 1 removed of 125; two new data-appids, `council` and `tempo`), same rules. 109 checks pass in WKWebView at 1440/820/390. Icon-only buttons are looked up by `aria-label` in the tests.
