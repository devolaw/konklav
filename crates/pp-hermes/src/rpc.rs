use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::Duration,
};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("websocket: {0}")]
    Ws(String),
    #[error("connection closed")]
    Closed,
    #[error("timed out after {0:?}")]
    Timeout(Duration),
    #[error("rpc error {code}: {message}")]
    Remote { code: i64, message: String },
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>>;

struct Conn {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    open: Arc<AtomicBool>,
}

/// JSON-RPC 2.0 client over the Hermes gateway websocket. Cheap to clone; all clones share one connection that
/// [`RpcClient::reconnect`] can replace in place (callers keep their handle).
#[derive(Clone)]
pub struct RpcClient {
    conn: Arc<RwLock<Conn>>,
    next_id: Arc<AtomicU64>,
    events: broadcast::Sender<Value>,
}

async fn open_conn(url: &str, events: &broadcast::Sender<Value>) -> Result<Conn, RpcError> {
    let (ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|e| RpcError::Ws(e.to_string()))?;
    let (mut sink, mut stream) = ws.split();
    let (out, mut out_rx) = mpsc::unbounded_channel::<String>();
    let pending: Pending = Default::default();
    let open = Arc::new(AtomicBool::new(true));

    let open_w = open.clone();
    tokio::spawn(async move {
        while let Some(s) = out_rx.recv().await {
            if sink.send(Message::text(s)).await.is_err() {
                open_w.store(false, Ordering::SeqCst);
                break;
            }
        }
    });

    let (p2, ev2, open_r) = (pending.clone(), events.clone(), open.clone());
    tokio::spawn(async move {
        while let Some(Ok(msg)) = stream.next().await {
            let Message::Text(t) = msg else { continue };
            // frames are newline-delimited JSON; tolerate several per message
            for line in t.lines().filter(|l| !l.trim().is_empty()) {
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                if let Some(id) = v.get("id").and_then(Value::as_u64) {
                    if v.get("method").is_none() {
                        if let Some(tx) = p2.lock().unwrap().remove(&id) {
                            let r = match v.get("error") {
                                Some(e) => Err(RpcError::Remote {
                                    code: e.get("code").and_then(Value::as_i64).unwrap_or(0),
                                    message: e
                                        .get("message")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string(),
                                }),
                                None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                            };
                            let _ = tx.send(r);
                        }
                        continue;
                    }
                }
                let _ = ev2.send(v);
            }
        }
        // connection gone: fail everything outstanding
        open_r.store(false, Ordering::SeqCst);
        for (_, tx) in p2.lock().unwrap().drain() {
            let _ = tx.send(Err(RpcError::Closed));
        }
    });
    Ok(Conn { out, pending, open })
}

impl RpcClient {
    /// `url` like `ws://127.0.0.1:PORT/api/ws?token=...`
    pub async fn connect(url: &str) -> Result<Self, RpcError> {
        let (events, _) = broadcast::channel(1024);
        let conn = open_conn(url, &events).await?;
        Ok(Self {
            conn: Arc::new(RwLock::new(conn)),
            next_id: Arc::new(AtomicU64::new(1)),
            events,
        })
    }

    /// False once the websocket has closed (server died, network gone). Calls then fail fast with `Closed`.
    pub fn is_open(&self) -> bool {
        self.conn.read().unwrap().open.load(Ordering::SeqCst)
    }

    /// Replace the websocket in place. Requests in flight on the old one were already failed with `Closed`.
    pub async fn reconnect(&self, url: &str) -> Result<(), RpcError> {
        let fresh = open_conn(url, &self.events).await?;
        let old = std::mem::replace(&mut *self.conn.write().unwrap(), fresh);
        old.open.store(false, Ordering::SeqCst);
        for (_, tx) in old.pending.lock().unwrap().drain() {
            let _ = tx.send(Err(RpcError::Closed));
        }
        Ok(())
    }

    /// Server-initiated frames (events, notifications).
    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.events.subscribe()
    }

    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        let (out, pending, open) = {
            let c = self.conn.read().unwrap();
            (c.out.clone(), c.pending.clone(), c.open.clone())
        };
        if !open.load(Ordering::SeqCst) {
            return Err(RpcError::Closed);
        }
        pending.lock().unwrap().insert(id, tx);
        let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        if out.send(frame.to_string()).is_err() {
            pending.lock().unwrap().remove(&id);
            return Err(RpcError::Closed);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(RpcError::Closed),
            Err(_) => {
                pending.lock().unwrap().remove(&id);
                Err(RpcError::Timeout(timeout))
            }
        }
    }
}
