//! Orchestration of one binding: read sources through ports, drive the pure `Engine`, persist.
//! Every operation takes `&mut self`, so operations on a binding are strictly serialized.
use crate::engine::*;
use crate::model::*;
use crate::ports::*;
use pp_contracts::{BoardEventRow, RoomEvent};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct TickResult {
    pub appended: Option<RootIntent>,
    pub hold: Option<HoldReason>,
    pub chair_done: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ComposeOutcome {
    Sent(SendAck),
    /// Refused before any RPC: this room is not allowed to send.
    Disabled,
    /// An RPC was attempted and the reply is uncertain; retry with the SAME client id is idempotent.
    Uncertain(String),
    Rejected(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopNative {
    Confirmed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardCatch {
    NoBoard,
    Complete,
    /// Page budget exhausted or a read failed: no decision on a partial board view.
    Incomplete,
}

const BOARD_PAGE: u32 = 200;
const BOARD_PAGES: usize = 50;
const ROOM_PAGE: u32 = 100;
const TAIL_PAGES: usize = 1000;

pub struct Runner<C: Clock, R: RoomPort, B: BoardPort, P: Persist> {
    pub engine: Engine<C>,
    binding: Binding,
    room: R,
    board: Option<B>,
    persist: P,
    save_uncertain: bool,
    /// Soft cap on continuation rounds per goal (None = unlimited).
    round_limit: Option<u32>,
}

impl<C: Clock, R: RoomPort, B: BoardPort, P: Persist> Runner<C, R, B, P> {
    pub fn new(engine: Engine<C>, binding: Binding, room: R, board: Option<B>, persist: P) -> Self {
        Self { engine, binding, room, board, persist, save_uncertain: false, round_limit: None }
    }

    pub fn set_round_limit(&mut self, limit: Option<u32>) {
        self.round_limit = limit;
    }

    /// (rounds used for the current goal, cap including owner grants). Cap None = unlimited.
    pub fn rounds(&self) -> (usize, Option<u32>) {
        let used = self.engine.rounds_used(&self.binding);
        let granted = self.record().and_then(|r| r.rounds_granted).unwrap_or(0);
        (used, self.round_limit.map(|l| l.saturating_add(granted)))
    }

    pub fn grant_rounds(&mut self, n: u32) {
        let b = self.binding.clone();
        self.engine.grant_rounds(&b, n);
        self.save();
    }

    pub fn binding(&self) -> &Binding {
        &self.binding
    }

    pub fn save_uncertain(&self) -> bool {
        self.save_uncertain
    }

    pub fn record(&self) -> Option<&BridgeRecord> {
        self.engine.record(&self.binding)
    }

    pub fn room(&self) -> &R {
        &self.room
    }

    pub fn into_engine(self) -> Engine<C> {
        self.engine
    }

    /// Persist now (also used by the observer after it updates its checkpoint).
    pub fn persist_now(&mut self) {
        self.save();
    }

    fn save(&mut self) {
        let json = self.engine.store.to_json();
        match self.persist.save(&json) {
            Ok(()) => self.save_uncertain = false,
            Err(_) => self.save_uncertain = true,
        }
    }

    // ── reads ──

    /// After a restart the event cache is empty although the cursor is not: rebuild it from the
    /// post-arm log so done-evaluation, terminal matching and the "human awaiting an episode"
    /// check see the same view they saw before the restart.
    async fn ensure_window(&mut self) {
        let b = self.binding.clone();
        let Some(rec) = self.engine.record(&b) else { return };
        if !self.engine.window_is_empty(&b) || rec.room_cursor == 0 {
            return;
        }
        let from = rec.arming_boundary_seq;
        if let Some(l) = self.read_tail(from).await {
            self.engine.hydrate_window(&b, &l.events);
        }
    }

    pub async fn catch_up(&mut self) -> Option<CatchUpResult> {
        let b = self.binding.clone();
        self.ensure_window().await;
        let mut acc = self.engine.catchup_acc(&b)?;
        while acc.wants_more() {
            let page = match self.room.read_room_after(acc.cursor(), ROOM_PAGE).await {
                Ok(p) => p,
                Err(e) => {
                    self.engine.note_catchup_error(&b, &e.to_string());
                    self.save();
                    return None;
                }
            };
            if let Err(e) = acc.push(&page) {
                self.engine.note_catchup_error(&b, &e.to_string());
                self.save();
                return None;
            }
        }
        let r = self.engine.apply_catchup(&b, acc.finish());
        self.save();
        r
    }

    /// Page the room log from `from` to the tail (for the Arm re-read). `complete` is false when
    /// a guard or a stalled source stopped paging before the tail.
    pub async fn read_tail(&self, from: i64) -> Option<LaterLog> {
        let mut cursor = from;
        let mut events: Vec<RoomEvent> = vec![];
        for _ in 0..TAIL_PAGES {
            let page = self.room.read_room_after(cursor, ROOM_PAGE).await.ok()?;
            let advanced = !page.events.is_empty();
            events.extend(page.events.iter().cloned());
            if advanced {
                cursor = page.cursor;
            }
            if !page.has_more {
                return Some(LaterLog { events, complete: true });
            }
            if !advanced {
                return Some(LaterLog { events, complete: false });
            }
        }
        Some(LaterLog { events, complete: false })
    }

    /// Current state of every enrolled card (None = unreadable or missing). Read-only.
    pub async fn linked_tasks(&self) -> Vec<(String, Option<pp_contracts::BoardTaskRow>)> {
        let Some(rec) = self.record() else { return vec![] };
        let ids = rec.enrolled_task_ids.clone();
        let mut out = vec![];
        if !self.board_on() {
            return out;
        }
        for id in ids {
            let t = self.board.as_ref().unwrap().read_task(&id).await.ok().flatten();
            out.push((id, t));
        }
        out
    }

    /// The most recent genuine human `message.user` (bridge-issued roots excluded by recorded id).
    pub async fn latest_human_event(&self) -> Option<RoomEvent> {
        let issued: Vec<String> = self.record().map(|r| r.issued_native_event_ids.clone()).unwrap_or_default();
        let tail = self.read_tail(0).await?;
        if !tail.complete {
            return None;
        }
        tail.events.into_iter().rfind(|e| e.kind == "message.user" && !issued.contains(&e.event_id))
    }

    fn board_on(&self) -> bool {
        self.board.as_ref().is_some_and(|b| b.configured())
    }

    async fn board_tail_max(&self) -> Option<i64> {
        let board = self.board.as_ref()?;
        let mut cursor = 0;
        for _ in 0..BOARD_PAGES {
            let page = board.tail_after(cursor, BOARD_PAGE).await.ok()?;
            if let Some(max) = page.iter().map(|e| e.id).max() {
                cursor = cursor.max(max);
            }
            if (page.len() as u32) < BOARD_PAGE {
                return Some(cursor);
            }
        }
        None // could not reach the tail within the page budget
    }

    pub async fn catch_up_board(&mut self) -> BoardCatch {
        let b = self.binding.clone();
        if !self.board_on() {
            return BoardCatch::NoBoard;
        }
        for _ in 0..BOARD_PAGES {
            let Some(rec) = self.engine.record(&b) else { return BoardCatch::Incomplete };
            let cursor = rec.board_cursor;
            let events: Vec<BoardEventRow> = match self.board.as_ref().unwrap().tail_after(cursor, BOARD_PAGE).await {
                Ok(e) => e,
                Err(e) => {
                    self.engine.note_board_error(&b, &e.to_string());
                    return BoardCatch::Incomplete;
                }
            };
            let mut tasks: HashMap<String, TaskLookup> = HashMap::new();
            for id in self.engine.board_tasks_needed(&b, &events) {
                let l = match self.board.as_ref().unwrap().read_task(&id).await {
                    Ok(Some(t)) => TaskLookup::Found(t),
                    Ok(None) => TaskLookup::Missing,
                    Err(_) => TaskLookup::Unavailable,
                };
                tasks.insert(id, l);
            }
            if let Err(e) = self.engine.apply_board_page(&b, &events, &tasks) {
                self.engine.note_board_error(&b, &e);
                return BoardCatch::Incomplete;
            }
            self.save();
            if (events.len() as u32) < BOARD_PAGE {
                return BoardCatch::Complete;
            }
        }
        BoardCatch::Incomplete
    }

    // ── commands ──

    pub async fn arm(&mut self, chair: &str, board_slug: &str, target: Option<RoomEvent>) -> ArmOutcome {
        let b = self.binding.clone();
        if let (Some(bd), false) = (self.board.as_ref(), board_slug.is_empty()) {
            bd.select_board(board_slug);
        }
        let is_new = match self.engine.arm_start(&b, chair, board_slug, target.as_ref()) {
            ArmStart::Refused(o) => {
                self.save();
                return o;
            }
            ArmStart::Proceed { is_new } => is_new,
        };
        if is_new && self.board_on() {
            match self.board_tail_max().await {
                Some(max) => self.engine.arm_anchor_board(&b, max),
                None => {
                    let o = self.engine.arm_hold(&b, HoldReason::CatchingUp, "Board tail unreadable — arming requires a reconciled source view.");
                    self.save();
                    return o;
                }
            }
        }
        let Some(catchup) = self.catch_up().await else {
            let o = self.engine.arm_hold(&b, HoldReason::CatchingUp, "Catch-up read failed — arming requires a reconciled source view.");
            self.save();
            return o;
        };
        let later = match &target {
            Some(t) => match self.read_tail(t.seq).await {
                Some(l) => Some(l),
                None => {
                    let o = self.engine.arm_hold(&b, HoldReason::CatchingUp, "Could not re-read the group log for the selected target — arming requires a reconciled source view.");
                    self.save();
                    return o;
                }
            },
            None => None,
        };
        let o = self.engine.arm_commit(&b, chair, board_slug, target.as_ref(), &catchup, later.as_ref());
        self.save();
        o
    }

    /// Compose door: the human's own message through the native append. Returns the outcome; a
    /// confirmed send is followed by a catch-up so the new human input is ingested at once.
    pub async fn compose(&mut self, client_event_id: &str, text: &str) -> ComposeOutcome {
        if text.trim().is_empty() {
            return ComposeOutcome::Rejected("message is empty".into());
        }
        if text.len() > NATIVE_MAX_USER_TEXT_BYTES {
            return ComposeOutcome::Rejected(format!("message is {} bytes; the native limit is {}", text.len(), NATIVE_MAX_USER_TEXT_BYTES));
        }
        match self.room.append_user(client_event_id, text).await {
            Ok(ack) => {
                let _ = self.catch_up().await;
                ComposeOutcome::Sent(ack)
            }
            Err(SendError::Disabled) => ComposeOutcome::Disabled,
            Err(SendError::Uncertain(m)) => ComposeOutcome::Uncertain(m),
        }
    }

    pub fn pause(&mut self) {
        let b = self.binding.clone();
        self.engine.pause(&b);
        self.save();
    }

    pub async fn stop(&mut self, cancel_id: &str) -> StopNative {
        let b = self.binding.clone();
        self.engine.stop_begin(&b);
        self.save();
        // {cancelled: n} counts considered tasks, never "all workers stopped": confirmation needs read-back.
        let _ = self.room.stop_discussion(cancel_id).await;
        let mut native = StopNative::Unknown;
        if let Ok(st) = self.room.read_room_status().await {
            if st.driver_status.is_some_and(|d| !d.working && !d.blocked) {
                self.engine.stop_confirmed(&b);
                self.save();
                native = StopNative::Confirmed;
            }
        }
        native
    }

    /// One reconcile→decide→append cycle.
    pub async fn tick(&mut self) -> TickResult {
        let b = self.binding.clone();
        let none = |hold| TickResult { appended: None, hold, chair_done: false };
        if self.engine.record(&b).is_none() {
            return none(Some(HoldReason::Disarmed));
        }
        let Some(catchup) = self.catch_up().await else { return none(Some(HoldReason::CatchingUp)) };
        if !catchup.complete {
            if let Some(r) = self.engine.store.record_mut(&b) {
                r.last_error = Some("catching_up: Room log partially reconciled — the tail was not reached; no root until every later human text is captured.".into());
            }
            self.save();
            return none(Some(HoldReason::CatchingUp));
        }
        self.catch_up_board().await;

        // Only read the (more expensive) status/tasks when a decision could actually use them.
        let (armed, stop_hold, enrolled) = match self.engine.record(&b) {
            Some(r) => (r.armed, r.stop_hold, r.enrolled_task_ids.clone()),
            None => return none(Some(HoldReason::Disarmed)),
        };
        let driver = if armed && !stop_hold {
            match self.room.read_room_status().await {
                Ok(st) => st.driver_status.map_or(DriverRead::Unknown, DriverRead::Status),
                Err(_) => DriverRead::Unreadable,
            }
        } else {
            DriverRead::Unknown
        };
        let mut tasks: Vec<(String, Option<pp_contracts::BoardTaskRow>)> = vec![];
        if armed && !stop_hold && !enrolled.is_empty() {
            for id in &enrolled {
                let t = match &self.board {
                    Some(bd) => bd.read_task(id).await.ok().flatten(),
                    None => None,
                };
                tasks.push((id.clone(), t));
            }
        }
        let rounds_left = {
            let (used, cap) = self.rounds();
            cap.map(|c| c.saturating_sub(used as u32))
        };
        let ctx = DecideCtx { catchup: &catchup, driver, tasks: &tasks, rounds_left };
        let decision = self.engine.decide(&b, &ctx);
        self.save();
        match decision {
            Decision::Hold { reason } => none(reason),
            Decision::ChairDone { .. } => TickResult { appended: None, hold: Some(HoldReason::Disarmed), chair_done: true },
            Decision::Send(intent) => {
                let res = match self.room.append_root(&intent).await {
                    Ok(ack) => SendResult::Accepted { native_event_id: ack.event_id, seq: ack.seq },
                    Err(SendError::Disabled) => SendResult::Disabled,
                    Err(SendError::Uncertain(m)) => SendResult::Uncertain(m),
                };
                let accepted = matches!(res, SendResult::Accepted { .. });
                let d = self.engine.resolve_send(&b, &intent, res);
                self.save();
                if accepted {
                    TickResult { appended: Some(intent), hold: None, chair_done: false }
                } else {
                    none(d.hold_reason())
                }
            }
        }
    }
}
