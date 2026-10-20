# M2 — continuation core port (plugin TS → Rust)

Status: implemented and tested locally. READ-ONLY by default: the room port's live-send gate is closed
(`HostedRoomPort::new(.., allow_live_sends = false)` refuses before any RPC). Nothing here enables sends.

## Mapping
| Plugin (TS) | Rust | Notes |
|---|---|---|
| `contracts.ts` state/records | `pp-core::model` | Same JSON field names → `state.v1` loads in both (round-trip test). |
| `bridge/state.ts` | `pp-core::store` | Intent copy on the record is kept in lock-step by `update_intent` (TS aliased one object). |
| `bridge/done.ts` | `pp-core::done` | All T05 cases ported. |
| `bridge/root.ts` | `pp-core::root` | Same text, same 64 KiB overflow rule (no truncation). |
| `controller.ts` catchUp | `pp-core::catchup` (+ `Engine::apply_catchup`) | Page validation is an accumulator; partial reads never advance the cursor past consumed events. |
| `controller.ts` arm/tick/emitRoot | `pp-core::engine` (pure) + `pp-core::runner` (async over ports) | Engine names its `Binding` on every call. |
| `native/room-port.ts` | `pp-core::ports` + `pp-hermes::room::HostedRoomPort` | `append_root` refuses with `Disabled` before any RPC while gated. |
| `observer.ts` + runtime `observe` | `pp-core::observer` | Change-gated by `attempted_signature`; backoff 5s→60s; 10s read deadline constant. The timer loop is M3 (daemon). |

## Structural difference
The plugin's Sentinel rounds 8–10 (group switched mid-flight stamps/aborts) are structurally absent: the
engine has no "current attachment", each runner operation takes `&mut self` (strictly serialized), and
windows/records are keyed per lineage (test `two_groups_never_leak_state_or_window`).

## Defects found while porting (by source reading; NOT reproduced in the plugin, plugin untouched)
1. **Restart ⇒ duplicate root / permanent hold.** The plugin's event window is memory-only; after a reload
   `latestHuman` is computed from an empty window, which changes the trigger key (new ordinal ⇒ a second logical
   root for the same trigger) and makes "human awaiting an episode" true forever. Rust hydrates the window from
   the post-arm log on first use and floors `latest_human` with the persisted high-water mark.
   Tests: `restart_keeps_the_same_trigger_key_so_no_second_mint`,
   `restart_between_human_message_and_tick_does_not_hold_pending_human_forever` (both verified RED without the fix).
2. **Lost-reply reconcile inflated `latest_human_seq`.** A bridge root ingested before it is recorded as issued
   counted as human input. Rust restores the genuine high-water mark on reconcile.
   Test: `lost_reply_reconcile_does_not_inflate_the_genuine_human_high_water_mark` (verified RED without the fix).
3. **Board anchor read only one page.** A new binding anchored at the max id of the first 200 events. Rust pages to
   the tail (test `new_binding_anchors_board_cursor_at_the_full_tail_across_pages`, 450 events).

## Not ported yet (deliberately)
- UI snapshot projection (`UiSnapshot`) — the Dioxus layer derives its own view in M3.
- `findLinkedTasks` enrollment helper — M5 (needs a Hermes kanban read path; `hermes serve` exposes none we verified).
- Gateway-event wake hints (`observerHintMatches`) — the plugin never had a real emitter either.
- Cross-process ownership: `Ownership::ProcessLock` exists; the exclusive lock itself is M3.

## Evidence
- `cargo test --workspace`: 106 tests (pp-core 84: model 5, done 9, root 4, store 8, catchup 7, scenarios 40, observer 10, …).
- `PP_LIVE=1 cargo test -p pp-hermes --test live`: arms (read-only) against a real hosted room — 994 events paged, cursor 994 —
  then `observe` ⇒ `Quiet`; zero sends (gate closed, NullPersist).
