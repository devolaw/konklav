//! IO seams. The daemon implements these over Hermes RPC; tests implement them with fakes.
//! Futures are `Send` so a runner can live inside `tokio::spawn`.
use pp_contracts::{BoardEventRow, BoardTaskRow, LogPage, RoomStatus};
use std::future::Future;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct PortError(pub String);

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SendError {
    /// Refused before any RPC (live sends gated). Nothing was sent.
    #[error("automated sends are disabled")]
    Disabled,
    /// An RPC was attempted; the reply is uncertain.
    #[error("send uncertain: {0}")]
    Uncertain(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SendAck {
    pub event_id: String,
    pub seq: i64,
}

pub trait RoomPort: Send + Sync {
    /// Whether automated sends are currently permitted (single source of truth for the gate).
    fn sends_enabled(&self) -> bool;
    fn read_room_after(
        &self,
        cursor: i64,
        limit: u32,
    ) -> impl Future<Output = Result<LogPage, PortError>> + Send;
    fn read_room_status(&self) -> impl Future<Output = Result<RoomStatus, PortError>> + Send;
    /// Must refuse with `SendError::Disabled` BEFORE any network call while the gate is closed.
    fn append_root(
        &self,
        intent: &crate::model::RootIntent,
    ) -> impl Future<Output = Result<SendAck, SendError>> + Send;
    fn stop_discussion(
        &self,
        cancel_id: &str,
    ) -> impl Future<Output = Result<i64, PortError>> + Send;
    /// Ask Hermes to re-run one deferred / indeterminate member turn (`groups.retry`) — an explicit owner action. Same gate as sends.
    fn retry_task(&self, task_id: &str) -> impl Future<Output = Result<(), PortError>> + Send;
    /// Ordinary human participation (compose door): one `groups.send` with payload exactly
    /// `{text, thread_id}`; `client_event_id` is the idempotent retry key. Same gate as `append_root`.
    fn append_user(
        &self,
        client_event_id: &str,
        text: &str,
    ) -> impl Future<Output = Result<SendAck, SendError>> + Send;
}

pub trait BoardPort: Send + Sync {
    /// False when no board is selected yet: the runner then behaves as if there were no board.
    fn configured(&self) -> bool {
        true
    }
    /// Arm selects the board slug the goal's cards live on (no-op for fixed-board ports).
    fn select_board(&self, _slug: &str) {}
    fn tail_after(
        &self,
        cursor: i64,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<BoardEventRow>, PortError>> + Send;
    /// `Ok(None)` = confirmed missing; transport failures are `Err`.
    fn read_task(
        &self,
        id: &str,
    ) -> impl Future<Output = Result<Option<BoardTaskRow>, PortError>> + Send;
    /// The card's most recent result-bearing event (completed/blocked/…), used when the owner adopts a card
    /// that already finished. `Ok(None)` = none, or this port cannot tell.
    fn last_wake_event(
        &self,
        _id: &str,
    ) -> impl Future<Output = Result<Option<BoardEventRow>, PortError>> + Send {
        async { Ok(None) }
    }
}

/// Durable state sink. A failed save marks the runner `save_uncertain` (callers must hold sends).
pub trait Persist: Send {
    fn save(&mut self, json: &str) -> Result<(), String>;
}

pub struct NullPersist;
impl Persist for NullPersist {
    fn save(&mut self, _json: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Placeholder board type for runners without a board.
pub struct NoBoard;
impl BoardPort for NoBoard {
    async fn tail_after(&self, _: i64, _: u32) -> Result<Vec<BoardEventRow>, PortError> {
        Err(PortError("no board configured".into()))
    }
    async fn read_task(&self, _: &str) -> Result<Option<BoardTaskRow>, PortError> {
        Err(PortError("no board configured".into()))
    }
}
