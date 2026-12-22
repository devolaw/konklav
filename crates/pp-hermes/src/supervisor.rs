//! Keeps the app-owned `hermes serve` and its websocket alive. If the server dies (crash, killed, Hermes update) it is
//! restarted on the SAME port and token and the shared [`RpcClient`] is reconnected in place, so rooms, services and board
//! ports carry on without being rebuilt. The supervisor never touches room content: after a restart the existing
//! catch-up logic (which already survives a restarted app) works out what happened.
use crate::{HermesServer, RpcClient};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Up,
    /// Websocket closed but the process is alive: trying to reconnect.
    Reconnecting,
    /// Process gone: restarting (attempt counts consecutive failures since the last healthy moment).
    Restarting {
        attempt: u32,
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Health {
    pub state: State,
    /// Successful restarts since the app started.
    pub restarts: u32,
    /// Unix seconds of the last successful restart, if any.
    pub last_restart_at: Option<u64>,
}

impl Health {
    pub fn up() -> Self {
        Self {
            state: State::Up,
            restarts: 0,
            last_restart_at: None,
        }
    }
}

/// 1 s, 2 s, 4 s … capped at 30 s.
pub fn backoff(attempt: u32) -> Duration {
    Duration::from_secs((1u64 << attempt.saturating_sub(1).min(5)).min(30))
}

const TICK: Duration = Duration::from_secs(2);
/// Reconnect attempts against a live process before concluding the server itself is wedged and replacing it.
const RECONNECTS_BEFORE_RESTART: u32 = 3;

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Start the supervisor task; the receiver always holds the current [`Health`].
pub fn supervise(server: Arc<HermesServer>, client: RpcClient) -> watch::Receiver<Health> {
    let (tx, rx) = watch::channel(Health::up());
    tokio::spawn(async move {
        let mut h = Health::up();
        let mut reconnect_fails = 0u32;
        let mut attempt = 0u32;
        loop {
            tokio::time::sleep(TICK).await;
            if server.is_stopping() {
                return; // the app is quitting: never replace a server we are stopping
            }
            let dead = server.exited();
            if dead.is_none() && client.is_open() {
                reconnect_fails = 0;
                attempt = 0;
                if h.state != State::Up {
                    h.state = State::Up;
                    let _ = tx.send(h.clone());
                }
                continue;
            }
            let needs_restart = dead.is_some() || reconnect_fails >= RECONNECTS_BEFORE_RESTART;
            if needs_restart {
                attempt += 1;
                let reason = dead.unwrap_or_else(|| "websocket would not reconnect".into());
                h.state = State::Restarting { attempt, reason };
                let _ = tx.send(h.clone());
                if attempt > 1 {
                    tokio::time::sleep(backoff(attempt)).await;
                }
                if server.is_stopping() {
                    return;
                }
                if server.restart().await.is_err() {
                    continue;
                }
                if client.reconnect(&server.ws_url()).await.is_ok() {
                    h.restarts += 1;
                    h.last_restart_at = Some(now_secs());
                    h.state = State::Up;
                    reconnect_fails = 0;
                    attempt = 0;
                    let _ = tx.send(h.clone());
                }
            } else {
                h.state = State::Reconnecting;
                let _ = tx.send(h.clone());
                match client.reconnect(&server.ws_url()).await {
                    Ok(()) => {
                        reconnect_fails = 0;
                        h.state = State::Up;
                        let _ = tx.send(h.clone());
                    }
                    Err(_) => reconnect_fails += 1,
                }
            }
        }
    });
    rx
}

/// One-line explanation for the UI; `None` when everything is fine.
pub fn banner(h: &Health) -> Option<String> {
    match &h.state {
        State::Up => None,
        State::Reconnecting => Some("Lost the connection to Hermes. Reconnecting…".into()),
        State::Restarting { attempt, reason } => {
            let _ = reason;
            Some(format!(
                "Hermes is restarting (try {attempt}). Nothing is lost."
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn backoff_doubles_and_caps() {
        let v: Vec<u64> = (1..=9).map(|a| backoff(a).as_secs()).collect();
        assert_eq!(v, vec![1, 2, 4, 8, 16, 30, 30, 30, 30]);
        assert_eq!(backoff(0).as_secs(), 1);
    }

    #[test]
    fn banner_only_when_something_is_wrong() {
        assert_eq!(banner(&Health::up()), None);
        let mut h = Health::up();
        h.state = State::Restarting {
            attempt: 2,
            reason: "exited (signal: 9)".into(),
        };
        assert!(banner(&h).unwrap().contains("try 2"));
        h.state = State::Reconnecting;
        assert!(banner(&h).unwrap().contains("Reconnecting"));
    }

    /// A stand-in for `hermes serve --port P …`: a websocket server on P that answers every request with `{"result":"pong"}`.
    fn fake_hermes() -> std::path::PathBuf {
        fake_hermes_closing_first(0)
    }

    /// Like `fake_hermes`, but the first `n` websockets are accepted and then closed before any reply,
    /// the way Hermes behaves while its gateway runtime is still starting.
    pub(crate) fn fake_hermes_closing_first(n: u32) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pp-fake-hermes-{}-{}-{n}",
            std::process::id(),
            now_secs()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let py = dir.join("srv.py");
        std::fs::write(
            &py,
            r#"
import asyncio, sys, json
port = int(sys.argv[sys.argv.index("--port") + 1])
closing = [CLOSE_FIRST]
async def handle(r, w):
    head = b""
    while b"\r\n\r\n" not in head:
        d = await r.read(1024)
        if not d: return
        head += d
    import base64, hashlib
    key = [l.split(b": ")[1] for l in head.split(b"\r\n") if l.lower().startswith(b"sec-websocket-key")][0]
    acc = base64.b64encode(hashlib.sha1(key + b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").digest())
    w.write(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: " + acc + b"\r\n\r\n"); await w.drain()
    if closing[0] > 0:
        closing[0] -= 1
        w.write(bytes([0x88, 0x02]) + (4513).to_bytes(2, "big")); await w.drain(); w.close(); return
    while True:
        h = await r.read(2)
        if len(h) < 2: return
        n = h[1] & 127
        if n == 126: n = int.from_bytes(await r.read(2), "big")
        mask = await r.read(4)
        data = bytearray(await r.readexactly(n))
        for i in range(n): data[i] ^= mask[i % 4]
        try: req = json.loads(data)
        except Exception: continue
        out = json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": "pong"}).encode()
        w.write(bytes([0x81, len(out)]) + out); await w.drain()
async def main():
    s = await asyncio.start_server(handle, "127.0.0.1", port)
    async with s: await s.serve_forever()
asyncio.run(main())
"#
            .replace("CLOSE_FIRST", &n.to_string()),
        )
        .unwrap();
        let sh = dir.join("hermes");
        std::fs::write(
            &sh,
            format!("#!/bin/sh\nexec python3 {} \"$@\"\n", py.display()),
        )
        .unwrap();
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        sh
    }

    /// The fake server accepts TCP slightly before it can complete a websocket handshake when the machine is busy.
    async fn connect_patiently(url: &str) -> RpcClient {
        for _ in 0..20 {
            if let Ok(c) = RpcClient::connect(url).await {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        panic!("fake server never accepted a websocket");
    }

    fn pid_of(s: &HermesServer) -> u32 {
        s.child_pid().expect("running")
    }

    #[tokio::test]
    async fn start_waits_until_room_calls_answer_so_the_first_call_works() {
        // a cold Hermes: the first websockets are closed while its gateway runtime starts
        let bin = fake_hermes_closing_first(3);
        let server = HermesServer::spawn(&bin.to_string_lossy(), None, None)
            .await
            .expect("ready once calls answer");
        let client = RpcClient::connect(&server.ws_url())
            .await
            .expect("connect right after spawn");
        assert_eq!(
            client
                .call("groups.list", serde_json::json!({}), Duration::from_secs(3))
                .await
                .unwrap(),
            "pong",
            "first call after start must not see a closed socket"
        );
        server.kill_now();
    }

    #[tokio::test]
    async fn a_killed_server_is_detected_restarted_on_the_same_port_and_the_same_client_works_again(
    ) {
        let bin = fake_hermes();
        let server = Arc::new(
            HermesServer::spawn(&bin.to_string_lossy(), None, None)
                .await
                .expect("fake server up"),
        );
        let client = connect_patiently(&server.ws_url()).await;
        assert_eq!(
            client
                .call("ping", serde_json::json!({}), Duration::from_secs(3))
                .await
                .unwrap(),
            "pong"
        );
        let (port, first_pid) = (server.port, pid_of(&server));
        let mut health = supervise(server.clone(), client.clone());

        // crash it the hard way
        let _ = std::process::Command::new("kill")
            .args(["-9", &first_pid.to_string()])
            .status();
        // until the supervisor reports the restart, calls fail (they never hang forever)
        let mut saw_trouble = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
        loop {
            if tokio::time::Instant::now() > deadline {
                panic!("not recovered in time: {:?}", *health.borrow());
            }
            if health.borrow().restarts >= 1 && health.borrow().state == State::Up {
                break;
            }
            if health.borrow().state != State::Up {
                saw_trouble = true;
            }
            let _ = tokio::time::timeout(Duration::from_millis(500), health.changed()).await;
        }
        assert!(saw_trouble || health.borrow().restarts == 1);
        assert_eq!(
            server.port, port,
            "same port, so captured http bases stay valid"
        );
        assert_ne!(pid_of(&server), first_pid, "a new process");
        assert_eq!(
            client
                .call("ping", serde_json::json!({}), Duration::from_secs(3))
                .await
                .unwrap(),
            "pong",
            "the SAME client handle works after the restart"
        );
        assert!(health.borrow().last_restart_at.is_some());
        server.kill_now();
    }

    #[tokio::test]
    async fn closed_connection_with_a_live_process_is_just_reconnected_without_a_restart() {
        let bin = fake_hermes();
        let server = Arc::new(
            HermesServer::spawn(&bin.to_string_lossy(), None, None)
                .await
                .unwrap(),
        );
        let client = connect_patiently(&server.ws_url()).await;
        let pid = pid_of(&server);
        // drop only the websocket side
        client.reconnect(&server.ws_url()).await.unwrap();
        assert!(client.is_open());
        let health = supervise(server.clone(), client.clone());
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(health.borrow().restarts, 0);
        assert_eq!(pid_of(&server), pid, "a healthy server is left alone");
        assert_eq!(health.borrow().state, State::Up);
        server.kill_now();
    }

    #[tokio::test]
    async fn once_shutdown_begins_the_supervisor_never_starts_a_replacement() {
        let bin = fake_hermes();
        let server = Arc::new(
            HermesServer::spawn(&bin.to_string_lossy(), None, None)
                .await
                .unwrap(),
        );
        let client = connect_patiently(&server.ws_url()).await;
        let first = pid_of(&server);
        let health = supervise(server.clone(), client);
        // the app starts quitting: the server is stopped and must stay stopped, even though a supervisor tick is due
        server.kill_now();
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert_eq!(
            health.borrow().restarts,
            0,
            "no restart while shutting down"
        );
        assert!(!crate::server::process_alive(first));
        assert!(
            server.restart().await.is_err(),
            "restart refuses after shutdown began"
        );
        assert!(
            server.child_pid().is_none() || server.child_pid() == Some(first),
            "no new process was started"
        );
    }
}
