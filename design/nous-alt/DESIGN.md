---
version: 1.0
name: Patch Parliament — Nous Alt
description: Minimal, bold, state-driven desktop UI for the Patch Parliament app. Nous Alt palette and type; every control exists only while it is usable.
platform: Dioxus 0.7 desktop (macOS first), 1100–1600 px wide
themes: [dark, light]
source_of_tokens: hermes-agent apps/shared/src/theme-presets.ts → 'nous-alt'
---

# Patch Parliament — Nous Alt redesign

## Intent
The current UI is an observer dashboard: every panel is always on screen and most of it is disabled, explained or irrelevant for the room you are looking at. The redesign inverts that. **The page is a pure function of state; what cannot be used right now is not drawn.** One quiet screen per state, one loud thing at a time.

## Principles
1. **Hide, never disable.** No greyed buttons, no "not allowed" notes. If posting is off there is no composer, no Reply, no option buttons. The reason appears once, as a state tag in the header ("POSTING OFF") and in the Observer tab.
2. **One primary action.** The header carries exactly one filled button, chosen by state (Arm observer → Pause observer, Import as hosted room). When an attention block exists on the page, that block owns the action and the header button disappears, so two filled buttons never compete.
3. **Only attention is loud.** Needs-you is a full inverted block (cream on mission-blue, white on brand-blue). Hold / trouble / stuck are bordered blocks (solid = Hermes holding, dashed = something failing). Everything else is quiet type on the page colour.
4. **Summary first, detail on request.** Three tabs for a hosted room — Summary · Transcript · Observer. A Desktop mirror has Transcript only. Observer mechanics (Chair, board, link line, adopt-a-card, linked cards, remove) live in the Observer tab, not on the summary.
5. **Plain-words status.** One 18 px sentence under the room name says what is going on ("2 questions are waiting for you.", "On hold. Forge keeps failing, so no new rounds go out.").
6. **Irreversible = typed.** Remove room needs the room's name; the confirm button is not drawn until it matches.

## Nous Alt tokens
Taken from `THEME_PRESET_PALETTES['nous-alt']`; no new hues introduced.

| Role | Dark (cream on mission-blue) | Light (glass neutrals + brand blue) |
|---|---|---|
| Page | `#0D2F86` | `#F8FAFF` |
| Rail | `#09286F` | `#F3F7FF` |
| Card / selected | `#12378F` | `#FFFFFF` |
| Foreground | `#FFE6CB` | `#17171A` |
| Muted text | `#B5C7F3` | `#666678` |
| Hairline | `#3158AD` | brand blue @ 24 % |
| Primary / accent | `#FFE6CB` (text on it `#0D2F86`) | `#0053FD` (text on it `#FCFCFC`) |
| Input | `#0B2566` | `#FFFFFF` |
| Danger | `#C0473A` (text `#FFB3A6`) | `#C72E4D` |

Verdict chips need no extra colours: GREEN = filled accent, YELLOW = dashed outline, BLOCK = danger fill.

## Type
- Display / labels / buttons: **Courier Prime** 700 (the Nous Alt font; subset embedded, works offline). Room title 46 px, tight tracking −0.035em. Labels are 11 px caps, +0.16–0.18em.
- Body, summaries, message text: system sans (the Nous Alt sans stack). Briefing summary 21 px, status sentence 18 px, message body 15 px.
- Square corners everywhere; borders are 2 px on actionable things, 1 px hairlines on structure; no shadows, no gradients.

## Anatomy
- **Rail (272 px):** wordmark, room list (name, `LIVE`/`READ-ONLY · n members`, one marker: filled count = questions waiting, pulsing dot = working, hollow square = on hold), `+ New room` text link at the foot.
- **Header:** kicker tags (LIVE / READ-ONLY, members, POSTING OFF) → 46 px room name → status sentence + the single primary action → tabs.
- **Summary page, in this order, each only when present:** Needs you → Hermes is holding this room → Members having trouble → Stuck work → Where things stand (+ Ask the Chair) → numbers strip (latest verdict · rounds sent · linked cards) → New since you looked → What the app sent / Chair's decisions (collapsed rows).
- **Transcript page:** filters (hosted only) → newest first; Chair and asks-you messages carry a left bar; auto rounds collapse to one line; long messages collapse to a headline; "New since you last looked" marker.
- **Observer page:** state line, facts, Controls (only valid ones, never repeating the header action), link line, linked cards, adopt-a-card, danger zone.
- **Composer:** docked, one line, `Send` is drawn only once there is text.
- **Forms (New room / Import):** replace the page; `Create room` is replaced by the first missing field until the form is valid; board-name field exists only while the board box is ticked; member `Remove` only when there is more than one member.

## What "hidden" means here
Every optional element is registered in the prototype with its exact predicate (see `REG` in `index.html`, mirrored in `HANDOFF.md`). The right-hand inspector lists, for the page in view, what is shown and — for what is not — the reason. `test.js` asserts that registry and DOM agree in all 27 states.
