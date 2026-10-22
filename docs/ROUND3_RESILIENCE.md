# Round 3 — resilience, the sent-log, one-click answers

## 1. What broke when Hermes died (found by testing, not assumed)
`kill -9` on the app-owned `hermes serve`: the process became a zombie, the app never noticed, `--status` said "alive", the websocket
stayed closed forever and every service failed until the app was restarted. The server and the connection were created once.

### Fix
- `pp-hermes/src/supervisor.rs`: every 2 s checks `server.exited()` (reaps zombies) and `client.is_open()`.
  - process gone -> restart it on the **same port and token** (so Kanban ports/URLs captured earlier stay valid), reconnect the SAME
    `RpcClient` handle in place, back off 1,2,4,8,16,30 s between failed attempts;
  - socket closed but process alive -> reconnect; 3 failed reconnects -> replace the process.
  - Only the instance holding the owner lock supervises (a diagnostic process never respawns anything).
- `RpcClient` is now reconnectable: calls on a closed socket fail fast (`Closed`), in-flight calls are failed, `reconnect(url)` swaps the socket.
- UI: a banner in the left column while Hermes is down/restarting; one notification when it has been restarted (respects `--notifications`).
- `--status` reports a defunct server as "DEFUNCT" instead of "alive".
- The existing at-least-once machinery did the rest: a root whose send was cut off is kept as the same intent ("send uncertain — same intent kept")
  and verified against the room log, so it is not posted twice.

### Tests
- Unit: backoff, banner, reconnect without restart, and a **fake hermes** (a python websocket server) that is `kill -9`'d: detected, restarted on the same port,
  new pid, the same client handle answers again.
- Real app + real Hermes: `kill -9` twice in a row -> new server each time, no leak after quit.
- `pp-app --m11-live <room> <crash|freeze-server|freeze-app|none>` (throwaway room only): fault injected right after the app's first root,
  4 minutes of observation. Deterministic checks: engine recovered, service recovered (below the 3-failure alert threshold), no root posted twice.
  What the council does after the fault is reported, not asserted.

Results: see the table in the session report; raw logs were in `$TMPDIR/m11*.log` (not kept).

### Known limits
- A frozen (SIGSTOP) or sleeping Mac is not a crash: reads time out (10 s each) and the service retries; nothing is restarted. Real lid-close sleep was NOT tested
  (it would suspend the tester too); `freeze-app` (SIGSTOP of the whole app for 75 s) is the stand-in.
- If something else grabs the old port during the restart window, the new server cannot bind and the banner keeps showing "restarting" (it retries with backoff). Quit and reopen then.
- Occasional single "incomplete" reads (one `groups.*` call over the 10 s limit) happen with no fault at all; they clear on the next read and only show after 3 in a row.
- A round that Hermes was running when it crashed is lost on the Hermes side; the app does not replay it. After the next trigger the council continues.

## 2. "What the app sent" (sent-log)
Panel in the status strip: each automatic round, newest first — time, a sentence saying why, linked cards carried, and how the council answered
(replies, who, time to first reply, rough word count). Derived from the room log (the rounds are in the room as messages), so it is exactly what the council saw
and needs no new storage. Reasons come from the real root text (a test round-trips all four).

## 3. One-click answers
Option buttons on a "Needs you" card now show the exact text that will be posted ("Answer to lead's question ("…"): Ship Friday") with Send / Edit first / Cancel.
The text never contains `@` (a mention would narrow Hermes' round to one member). Sending uses the same idempotent compose path as "Send as you"; only offered where
sending is allowed for the room. Your message closes the older questions automatically.
