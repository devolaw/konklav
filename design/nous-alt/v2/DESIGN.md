---
version: 2.0
name: Patch Parliament — Nous Alt (v2)
description: One calm screen per app state. The app changes its own state; the UI draws only the controls valid in that state. Single-pane on phones, rooms + room on desktop.
platform: Dioxus 0.7 desktop now; same layout works at phone width (container-query driven)
themes: [dark, light]
source_of_tokens: hermes-agent apps/shared/src/theme-presets.ts → 'nous-alt'
---

# Patch Parliament — Nous Alt, v2

## What changed after review
1. **The user never filters state.** v1 had a state switcher and transcript filter chips that read as "the user picks the state". v2 has neither. State is *derived* from what is happening (Hermes connection, council messages, member failures, holds, stuck cards, round cap, posting permission). The owner only acts (answer, arm, pause, carry on …) and the app moves on. In the prototype the **Sim** drawer (bottom-right) fires those happenings as events; it is not part of the app.
2. **Less on screen, bigger.** The left column is now only room names and one sentence each. Observer mechanics, history, cards and link line moved off the room page. Controls are 48 px high; text is 16 px+.
3. **Works on a phone.** One layout, two arrangements, driven by container width (not device sniffing): ≥ 960 px = rooms (340 px) + room; < 960 px = one pane at a time with a back button.

## The state machine
A room's state is derived, in this priority order (first match wins):

| State | Condition | Sentence under the title | What the page draws (besides summary + Transcript/Observer rows) |
|---|---|---|---|
| mirror | Desktop copy | "A read-only copy of a Desktop group…" | **Import as hosted room** |
| offline | engine not ok | "Offline. You can read…" | nothing that sends |
| needs | asks > 0 | "2 questions are waiting for you." | inverted **Needs you** block; options + Reply only if posting is on; Dismiss, Show message always |
| holding | Hermes holds a turn | "On hold. Hermes is holding a turn…" | **Carry on without it** (+ Ask Hermes to retry if posting on); Desktop-only hold = plain instruction, no buttons |
| trouble | member failing, rounds held | "On hold. Forge keeps failing…" | **Resume rounds** |
| stuck | linked card stuck | "Waiting on stuck work." | Carry on without it / Wait for it again |
| paused | owner paused | "Paused…" | **Arm again** |
| off | never armed | "Observer off. The app only reads this room." | **Arm observer** |
| roundsfull | rounds used = cap | "Round allowance used up." | **Allow +N more** (posting on only) |
| working / quiet | armed, cards running / not | "Working. 2 cards running." / "Quiet." | **Pause observer** |

Rules that follow:
- **Hide, never disable.** No greyed buttons or "not allowed" notes. Posting off ⇒ no composer, no Reply, no option buttons, no Stop, no Ask the Chair (a single "Posting off" tag explains it).
- **One primary button.** The header button exists only in calm states (off / paused / working / quiet / mirror). In needs / holding / trouble / stuck / roundsfull the block that needs you owns the action, so there is never a second filled button.
- **Only attention is loud:** needs = inverted block (cream on blue / white on brand-blue); hold / rounds = solid-border block; trouble / stuck = dashed block. Everything else is quiet type.
- **Irreversible = typed.** Remove room draws its confirm button only when the exact name is typed.

## Screens
- **Rooms:** wordmark, rows of *name + one sentence* ("2 questions for you", "Working", "Read-only copy"), `+ New room`. A row that needs you is filled. No counts, badges, glyphs or source labels.
- **Room:** title → sentence → (primary button) → attention blocks → Where things stand (summary, up to a few points, "Ask the Chair" link only when allowed) → one line "Round 7 of 20 · 2 of 3 cards running · Chair says GREEN" (armed only) → two rows: Transcript (message count, new count) and Observer (state, posting). Composer docked at the bottom when posting is on.
- **Transcript:** newest first, Chair messages with a bar, auto rounds collapsed to a line, long messages collapsed to a headline, "new since you last looked" marker. No filters.
- **Observer:** state sentence, posting on/off + how to change it, Controls (only valid ones), drawers *Linked cards* (cards, link line, adopt a card; armed only) and *History* (what the app sent, Chair's decisions; only if any), danger zone.
- **New room / Import:** one column. Name → members (profile select + handle; display name behind a link; Remove only when > 1) → two switches (own board, let app post) → `Create room`, which is replaced by the first missing field until valid.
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
