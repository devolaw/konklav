# M4 — compose door and live sends (one allowlisted room)

Owner approval (2026-10-20, Dino): sends are permitted ONLY to a throwaway room. The Desktop bot group
"Patch Parliament Throwaway Room" cannot be driven by another app (the Desktop orchestrates its rounds client-side;
Hermes exposes no send seam for it), so the owner chose: create a hosted twin.

- Created (one `groups.create`, idempotent): room `pp-throwaway-hosted`, "Patch Parliament Throwaway (hosted)",
  members `m-chair` (profile forge, handle chair), `m-scout` (scout), `m-scribe` (scribe) — all qwen3.8-flash.
- Allowlisted in `~/Library/Application Support/PatchParliament/config.json` via `pp-app --allow-sends pp-throwaway-hosted`.

## What is enabled
- **Send gate = owner allowlist** (`config.json`, default empty, corrupt ⇒ empty). One gate for everything that posts:
  compose AND automatic continuation roots AND native Stop. Read at service start (restart to change).
  Manage with `pp-app --allow-sends|--deny-sends <room>` / `--show-sends`. The UI cannot change it.
- **Compose door** (`Runner::compose` → `RoomPort::append_user`): `groups.send` with payload exactly `{text, thread_id}`;
  empty / >64 KiB rejected locally; a lost reply is retried with the SAME client id (idempotent, tested). The composed
  message is genuine human input (never recorded as a bridge root; becomes a follow-up of the bound target).
- **UI**: compose box + "Send as you" + "Stop discussion (native)" appear only for allowlisted rooms; otherwise the panel says
  how to allow it. Notices: Sent / not confirmed (retry won't duplicate) / refused / rejected.
- Automatic roots keep the visible automation header (hosted attribution may show as User(user): disclosed, not hidden).

## Live evidence (real Hermes, throwaway data dir, only `pp-throwaway-hosted` allowed)
`pp-app --m4-live pp-throwaway-hosted` (refuses with exit 3 when the room is not allowlisted — verified for an
unallowlisted room and for another room while ours was allowed):
1. service up, `sends_enabled=true`, `ProcessLock`
2. compose human request (seq 1) → arm on it (Chair = m-chair)
3. three members replied; episode settled; observer sent **exactly one** continuation root (accepted)
4. Chair posted the exact done token in the root's episode → `ChairDone` accepted → disarmed, outstanding cleared
5. pause + native stop → read-back `Confirmed`
Final room log: 2 `message.user` (my request + the one root), 6 `message.member`, 9 `turn.settled`, 2 `room.activity`,
1 `room.stop_requested`. Persisted: intent `episode_settled_decision` accepted, observer disposition `fulfilled`. No orphan server.

## Tests
`cargo test --workspace`: compose sent/disabled/rejected/idempotent-retry (core), through-the-service + gate (daemon),
allowlist default/round-trip/corrupt-fails-closed/idempotent (config), UI: compose+stop only when sends on.

## Not done / limits
- Click-through of Send/Stop buttons not driven (handlers call the tested service API).
- Allowlist change needs an app restart. No per-session send budget by design (D-07), so the live run was bounded by me:
  max 2 roots, 7 min, then pause + stop.
- The Desktop bot group stays read-only. Board (B) and Chair auto-selection remain M5.
