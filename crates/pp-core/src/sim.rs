//! Deterministic in-memory world for scenario tests: a hosted-room twin, a board twin, a clock,
//! and a memory persister. FICTIONAL local fixtures — never evidence of live behaviour.
use crate::model::*;
use crate::ports::*;
use pp_contracts::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct TestClock(Arc<AtomicI64>, Arc<AtomicI64>);
impl Default for TestClock {
    fn default() -> Self {
        Self::new()
    }
}
impl TestClock {
    pub fn new() -> Self {
        Self(
            Arc::new(AtomicI64::new(1_700_000_000_000)),
            Arc::new(AtomicI64::new(0)),
        )
    }
    pub fn advance_secs(&self, s: i64) {
        self.0.fetch_add(s * 1000, Ordering::SeqCst);
    }
    pub fn now_secs_peek(&self) -> f64 {
        self.0.load(Ordering::SeqCst) as f64 / 1000.0
    }
}
impl Clock for TestClock {
    fn now_ms(&self) -> i64 {
        self.0.fetch_add(1, Ordering::SeqCst)
    }
    fn uuid(&self) -> String {
        format!(
            "11111111-1111-4111-8111-{:012}",
            self.1.fetch_add(1, Ordering::SeqCst) + 1
        )
    }
}

#[derive(Clone, Default)]
pub struct MemPersist(pub Arc<Mutex<Option<String>>>, pub Arc<Mutex<bool>>);
impl MemPersist {
    pub fn fail_saves(&self, fail: bool) {
        *self.1.lock().unwrap() = fail;
    }
    pub fn last(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
}
impl Persist for MemPersist {
    fn save(&mut self, json: &str) -> Result<(), String> {
        if *self.1.lock().unwrap() {
            return Err("storage write failed".into());
        }
        *self.0.lock().unwrap() = Some(json.to_string());
        Ok(())
    }
}

pub struct RoomState {
    pub room_id: String,
    pub events: Vec<RoomEvent>,
    pub driver: DriverStatus,
    pub page_size: usize,
    pub allow_live_sends: bool,
    pub send_count: usize,
    /// Append the event but report an uncertain reply (lost reply).
    pub lose_reply_next: bool,
    pub fail_reads: bool,
    pub fail_status: bool,
    /// Number of status reads so far, and the (1-based) read that fails once: a read that works for the observer and times out inside the decision.
    pub status_reads: usize,
    pub fail_status_on_read: Option<usize>,
    pub reads: usize,
    pub stop_calls: usize,
    pub retry_calls: Vec<String>,
    pub fail_retry: bool,
    pub authority: RoomAuthority,
}

#[derive(Clone)]
pub struct FakeRoom(pub Arc<Mutex<RoomState>>);

impl FakeRoom {
    pub fn new(room_id: &str) -> Self {
        Self(Arc::new(Mutex::new(RoomState {
            room_id: room_id.into(),
            events: vec![],
            driver: DriverStatus::default(),
            page_size: 100,
            allow_live_sends: true,
            send_count: 0,
            lose_reply_next: false,
            fail_reads: false,
            fail_status: false,
            status_reads: 0,
            fail_status_on_read: None,
            reads: 0,
            stop_calls: 0,
            retry_calls: vec![],
            fail_retry: false,
            authority: RoomAuthority {
                gateway_id: "gw-1".into(),
                epoch: 1,
            },
        })))
    }

    fn push(
        s: &mut RoomState,
        kind: &str,
        id: &str,
        actor: (&str, &str),
        payload: Value,
    ) -> RoomEvent {
        let seq = s.events.last().map_or(0, |e| e.seq) + 1;
        let e = RoomEvent {
            room_id: s.room_id.clone(),
            seq,
            event_id: id.into(),
            kind: kind.into(),
            actor: RoomActor {
                kind: actor.0.into(),
                id: actor.1.into(),
            },
            authority_epoch: Some(s.authority.epoch),
            payload: payload.as_object().cloned().unwrap_or_default(),
            created_at: seq as f64,
        };
        s.events.push(e.clone());
        e
    }

    /// A genuine human message; the native driver starts working on it.
    pub fn human(&self, text: &str) -> RoomEvent {
        let mut s = self.0.lock().unwrap();
        let id = format!("h{}", s.events.len() + 1);
        s.driver.working = true;
        Self::push(
            &mut s,
            "message.user",
            &id,
            ("user", "desktop"),
            json!({ "text": text }),
        )
    }

    /// A human message whose payload has NO text field.
    pub fn human_textless(&self) -> RoomEvent {
        let mut s = self.0.lock().unwrap();
        let id = format!("h{}", s.events.len() + 1);
        s.driver.working = true;
        Self::push(
            &mut s,
            "message.user",
            &id,
            ("user", "desktop"),
            json!({ "thread_id": "t" }),
        )
    }

    /// Finish the episode rooted at the latest message.user: contributions, settles, then terminal.
    pub fn settle(&self, status: &str, contributions: &[(&str, &str)]) {
        let mut s = self.0.lock().unwrap();
        let root = s
            .events
            .iter()
            .rev()
            .find(|e| e.kind == "message.user")
            .map(|e| e.event_id.clone())
            .unwrap_or_default();
        for (member, text) in contributions {
            let id = format!("m{}", s.events.len() + 1);
            Self::push(
                &mut s,
                "message.member",
                &id,
                ("member", member),
                json!({ "text": text, "discussion_event_id": root, "member_id": member }),
            );
            let tid = format!("ts{}", s.events.len() + 1);
            Self::push(
                &mut s,
                "turn.settled",
                &tid,
                ("system", "driver"),
                json!({ "message_event_id": id }),
            );
        }
        let aid = format!("act{}", s.events.len() + 1);
        Self::push(
            &mut s,
            "room.activity",
            &aid,
            ("system", "driver"),
            json!({ "status": status, "discussion_event_id": root }),
        );
        s.driver.working = false;
    }

    /// A member's turn failed in the round rooted at the latest message.user, at `at_secs` (as Hermes writes it: with the discussion id).
    pub fn fail_turn_in_round(&self, member: &str, error: &str, at_secs: f64) {
        let mut s = self.0.lock().unwrap();
        let root = s
            .events
            .iter()
            .rev()
            .find(|e| e.kind == "message.user")
            .map(|e| e.event_id.clone())
            .unwrap_or_default();
        let id = format!("tf{}", s.events.len() + 1);
        Self::push(
            &mut s,
            "turn.failed",
            &id,
            ("system", "driver"),
            json!({ "member_id": member, "error": error, "discussion_event_id": root }),
        );
        if let Some(e) = s.events.last_mut() {
            e.created_at = at_secs;
        }
    }

    /// A member's model call failed (`turn.failed` with an error text).
    pub fn fail_turn(&self, member: &str, error: &str) {
        let mut s = self.0.lock().unwrap();
        let id = format!("tf{}", s.events.len() + 1);
        Self::push(
            &mut s,
            "turn.failed",
            &id,
            ("system", "driver"),
            json!({ "member_id": member, "error": error }),
        );
    }

    /// A member's turn worked (`turn.settled` that names the member).
    /// Hermes sets a member's turn aside (`turn.deferred`) and lists it as a `retry` action waiting for the owner.
    pub fn defer_turn(&self, member: &str, task_id: &str) {
        let mut s = self.0.lock().unwrap();
        let id = format!("td{}", s.events.len() + 1);
        Self::push(
            &mut s,
            "turn.deferred",
            &id,
            ("system", "driver"),
            json!({ "member_id": member, "task_id": task_id, "reason": "member_unavailable", "round_index": 0 }),
        );
        s.driver
            .pending_actions
            .push(json!({ "kind": "retry", "member_id": member, "task_id": task_id }));
    }

    pub fn settle_turn(&self, member: &str) {
        let mut s = self.0.lock().unwrap();
        let id = format!("tm{}", s.events.len() + 1);
        Self::push(
            &mut s,
            "turn.settled",
            &id,
            ("system", "driver"),
            json!({ "member_id": member }),
        );
    }

    /// Chair posts a done token (committed) in the episode rooted at the latest message.user.
    pub fn chair_declares(&self, chair: &str, goal_id: &str) {
        self.settle(
            "settled",
            &[(chair, &format!("All good.\n{}", format_done_token(goal_id)))],
        );
    }

    pub fn external_stop(&self) {
        let mut s = self.0.lock().unwrap();
        let id = format!("stop{}", s.events.len() + 1);
        Self::push(
            &mut s,
            "room.stop_requested",
            &id,
            ("user", "desktop"),
            json!({}),
        );
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut RoomState) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }
    pub fn send_count(&self) -> usize {
        self.0.lock().unwrap().send_count
    }
    pub fn events(&self) -> Vec<RoomEvent> {
        self.0.lock().unwrap().events.clone()
    }
}

impl RoomPort for FakeRoom {
    fn sends_enabled(&self) -> bool {
        self.0.lock().unwrap().allow_live_sends
    }

    async fn read_room_after(&self, cursor: i64, limit: u32) -> Result<LogPage, PortError> {
        let mut s = self.0.lock().unwrap();
        s.reads += 1;
        if s.fail_reads {
            return Err(PortError("room read failed (fixture)".into()));
        }
        let take = s.page_size.min(limit as usize).max(1);
        let after: Vec<RoomEvent> = s
            .events
            .iter()
            .filter(|e| e.seq > cursor)
            .cloned()
            .collect();
        let page: Vec<RoomEvent> = after.iter().take(take).cloned().collect();
        let latest = s.events.last().map_or(0, |e| e.seq);
        let new_cursor = page.last().map_or(cursor, |e| e.seq);
        Ok(LogPage {
            has_more: after.len() > page.len(),
            cursor: new_cursor,
            latest_seq: latest,
            events: page,
            authority: Some(s.authority.clone()),
        })
    }

    async fn read_room_status(&self) -> Result<RoomStatus, PortError> {
        let mut s = self.0.lock().unwrap();
        s.status_reads += 1;
        if s.fail_status || s.fail_status_on_read == Some(s.status_reads) {
            return Err(PortError("state read failed (fixture)".into()));
        }
        Ok(RoomStatus {
            room: Room {
                room_id: s.room_id.clone(),
                name: "fixture".into(),
                members: vec![],
                authority_gateway_id: s.authority.gateway_id.clone(),
                authority_epoch: s.authority.epoch,
                revision: 1,
                created_at: 0.0,
                updated_at: 0.0,
                disbanded_at: None,
                latest_seq: s.events.last().map(|e| e.seq),
            },
            driver_status: Some(s.driver.clone()),
        })
    }

    async fn append_root(&self, intent: &RootIntent) -> Result<SendAck, SendError> {
        let mut s = self.0.lock().unwrap();
        if !s.allow_live_sends {
            return Err(SendError::Disabled); // refused before any "RPC"
        }
        s.send_count += 1;
        let id = predict_native_user_event_id(&intent.client_event_id).unwrap();
        // idempotent on the client id, like the native server namespace
        let ev = match s.events.iter().find(|e| e.event_id == id) {
            Some(e) => e.clone(),
            None => {
                s.driver.working = true;
                Self::push(
                    &mut s,
                    "message.user",
                    &id,
                    ("user", "desktop"),
                    json!({ "text": intent.text, "thread_id": intent.thread_id }),
                )
            }
        };
        if std::mem::take(&mut s.lose_reply_next) {
            return Err(SendError::Uncertain("reply lost (fixture)".into()));
        }
        Ok(SendAck {
            event_id: ev.event_id,
            seq: ev.seq,
        })
    }

    async fn append_user(&self, client_event_id: &str, text: &str) -> Result<SendAck, SendError> {
        let mut s = self.0.lock().unwrap();
        if !s.allow_live_sends {
            return Err(SendError::Disabled);
        }
        s.send_count += 1;
        let id = predict_native_user_event_id(client_event_id).unwrap();
        let ev = match s.events.iter().find(|e| e.event_id == id) {
            Some(e) => e.clone(),
            None => {
                s.driver.working = true;
                Self::push(
                    &mut s,
                    "message.user",
                    &id,
                    ("user", "desktop"),
                    json!({ "text": text, "thread_id": client_event_id }),
                )
            }
        };
        if std::mem::take(&mut s.lose_reply_next) {
            return Err(SendError::Uncertain("reply lost (fixture)".into()));
        }
        Ok(SendAck {
            event_id: ev.event_id,
            seq: ev.seq,
        })
    }

    async fn retry_task(&self, task_id: &str) -> Result<(), PortError> {
        let mut s = self.0.lock().unwrap();
        if !s.allow_live_sends {
            return Err(PortError("sends are not enabled for this room".into()));
        }
        if s.fail_retry {
            return Err(PortError("retry refused (fixture)".into()));
        }
        s.retry_calls.push(task_id.into());
        s.driver
            .pending_actions
            .retain(|a| a.get("task_id").and_then(|v| v.as_str()) != Some(task_id));
        Ok(())
    }

    async fn stop_discussion(&self, _cancel_id: &str) -> Result<i64, PortError> {
        let mut s = self.0.lock().unwrap();
        s.stop_calls += 1;
        let id = format!("stop{}", s.events.len() + 1);
        Self::push(
            &mut s,
            "room.stop_requested",
            &id,
            ("user", "desktop"),
            json!({}),
        );
        s.driver.working = false;
        Ok(0)
    }
}

#[derive(Default)]
pub struct BoardState {
    pub events: Vec<BoardEventRow>,
    pub tasks: std::collections::HashMap<String, BoardTaskRow>,
    pub fail: bool,
    pub tail_calls: usize,
    next_id: i64,
}

#[derive(Clone, Default)]
pub struct FakeBoard(pub Arc<Mutex<BoardState>>);

impl FakeBoard {
    pub fn add_task(&self, id: &str, board: &str, body: &str, status: &str) {
        self.0.lock().unwrap().tasks.insert(
            id.into(),
            BoardTaskRow {
                id: id.into(),
                board: board.into(),
                title: format!("task {id}"),
                body: body.into(),
                status: status.into(),
                assignee: None,
                result: None,
                created_at: 1.0,
                diagnostics: vec![],
                last_activity_at: 0.0,
            },
        );
    }
    pub fn add_event(&self, task: &str, kind: &str, run: Option<i64>) -> i64 {
        let mut s = self.0.lock().unwrap();
        s.next_id += 1;
        let id = s.next_id;
        s.events.push(BoardEventRow {
            id,
            task_id: task.into(),
            run_id: run,
            kind: kind.into(),
            payload: None,
            created_at: 1.0,
        });
        id
    }
    pub fn task_body(&self, id: &str) -> Option<String> {
        self.0.lock().unwrap().tasks.get(id).map(|t| t.body.clone())
    }
    pub fn set_fail(&self, f: bool) {
        self.0.lock().unwrap().fail = f;
    }
    /// Give a card one Hermes diagnostic (what `task.diagnostics` carries) and an assignee.
    pub fn set_diagnostic(
        &self,
        id: &str,
        kind: &str,
        severity: &str,
        title: &str,
        age_seconds: i64,
    ) {
        if let Some(t) = self.0.lock().unwrap().tasks.get_mut(id) {
            t.assignee = Some("atelier".into());
            t.diagnostics = vec![pp_contracts::TaskDiagnostic {
                kind: kind.into(),
                severity: severity.into(),
                title: title.into(),
                age_seconds,
            }];
        }
    }
    pub fn clear_diagnostics(&self, id: &str) {
        if let Some(t) = self.0.lock().unwrap().tasks.get_mut(id) {
            t.diagnostics.clear();
        }
    }
    pub fn set_status(&self, id: &str, status: &str) {
        if let Some(t) = self.0.lock().unwrap().tasks.get_mut(id) {
            t.status = status.into();
        }
    }
}

pub fn link_body(goal: &str, room: &str, board: &str) -> String {
    crate::root::link_line(goal, room, board)
}

impl BoardPort for FakeBoard {
    async fn tail_after(&self, cursor: i64, limit: u32) -> Result<Vec<BoardEventRow>, PortError> {
        let mut s = self.0.lock().unwrap();
        s.tail_calls += 1;
        if s.fail {
            return Err(PortError("board reader unavailable (fixture)".into()));
        }
        Ok(s.events
            .iter()
            .filter(|e| e.id > cursor)
            .take(limit as usize)
            .cloned()
            .collect())
    }
    async fn read_task(&self, id: &str) -> Result<Option<BoardTaskRow>, PortError> {
        let s = self.0.lock().unwrap();
        if s.fail {
            return Err(PortError("board reader unavailable (fixture)".into()));
        }
        Ok(s.tasks.get(id).cloned())
    }
    async fn last_wake_event(&self, id: &str) -> Result<Option<BoardEventRow>, PortError> {
        let s = self.0.lock().unwrap();
        if s.fail {
            return Err(PortError("board reader unavailable (fixture)".into()));
        }
        Ok(s.events
            .iter()
            .rfind(|e| e.task_id == id && crate::model::is_wake_kind(&e.kind))
            .cloned())
    }
}
