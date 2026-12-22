# Konklav

[![CI](https://github.com/devolaw/konklav/actions/workflows/ci.yml/badge.svg)](https://github.com/devolaw/konklav/actions/workflows/ci.yml)

**An autopilot that keeps long-running agent teams working towards a goal, and pulls you in only when they need you.**

Konklav is a macOS app for [Hermes Agent](https://github.com/NousResearch/hermes-agent) group rooms.
It is an independent project, not affiliated with or endorsed by Nous Research.

![30-second demo: a Konklav room builds, tests and fixes a small browser game](docs/demo/konklav-demo.gif)

*A room builds a browser game, finds a bug in it, fixes it and finishes, with one
decision from me. The real run took 79 minutes.*

## Why

Hermes lets several bots, each on its own model, discuss in one room. Two gaps stop that from being real teamwork:

1. **The discussion stops after a few rounds.** Someone has to come back and restart it.
2. **Work handed to the Kanban board never comes back.** A bot can create a task, but the room is not told when it
   finishes, blocks or needs review, so the discussion cannot act on the result.

Konklav closes both: the room keeps going until the goal is done, and linked tasks report back into the discussion.

## What it does

**Keeps the team working**
- **Goal and finish line.** Post your request, choose a Chair and **Start autopilot**. Konklav sends a continuation round
  each time the discussion settles, until the Chair posts the goal's done token. Whether the goal is met stays the
  Chair's call.
- **Round limit you control.** 20 rounds by default; change it or turn it off (`--round-limit N|off`). At the limit the
  next round is held, never dropped, until you press **Add 10 rounds**.
- **Kanban feedback.** Each goal has a link line that bots put in the cards they create (cards without one can be
  adopted). When a linked card is done, blocked or in review, the room is woken with the result. A room can have its
  own Kanban board, kept apart from your other work.

**Notices when the loop is stuck**
- **Stuck work:** a linked card that Hermes reports as stranded, or that has not moved for 3 hours, no longer holds the
  room. The council is told, and you can let the room carry on without it.
- **Ignored instructions:** when the Chair asks a member to do something and that member never responds, the next
  round follows it up.
- **Failing members:** if a member's turns keep failing for a lasting reason (for example, out of credits), Konklav stops
  spending rounds until you fix it. Occasional failures are only shown.

**Keeps you in charge without reading everything**
- **Needs you:** questions addressed to you are separated from reminders, with one-click answers for
  `Ask-Owner:` questions, a badge, a dot on the menu-bar icon and one notification per question.
- **Home page:** the Chair's short Done / Now / Next / Blocked briefing, the autopilot status and its controls.
  The full conversation is one click away, and you can ask the Chair for an update at any time.
- **Notifications** for a finished goal, card changes, the round limit and Hermes restarts.

## How it stays safe running unattended

- **It only posts where you allow it.** A room must be on your allowlist (**Let the app write here** when you create
  the room, or `--allow-sends <room>`); everywhere else Konklav is read-only.
- **It never edits Kanban cards.** It reads them; fixing a stuck card is the council's job or yours.
- **Spending is bounded:** the round limit, and the pause on members that keep failing.
- **Room text is untrusted:** raw HTML is shown as text, images are never loaded, links are limited to http(s) and
  mailto, and notification text cannot inject script.
- **It recovers on its own:** if Hermes crashes, Konklav restarts and reconnects it, and never posts the same round twice.
  Only one Konklav instance makes decisions at a time, and each room's state is saved atomically.

## Requirements

- macOS (tested on Apple silicon)
- [Hermes Agent](https://github.com/NousResearch/hermes-agent) installed locally, with the `hermes` command available.
  Tested against Hermes Agent v1.0.8 (commit `a6a7059`).
- Rust (stable), only to build from source

## Install

**Download (Apple silicon):** get `Konklav-0.1.0-macos-arm64.zip` from
[Releases](https://github.com/devolaw/konklav/releases/latest), unzip it and move `Konklav.app` to Applications.

**Or build from source** (needs Rust):

```bash
git clone https://github.com/devolaw/konklav.git
cd konklav
./scripts-bundle.sh            # builds dist/Konklav.app
open dist/Konklav.app
```

The app is ad-hoc signed, not notarized: the first time, right-click it in Finder and choose **Open**.
If Konklav cannot find `hermes`, set `PP_HERMES_BIN` or `"hermes_bin"` in its `config.json`; the error lists every
path it tried.

Start at login (optional): run `Konklav.app/Contents/MacOS/pp-app --install-autostart` from the app's final location;
`--remove-autostart` undoes it.

## Use

1. **Create a room** with **New room**: say what it is for, add members from your Hermes profiles, and tick
   **Let the app write here** if you want the autopilot to run there. A Desktop bot group can be copied into a new room.
2. **Post your request** in the room.
3. **Start autopilot**, choosing the Chair. Konklav takes it from there.
4. Answer anything under **Needs you**. Pause or stop the autopilot from the room's Home page.

Useful commands: `--status`, `--show-config`, `--show-sends`, `--round-limit N|off`, `--notifications on|off`.

## Known limits

- **Konklav runs its own Hermes backend.** When another backend is running (for example the Hermes Desktop app), the
  latest Hermes logs Konklav's as "observe-only"; it still works. Joining an existing backend is planned.
- **Desktop bot groups are read-only.** The Desktop runs their rounds itself, so Konklav can show them but not drive
  them. Copy one into a new room to use the autopilot.
- **It relies on Hermes' internal calls**, not a published API, so a Hermes update can break it. Use the tested version
  above if something stops working.
- macOS only; not notarized.

## Development

```bash
cargo test --workspace                                  # unit and scenario tests
PP_LIVE=1 cargo test -p pp-hermes --test live           # read-only checks against your local Hermes
cargo run -p pp-app -- --smoke                          # headless check
```

CI runs `cargo fmt --check`, `cargo clippy -D warnings` and the tests on Linux for the core crates on every push
and pull request. The whole workspace, app included, is checked on macOS by a separate workflow that is run by hand
before each release. The live tests and the `--smoke` check need a real Hermes install, so they run locally against the
tested Hermes version before each release.

| Crate | Role |
|---|---|
| `pp-core` | The decision engine: goals, rounds, done tokens, stuck work, digest. Pure, no I/O. |
| `pp-hermes` | Starts and supervises `hermes serve`; JSON-RPC client; rooms and Kanban. |
| `pp-daemon` | Resident service: one observer per room, owner lock, saved state, notifications. |
| `pp-app` | Dioxus desktop UI, menu-bar icon, command line. |
| `pp-contracts` | Shared types. |

Design decisions, and the real failures each round of work fixed, are in [`docs/`](docs/).

<!-- TODO (optional, your words): a line on how you built it, e.g. by directing coding agents. -->

## Licence

[MIT](LICENSE). Third-party material is listed in [THIRD_PARTY.md](THIRD_PARTY.md).
