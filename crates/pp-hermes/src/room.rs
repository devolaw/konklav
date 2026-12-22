//! `RoomPort` over a live Hermes gateway: groups.log / groups.state / groups.send / groups.stop.
use crate::rpc::RpcClient;
use pp_contracts::{LogPage, RoomStatus};
use pp_core::model::RootIntent;
use pp_core::ports::{PortError, RoomPort, SendAck, SendError};
use serde_json::{json, Value};
use std::time::Duration;

/// Per-read deadline (the plugin's 10 s).
const READ_T: Duration = Duration::from_millis(pp_core::observer::READ_DEADLINE_MS);
const SEND_T: Duration = Duration::from_secs(30);

pub struct HostedRoomPort {
    client: RpcClient,
    room_id: String,
    /// Live automated sends. `false` => `append_root` refuses BEFORE any RPC.
    allow_live_sends: bool,
}

impl HostedRoomPort {
    pub fn new(client: RpcClient, room_id: &str, allow_live_sends: bool) -> Self {
        Self {
            client,
            room_id: room_id.into(),
            allow_live_sends,
        }
    }
}

fn pe(e: impl std::fmt::Display) -> PortError {
    PortError(e.to_string())
}

impl RoomPort for HostedRoomPort {
    fn sends_enabled(&self) -> bool {
        self.allow_live_sends
    }

    async fn read_room_after(&self, cursor: i64, limit: u32) -> Result<LogPage, PortError> {
        let v = self
            .client
            .call(
                "groups.log",
                json!({"room_id": self.room_id, "since_seq": cursor, "limit": limit}),
                READ_T,
            )
            .await
            .map_err(pe)?;
        serde_json::from_value(v).map_err(pe)
    }

    async fn read_room_status(&self) -> Result<RoomStatus, PortError> {
        let v = self
            .client
            .call("groups.state", json!({"room_id": self.room_id}), READ_T)
            .await
            .map_err(pe)?;
        serde_json::from_value(v).map_err(pe)
    }

    async fn append_root(&self, intent: &RootIntent) -> Result<SendAck, SendError> {
        if !self.allow_live_sends {
            return Err(SendError::Disabled);
        }
        // payload is EXACTLY {text, thread_id}; the client event id is the idempotent retry key.
        let params = json!({
            "room_id": self.room_id,
            "event_id": intent.client_event_id,
            "payload": {"text": intent.text, "thread_id": intent.thread_id},
        });
        let v: Value = self
            .client
            .call("groups.send", params, SEND_T)
            .await
            .map_err(|e| SendError::Uncertain(e.to_string()))?;
        // `accepted` / `driver_started` are constant envelope fields — never proof of execution.
        let ev = v
            .get("event")
            .ok_or_else(|| SendError::Uncertain("reply without event".into()))?;
        let event_id = ev
            .get("event_id")
            .and_then(Value::as_str)
            .ok_or_else(|| SendError::Uncertain("reply without event_id".into()))?;
        let seq = ev
            .get("seq")
            .and_then(Value::as_i64)
            .ok_or_else(|| SendError::Uncertain("reply without seq".into()))?;
        Ok(SendAck {
            event_id: event_id.into(),
            seq,
        })
    }

    async fn append_user(&self, client_event_id: &str, text: &str) -> Result<SendAck, SendError> {
        if !self.allow_live_sends {
            return Err(SendError::Disabled);
        }
        let params = json!({
            "room_id": self.room_id,
            "event_id": client_event_id,
            "payload": {"text": text, "thread_id": client_event_id},
        });
        let v: Value = self
            .client
            .call("groups.send", params, SEND_T)
            .await
            .map_err(|e| SendError::Uncertain(e.to_string()))?;
        let ev = v
            .get("event")
            .ok_or_else(|| SendError::Uncertain("reply without event".into()))?;
        let event_id = ev
            .get("event_id")
            .and_then(Value::as_str)
            .ok_or_else(|| SendError::Uncertain("reply without event_id".into()))?;
        let seq = ev
            .get("seq")
            .and_then(Value::as_i64)
            .ok_or_else(|| SendError::Uncertain("reply without seq".into()))?;
        Ok(SendAck {
            event_id: event_id.into(),
            seq,
        })
    }

    async fn retry_task(&self, task_id: &str) -> Result<(), PortError> {
        if !self.allow_live_sends {
            return Err(PortError("sends are not enabled for this room".into()));
        }
        self.client
            .call(
                "groups.retry",
                json!({"room_id": self.room_id, "task_id": task_id}),
                SEND_T,
            )
            .await
            .map_err(pe)?;
        Ok(())
    }

    async fn stop_discussion(&self, cancel_id: &str) -> Result<i64, PortError> {
        let v = self
            .client
            .call(
                "groups.stop",
                json!({"room_id": self.room_id, "cancel_id": cancel_id}),
                READ_T,
            )
            .await
            .map_err(pe)?;
        Ok(v.get("cancelled").and_then(Value::as_i64).unwrap_or(0))
    }
}
