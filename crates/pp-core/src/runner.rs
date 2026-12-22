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

/// A decision Hermes is waiting for before the room can go on (from `driver_status.pending_actions`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct NativePending {
    /// `retry` = a deferred / indeterminate member turn; anything else is shown but not actionable here.
    pub kind: String,
    pub task_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryNative {
    /// Hermes accepted the retry; the turn runs again.
    Retried,
    /// Hermes no longer lists that task as waiting (nothing was sent).
    NotListed,
    /// Sends are not enabled for this room (nothing was sent).
    Disabled,
    Failed(String),
}

pub fn parse_pending(actions: &[serde_json::Value]) -> Vec<NativePending> {
    actions
        .iter()
        .map(|a| NativePending {
            kind: a
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string(),
            task_id: a
                .get("task_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        })
        .collect()
}

pub struct Runner<C: Clock, R: RoomPort, B: BoardPort, P: Persist> {
    pub engine: Engine<C>,
    binding: Binding,
    room: R,
    board: Option<B>,
    persist: P,
    save_uncertain: bool,
    /// Soft cap on continuation rounds per goal (None = unlimited).
    round_limit: Option<u32>,
    /// What Hermes reported as waiting at the last successful room-status read.
    pub(crate) native_pending: Vec<NativePending>,
}

impl<C: Clock, R: RoomPort, B: BoardPort, P: Persist> Runner<C, R, B, P> {
    pub fn new(engine: Engine<C>, binding: Binding, room: R, board: Option<B>, persist: P) -> Self {
        Self {
            engine,
            binding,
            room,
            board,
            persist,
            save_uncertain: false,
            round_limit: None,
            native_pending: vec![],
        }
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

    /// What Hermes is waiting on that still holds the room (turns the owner chose to carry on without are left out).
    pub fn native_pending(&self) -> Vec<NativePending> {
        let ignored = self
            .record()
            .map(|r| r.ignored_native_tasks.clone())
            .unwrap_or_default();
        self.native_pending
            .iter()
            .filter(|p| !ignored.contains(&p.task_id))
            .cloned()
            .collect()
    }

    /// Stalled turns the owner chose to carry on without (still listed by Hermes), for display and undo.
    pub fn native_ignored(&self) -> Vec<String> {
        let ignored = self
            .record()
            .map(|r| r.ignored_native_tasks.clone())
            .unwrap_or_default();
        self.native_pending
            .iter()
            .filter(|p| ignored.contains(&p.task_id))
            .map(|p| p.task_id.clone())
            .collect()
    }

    /// Owner: carry on without stalled turn `task_id` (`on`), or hold for it again (`!on`). Only a turn Hermes itself lists as
    /// waiting can be chosen. Local app state only; nothing is written to Hermes.
    pub fn ignore_native(&mut self, task_id: &str, on: bool) -> bool {
        let task_id = task_id.trim();
        if on
            && !self
                .native_pending
                .iter()
                .any(|p| p.task_id == task_id && p.kind == "retry")
        {
            return false;
        }
        let b = self.binding.clone();
        let ok = self.engine.ignore_native(&b, task_id, on);
        self.save();
        ok
    }

    /// Owner: carry on without linked card `task_id` (`on`) or wait for it again. Local app state only; the card is never touched.
    /// Only a card this goal tracks can be chosen.
    pub fn release_card(&mut self, task_id: &str, on: bool) -> bool {
        let task_id = task_id.trim();
        if !self
            .record()
            .is_some_and(|r| r.enrolled_task_ids.iter().any(|t| t == task_id))
        {
            return false;
        }
        let b = self.binding.clone();
        let ok = self.engine.release_card(&b, task_id, on);
        self.save();
        ok
    }

    /// Stuck linked cards (Hermes diagnostics or long silence) with whether the owner already released each. Pure view over `tasks`.
    pub fn stuck_view(
        &self,
        tasks: &[(String, Option<pp_contracts::BoardTaskRow>)],
    ) -> Vec<(crate::stuck::StuckCard, bool)> {
        self.engine.stuck_view(&self.binding, tasks)
    }

    /// Owner asks Hermes to re-run a stalled member turn. Only a task Hermes itself listed as waiting (kind `retry`) is sent,
    /// and only where sends are enabled for the room.
    pub async fn retry_native(&mut self, task_id: &str) -> RetryNative {
        let task_id = task_id.trim();
        if !self.room.sends_enabled() {
            return RetryNative::Disabled;
        }
        // re-read first: the list may be stale (Hermes or someone else may already have resolved it)
        if let Ok(st) = self.room.read_room_status().await {
            self.native_pending = parse_pending(
                &st.driver_status
                    .map(|d| d.pending_actions)
                    .unwrap_or_default(),
            );
        }
        if !self
            .native_pending
            .iter()
            .any(|p| p.kind == "retry" && p.task_id == task_id)
        {
            return RetryNative::NotListed;
        }
        match self.room.retry_task(task_id).await {
            Ok(()) => {
                self.native_pending.retain(|p| p.task_id != task_id);
                RetryNative::Retried
            }
            Err(e) => RetryNative::Failed(e.0),
        }
    }

    /// Owner adopts card `id` into this goal. READ-ONLY on the board (the card is never edited).
    pub async fn adopt_card(&mut self, id: &str) -> AdoptResult {
        let id = id.trim();
        if !is_card_id(id) {
            return AdoptResult::BadId;
        }
        let b = self.binding.clone();
        if !self.board_on() {
            return AdoptResult::Refused(
                "Pick a Kanban and start autopilot first: tasks are looked up there.".into(),
            );
        }
        let bd = self.board.as_ref().unwrap();
        let task = match bd.read_task(id).await {
            Ok(Some(t)) => t,
            Ok(None) => return AdoptResult::NotFound,
            Err(e) => return AdoptResult::Unreadable(e.to_string()),
        };
        let ev = match bd.last_wake_event(id).await {
            Ok(e) => e,
            Err(e) => return AdoptResult::Unreadable(e.to_string()),
        };
        let out = self.engine.adopt_task(&b, &task, ev.as_ref());
        self.save();
        match out {
            AdoptOutcome::Adopted { delivers_result } => AdoptResult::Adopted {
                title: task.title,
                status: task.status,
                delivers_result,
            },
            AdoptOutcome::AlreadyTracked => AdoptResult::AlreadyTracked,
            AdoptOutcome::NotArmed => {
                AdoptResult::Refused("Start autopilot on this room first.".into())
            }
            AdoptOutcome::NoBoard => AdoptResult::Refused(
                "Autopilot was started without a Kanban. Start it again with one.".into(),
            ),
            AdoptOutcome::WrongBoard {
                card_board,
                goal_board,
            } => AdoptResult::Refused(format!(
                "That task is on Kanban '{card_board}', but this room uses '{goal_board}'."
            )),
        }
    }

    /// Card ids written in recent room messages that are not tracked yet (newest first, at most 6). Pure text scan.
    pub fn mentioned_cards(&self) -> Vec<String> {
        let Some(rec) = self.record() else {
            return vec![];
        };
        let mut out: Vec<String> = vec![];
        for e in self.engine.window(&self.binding).iter().rev() {
            if e.kind != "message.member" && e.kind != "message.user" {
                continue;
            }
            for id in card_ids_in(e.text().unwrap_or("")).into_iter().rev() {
                if !rec.enrolled_task_ids.contains(&id) && !out.contains(&id) {
                    out.push(id);
                }
            }
            if out.len() >= 6 {
                break;
            }
        }
        out.truncate(6);
        out
    }

    pub fn member_health(&self) -> Vec<crate::health::MemberHealth> {
        self.engine.member_health(&self.binding)
    }

    pub fn resume_members(&mut self) {
        let b = self.binding.clone();
        self.engine.resume_members(&b);
        self.save();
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
        let Some(rec) = self.engine.record(&b) else {
            return;
        };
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
                return Some(LaterLog {
                    events,
                    complete: true,
                });
            }
            if !advanced {
                return Some(LaterLog {
                    events,
                    complete: false,
                });
            }
        }
        Some(LaterLog {
            events,
            complete: false,
        })
    }

    /// Current state of every enrolled card (None = unreadable or missing). Read-only.
    pub async fn linked_tasks(&self) -> Vec<(String, Option<pp_contracts::BoardTaskRow>)> {
        let Some(rec) = self.record() else {
            return vec![];
        };
        let ids = rec.enrolled_task_ids.clone();
        let mut out = vec![];
        if !self.board_on() {
            return out;
        }
        for id in ids {
            let t = self
                .board
                .as_ref()
                .unwrap()
                .read_task(&id)
                .await
                .ok()
                .flatten();
            out.push((id, t));
        }
        out
    }

    /// The most recent genuine human `message.user` (bridge-issued roots excluded by recorded id).
    pub async fn latest_human_event(&self) -> Option<RoomEvent> {
        let issued: Vec<String> = self
            .record()
            .map(|r| r.issued_native_event_ids.clone())
            .unwrap_or_default();
        let tail = self.read_tail(0).await?;
        if !tail.complete {
            return None;
        }
        tail.events.into_iter().rfind(|e| {
            e.kind == "message.user"
                && !issued.contains(&e.event_id)
                && !crate::done::is_app_request(e)
        })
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
            let Some(rec) = self.engine.record(&b) else {
                return BoardCatch::Incomplete;
            };
            let cursor = rec.board_cursor;
            let events: Vec<BoardEventRow> = match self
                .board
                .as_ref()
                .unwrap()
                .tail_after(cursor, BOARD_PAGE)
                .await
            {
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

    pub async fn arm(
        &mut self,
        chair: &str,
        board_slug: &str,
        target: Option<RoomEvent>,
    ) -> ArmOutcome {
        let b = self.binding.clone();
        if let (Some(bd), false) = (self.board.as_ref(), board_slug.is_empty()) {
            bd.select_board(board_slug);
        }
        let old_board = self
            .engine
            .record(&b)
            .map(|r| r.board.clone())
            .filter(|x| !x.is_empty());
        let is_new = match self
            .engine
            .arm_start(&b, chair, board_slug, target.as_ref())
        {
            ArmStart::Refused(o) => {
                self.save();
                return o;
            }
            ArmStart::Proceed { is_new } => is_new,
        };
        // Event ids belong to ONE board's database. Moving an armed room to another board while keeping the old cursor made the app blind
        // to the new board whenever the old board's ids were higher (Absolute Development: cursor 6786, new board's newest event 1062).
        // So a changed board is anchored at its own tail, exactly like a new binding: earlier events are history.
        let board_changed = !is_new
            && !board_slug.is_empty()
            && old_board.as_deref().is_some_and(|o| o != board_slug);
        if (is_new || board_changed) && self.board_on() {
            match self.board_tail_max().await {
                Some(max) => self.engine.arm_anchor_board(&b, max),
                None => {
                    let o = self.engine.arm_hold(
                        &b,
                        HoldReason::CatchingUp,
                        "Board tail unreadable — arming requires a reconciled source view.",
                    );
                    self.save();
                    return o;
                }
            }
        }
        let Some(catchup) = self.catch_up().await else {
            let o = self.engine.arm_hold(
                &b,
                HoldReason::CatchingUp,
                "Catch-up read failed — arming requires a reconciled source view.",
            );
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
        let o = self.engine.arm_commit(
            &b,
            chair,
            board_slug,
            target.as_ref(),
            &catchup,
            later.as_ref(),
        );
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
            return ComposeOutcome::Rejected(format!(
                "message is {} bytes; the native limit is {}",
                text.len(),
                NATIVE_MAX_USER_TEXT_BYTES
            ));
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

    /// Ask the Chair, and only the Chair, for a plain-language `Briefing:` now. It is posted as the owner (the only seam Hermes
    /// offers) but is the app's own side request: its event is recorded as app-issued and its header marks it everywhere, so it is
    /// never a target, a follow-up, a trigger or a continuation round, and it does not use up the round allowance.
    pub async fn request_briefing(
        &mut self,
        client_event_id: &str,
        chair_handle: &str,
    ) -> ComposeOutcome {
        if chair_handle.trim().trim_start_matches('@').is_empty() {
            return ComposeOutcome::Rejected("the Chair's handle is not known".into());
        }
        let text = crate::root::briefing_request_text(chair_handle);
        let b = self.binding.clone();
        match self.room.append_user(client_event_id, &text).await {
            Ok(ack) => {
                self.engine.store.record_issued(&b, &ack.event_id);
                self.save();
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
        let none = |hold| TickResult {
            appended: None,
            hold,
            chair_done: false,
        };
        if self.engine.record(&b).is_none() {
            return none(Some(HoldReason::Disarmed));
        }
        let Some(catchup) = self.catch_up().await else {
            return none(Some(HoldReason::CatchingUp));
        };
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
                Ok(st) => st
                    .driver_status
                    .map_or(DriverRead::Unknown, DriverRead::Status),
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
        let ctx = DecideCtx {
            catchup: &catchup,
            driver,
            tasks: &tasks,
            rounds_left,
        };
        let decision = self.engine.decide(&b, &ctx);
        self.save();
        match decision {
            Decision::Hold { reason } => none(reason),
            Decision::ChairDone { .. } => TickResult {
                appended: None,
                hold: Some(HoldReason::Disarmed),
                chair_done: true,
            },
            Decision::Send(intent) => {
                let res = match self.room.append_root(&intent).await {
                    Ok(ack) => SendResult::Accepted {
                        native_event_id: ack.event_id,
                        seq: ack.seq,
                    },
                    Err(SendError::Disabled) => SendResult::Disabled,
                    Err(SendError::Uncertain(m)) => SendResult::Uncertain(m),
                };
                let accepted = matches!(res, SendResult::Accepted { .. });
                let d = self.engine.resolve_send(&b, &intent, res);
                self.save();
                if accepted {
                    TickResult {
                        appended: Some(intent),
                        hold: None,
                        chair_done: false,
                    }
                } else {
                    none(d.hold_reason())
                }
            }
        }
    }
}

/// What adopting a card did (shown to the owner verbatim).
#[derive(Debug, Clone, PartialEq)]
pub enum AdoptResult {
    Adopted {
        title: String,
        status: String,
        delivers_result: bool,
    },
    AlreadyTracked,
    BadId,
    NotFound,
    Unreadable(String),
    Refused(String),
}

/// Kanban ids look like `t_5ecd3019`.
pub fn is_card_id(s: &str) -> bool {
    s.len() == 10
        && s.starts_with("t_")
        && s[2..]
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Every card id in `text`, in order, de-duplicated (an id must stand alone: no letters/digits around it).
pub fn card_ids_in(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let mut out: Vec<String> = vec![];
    let mut i = 0;
    while i + 10 <= b.len() {
        if b[i] == b't'
            && b[i + 1] == b'_'
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric() && b[i - 1] != b'_')
        {
            let cand = &text[i..i + 10];
            if text.is_char_boundary(i + 10)
                && is_card_id(cand)
                && b.get(i + 10)
                    .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'_')
            {
                if !out.iter().any(|x| x == cand) {
                    out.push(cand.to_string());
                }
                i += 10;
                continue;
            }
        }
        i += 1;
    }
    out
}
