use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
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

/// JSON-RPC 2.0 client over the Hermes gateway websocket. Cheap to clone.
#[derive(Clone)]
pub struct RpcClient {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    next_id: Arc<AtomicU64>,
    events: broadcast::Sender<Value>,
}

impl RpcClient {
    /// `url` like `ws://127.0.0.1:PORT/api/ws?token=...`
    pub async fn connect(url: &str) -> Result<Self, RpcError> {
        let (ws, _) = tokio_tungstenite::connect_async(url)
            .await
            .map_err(|e| RpcError::Ws(e.to_string()))?;
        let (mut sink, mut stream) = ws.split();
        let (out, mut out_rx) = mpsc::unbounded_channel::<String>();
        let pending: Pending = Default::default();
        let (events, _) = broadcast::channel(1024);

        tokio::spawn(async move {
            while let Some(s) = out_rx.recv().await {
                if sink.send(Message::text(s)).await.is_err() {
                    break;
                }
            }
        });

        let p2 = pending.clone();
        let ev2 = events.clone();
        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                let Message::Text(t) = msg else { continue };
                // frames are newline-delimited JSON; tolerate several per message
                for line in t.lines().filter(|l| !l.trim().is_empty()) {
                    let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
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
            for (_, tx) in p2.lock().unwrap().drain() {
                let _ = tx.send(Err(RpcError::Closed));
            }
        });

        Ok(Self { out, pending, next_id: Arc::new(AtomicU64::new(1)), events })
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
        self.pending.lock().unwrap().insert(id, tx);
        let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        if self.out.send(frame.to_string()).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return Err(RpcError::Closed);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(RpcError::Closed),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(RpcError::Timeout(timeout))
            }
        }
    }
}
