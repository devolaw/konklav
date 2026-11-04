---
version: 3.0
name: Patch Parliament — Nous Alt (v3)
description: One calm screen per app state. The app changes its own state; the UI draws only the controls valid in that state. Single-pane on phones, rooms + room on desktop.
platform: Dioxus 0.7 desktop now; same layout works at phone width (container-query driven)
themes: [dark, light]
source_of_tokens: hermes-agent apps/shared/src/theme-presets.ts → 'nous-alt'
---

# Patch Parliament — Nous Alt, v3

v3 = v2 + the compatibility pass in `COMPAT.md` (every behaviour of the current app accounted for). Sections below describe the final design; the state table reflects the app's own `status_line` order.

## What changed after review
1. **The user never filters state.** v1 had a state switcher and transcript filter chips that read as "the user picks the state". v2 has neither. State is *derived* from what is happening (Hermes connection, council messages, member failures, holds, stuck cards, round cap, posting permission). The owner only acts (answer, arm, pause, carry on …) and the app moves on. In the prototype the **Sim** drawer (bottom-right) fires those happenings as events; it is not part of the app.
2. **Less on screen, bigger.** The left column is now only room names and one sentence each. Observer mechanics, history, cards and link line moved off the room page. Controls are 48 px high; text is 16 px+.
3. **Works on a phone.** One layout, two arrangements, driven by container width (not device sniffing): ≥ 960 px = rooms (340 px) + room; < 960 px = one pane at a time with a back button.

## The state machine
A room's state is derived, in the app's own `status_line` order (first match wins):

| State | Condition | Sentence | What the page draws besides summary + Transcript/Observer rows |
|---|---|---|---|
| mirror | Desktop copy | "A read-only copy of a Desktop group…" | **Import as hosted room** |
| loading / failed | room pane not ready | "Loading…" / "Could not open this room" + error | nothing else |
| offline | engine banner up | "Engine offline…" | nothing that sends |
| holding | Hermes holds a turn | "On hold. Hermes is waiting for your decision…" | **Carry on without it** (+ retry if posting on); Desktop-only = instruction only; "Hold for it again" for set-aside turns |
| trouble | members failing **and armed and held** | "On hold. Forge (Out of credits) cannot run…" | **Resume rounds** |
| needs | asks > 0 | "2 questions are waiting for you." | inverted **Needs you** block |
| stuck | linked card stuck | "Waiting on stuck work." | Carry on without it / Wait for it again |
| roundsfull | armed and used ≥ cap | "Round allowance used up (n of N)." | **Allow +N** (posting on) |
| fulfilled / stopped / paused / off | not armed; why | "Fulfilled…" / "Stopped…" / "Paused…" / "Observer off…" | **Arm again** / **Arm observer** |
| working / quiet | armed; cards running or not | "Working…" / "Quiet…" | **Pause observer** |

Independent of the state above: the round-allowance block and the trouble / stuck / ownership blocks are drawn whenever their own condition holds; the Observer page always offers Arm / Pause / Check now / Stop according to the app's rules (`can_arm`, `can_pause`, observer exists, `sends_on`).

Rules that follow:
- **Hide, never disable.** No greyed buttons. Posting off ⇒ no composer, Reply, option buttons, Stop or Ask the Chair.
- **One primary button on the room page**, only in calm states; blocks that need you own their action.
- **Only attention is loud.** needs = inverted block; hold / rounds = solid-border; trouble / stuck / ownership = dashed.
- **Messages persist.** One notice bar (dismissable) carries the app's own result texts; it also shows on the phone's room list.
- **Irreversible = typed.** Remove draws its confirm button only on the exact name.

## Screens
- **Rooms:** wordmark, rows of *name + one sentence* ("2 questions for you", "Working", "Read-only copy"), `+ New room`. A row that needs you is filled. No counts, badges, glyphs or source labels.
- **Room:** title → sentence → (primary button) → attention blocks → Where things stand (summary, up to a few points, "Ask the Chair" link only when allowed) → one line "Round 7 of 20 · 2 of 3 cards running · Chair says GREEN" (armed only) → two rows: Transcript (message count, new count) and Observer (state, posting). Composer docked at the bottom when posting is on.
- **Transcript:** newest first; Chair messages with a bar; "asks you" / "tags you" cues; full dd-mm-yyyy hh:mm times; auto rounds collapsed to a line; long messages collapsed to a headline; markdown prose styles; "new since you last looked" marker. No filters.
- **Observer:** headline (the app's wording), posting on/off + how to change it, Controls, drawers *Details* (ownership, activity, bound request, root, hold, facts, attention), *Linked cards* (cards incl. unreadable, link line, adopt + Track chips) and *History* (what the app sent, Chair's decisions), danger zone.
- **New room / Import:** one column. Name → members (profile, handle, display name; starts empty) → two switches (own board with clash check, let app post) → `Create room`, replaced by the first problem until the form is valid; "Creating…" and server errors beside it.
- **Connection:** starting / unreachable / no rooms are full-screen single messages; nothing else is drawn.

## Responsive
- Container query on the app frame: ≥ 960 px split view; below, single pane. Back button only in single-pane. Sheets are bottom sheets under 700 px, centred above.
- Tap targets ≥ 44 px (buttons 48 px); button rows wrap to full width on narrow screens; safe-area insets respected; no horizontal scrolling at 390 / 820 / 1440.

## Tokens (Nous Alt, unchanged)
| Role | Dark | Light |
|---|---|---|
| Page | `#0D2F86` | `#F8FAFF` |
| Rail | `#09286F` | `#F3F7FF` |
| Card / selected | `#12378F` | `#FFFFFF` |
| Foreground | `#FFE6CB` | `#17171A` |
| Muted | `#B5C7F3` | `#666678` |
| Hairline | `#3158AD` | blue @ 24 % |
| Accent | `#FFE6CB` on `#0D2F86` | `#0053FD` on `#FCFCFC` |
| Danger | `#C0473A` | `#C72E4D` |

Type: Courier Prime 700 for titles, labels, buttons (embedded subset); system sans for body. Square corners, no shadows.

## v4 — graphics instead of words
Brief: the UI was ~99 % text. Rule now: **a word is only used where a picture is ambiguous or the content is prose.** Everything else is drawn with the same square, 2 px, no-fill language. Icons: `icons.svg` (53 hand-drawn symbols, 24 grid, butt caps, mitre joins, `currentColor`), inlined at build.
- **Room state = a glyph square** (one per phase): ? needs you · pause-box hold · broken-user trouble · hourglass stuck · rounds-ring allowance · tick fulfilled · stop · pause · power off · burst working · moon quiet · plug offline · copy mirror. Solid = needs you, ring = held, dashed = trouble/unavailable. The word stays beside it as a caption (rail) or as the sentence.
- **The council is drawn** (`hemicycle`): members as seats on an arc, You on the podium; Chair has the crown + notched seat; seats asking you are solid with a dotted link to You; the last speaker is filled; failing members are dashed; unknown seats (mirror) are empty. Tempo bars under it: message rhythm, unseen ones solid.
- **Buttons**: secondary actions are icon-only 48 px squares (reply, dismiss, show, mark read, cancel, track, remove member, send…), each with `aria-label` + tooltip. Primary actions keep icon + one short word. Observer controls are 4 icon **tiles** (Arm / Pause / Check / Stop). "Add member" and "New room" are a plus.
- **Numbers are meters**: rounds = segmented gauge (∞ for no limit), cards = pips (solid running, dashed queued, hollow done), failures = pips, unread = chat icon + count, waiting = clock. Verdicts = ✓ / – / ✕ squares. Messages have initials avatars (Chair filled, You solid, app rounds dashed). Briefing points have a type icon (decided, in progress, next, open).
- **Explanations fold behind a `?` button** (`<details class="why">`), the full sentence stays in the DOM. Details-drawer keys carry icons.
- Accessibility: every icon-only button has a name, decorative icons are `aria-hidden`, the hemicycle is `role=img` with a spoken summary, the full app sentences remain as screen-reader text (`.sr`).
- Measured (visible words, WKWebView 1440): needs room 216 → 154, working room 140 → 103, observer 70 → 48, trouble room 230 → 167; button words 48 → 23 on the needs room. Transcript is mostly message prose, so it only dropped 229 → 214.

## v5 — no redundant outlines
Feedback on v4: boxing every icon made it worse. Rule: **if the icon or a fill carries the element, it gets no outline.**
- Icon buttons, state glyphs, nav-row icons, `?` buttons, verdict marks, briefing-point icons, loading/empty icons: bare icons. Hit area stays 44–48 px (invisible); hover shows a tone, not a box. Primary icon actions (send, track) are the accent colour, not a filled square.
- Shapes are **filled**, never outlined: council seats (tone = role: neutral, speaking, asking you, failing), pips, gauge segments, chips, tags, avatars, secondary buttons (tone fill), confirm boxes, notices (tone + left bar), inputs (tone + one underline).
- Alerts and blocks use a single left bar (dotted = trouble) instead of a box. Sheets have no border.
- The only outlines left: the keyboard focus ring, a temporary "jump to" highlight on a message, and divider rules.
- Danger colour marks failing seats/buttons; "needs you" stays the inverted solid block.

---

# v6 — rebuilt from the ground (direction A "Field" + C "Chat")

v1–v5 were one text page with decoration added. v6 starts from the four jobs: *does anything need me → answer it → where do things stand → (rarely) control the observer*. Chosen by the owner from the directions board (`directions.html`): **A** as the skeleton, **C**'s conversation for the room. Rejected by the owner: B's bottom bar and B's show/hide buttons on the room list.

**Five screens, nothing else**
1. **Rooms** — one full-width band per room. Rooms that need you are the accent colour with a giant count; problem rooms are red; calm rooms are navy.
2. **Field** (a room that needs you) — the whole screen *is* the state. Cream/brand-blue = a question: one giant sentence, the options as full-width bars, Reply / Dismiss / Show message as icon + word. Red = a problem (Hermes holding, members failing, stuck work), same grammar. Several items stack as full screens.
3. **Chat** (everything calm, or via the 💬 button from a field) — the room as a conversation. A one-line pinned summary on top (tap → Summary), messages, the open question as the last message with its answers, composer at the bottom. Header action: Pause (icon) or Arm / Import (word).
4. **Summary** — giant state word, the Chair's sentence, decided / in progress / open, meters, Ask the Chair.
5. **Observer** — giant state word, the actions as bars, details, cards, history, Remove (a plain underlined link in a quiet zone).
Forms and the Arm / Remove sheets are unchanged in behaviour.

**Rules (all enforced by tests, section H)**
- No element draws a rectangular outline; separation is tone or one divider line.
- No bottom bar, no fixed/sticky chrome; no show/hide or expand/collapse control anywhere (app rounds are shown in full, small and muted).
- Icons only where universal: back, add, close/dismiss, send, pause, observer (eye), conversation. Every other action is a word, or icon + word. No orphan icons.
- One typeface, ≤ 6 sizes; one primary action per field item; a question or a problem owns the screen's action (no Arm/Pause beside it, also in the chat view).
- The state is the colour: question ≠ problem ≠ calm.

**Deliberate behaviour changes vs v3/v5**
- Retired self-test steps `.expand`, `.msg.auto .autoline`, `.msg.auto > .body` (collapse/expand of app rounds) — recorded in `removed-ids.json`.
- The Observer row's "needs a look" flag is gone with the row; the ownership problem is a red strip in the room and a line in the Observer details.
- Council seats, tempo bars, per-state glyphs (v4/v5 graphics) are removed: they carried no readable information.
- Port note: the Dioxus `selftest_js` and the `ui.rs` DOM must be re-pointed at these screens (the `#briefing` "main page" assumption changes: the main page is now field or chat).

**Verification (WKWebView, the app's engine)**: 112 checks pass at 1440 / 820 / 390; id coverage 121 drawn + 4 removed of 125, 0 unaccounted; 5 mutations (outline, sticky bar, expand toggle, nameless icon button, header action beside a question) each turn the suite red. **Not covered**: the native Dioxus render, screen reader, landscape, real touch device, more than ~5 council members, and the Hermes engine itself.

---

# v7 — two corrections to v6 (owner feedback)

**1. Content is divided by filled blocks and graphics, never by text alignment.** (v6 Summary/Observer were a heading plus text rows lined up in columns.) Rule: if it has to be words, the words sit in a filled block, like a message in the conversation; if it can be a graphic, it is one.
- *Block* (`.blk`): an icon cell (tone = meaning) + a filled body. Used for the state sentence, Decided / In progress / Open, the Chair line, the verdict, earlier summaries, rule-based status lines, Observer state, posting, details, attention notes, and the “why not” lines.
- *Chair’s words* (`.say`): a filled block with the same left bar as a Chair message in the conversation; the time and “Show message” live inside it.
- *Tiles* (`.tile`): Rounds and Cards running as a number plus a segmented meter (a real graphic instead of a sentence). The sentence stays for screen readers only.
- Tone vocabulary (no new colours): accent = good / done / waiting on you, muted = in progress, red = problem. Decided = accent + check, In progress = muted + spinner, Open = grey-blue + flag. (A first pass used the foreground colour for Open, which equals the accent in the dark theme; the test caught it.)
- The summary has no divider rules at all (enforced); list rows (cards, history, sent) are filled rows, not ruled rows; the red field’s member/stuck items are filled blocks.
- The big state word no longer repeats itself in the sentence under it.

**2. Answer actions are one grid, on every size.**
- Phone: Wait / Ship unsigned are full-width bars (label left, arrow right); Reply / Dismiss / Show message are three equal full-width tiles directly under them (icon over word).
- Desktop (split view, ≥ 960 px): the field becomes two columns — the giant question on the left, one answer column (380–460 px) on the right with the option bars on top and the three tiles under them, all exactly the same width; bars are taller (88 px). The same two-column composition is used by the open-question card at the end of the conversation (max 1000 px).
- Tests assert: 3 equal tiles in one row; tiles span exactly the width of the option bars; on phone the column spans the screen; on desktop question and answers sit side by side.

**Verification** (WKWebView): 130 checks pass at 1440 / 820 / 390; id coverage 121 + 4 removed of 125, 0 unaccounted. Six new mutations (left-packed tiles, one narrow tile, unfilled blocks, divider rules back, accent/open collision, stacked desktop layout) each turn the suite red. Two real defects were found by the tests and fixed (tone collision in dark; the chat card's desktop rule being overridden by a later base rule). **Not covered**: native Dioxus render, screen reader, landscape, real touch device, more than ~5 members.
