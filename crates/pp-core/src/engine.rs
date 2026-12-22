//! The continuation engine: pure, synchronous, no IO. Ported from the plugin's
//! `ContinuationController` (Rev5 §5.2/§5.5).
//!
//! Design difference from the plugin: every method names its `Binding` explicitly and only ever
//! touches that binding's record and event window, and the (async) orchestration that reads
//! sources lives in `runner.rs` behind `&mut self` (one operation at a time). The plugin's
//! "attachment moved mid-cycle" races (Sentinel rounds 8–10) therefore cannot occur here: there
//! is no shared "current attachment" to be stamped by a late read.
//!
//! Priority at every decision (Rev5 §5.2): current native Stop / user disarm → later genuine
//! human input → fresh Chair done → native pending/blocked/unknown → coalesced result or
//! episode continuation.
use crate::catchup::{CatchUpAcc, CatchUpRead};
use crate::done::{evaluate_chair_done, latest_genuine_human, DoneVerdict};
use crate::model::*;
use crate::root::{
    build_root_text, continuation_question, latest_chair_ref, LinkedTask, RequestFact, RoomRef,
    RootFacts, StuckFact,
};
use crate::store::Store;
use pp_contracts::{BoardEventRow, BoardTaskRow, DriverStatus, RoomEvent};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Rolling room-event cache bound — storage hygiene; trimming only makes ancient done
/// candidates fail closed to `lineage_unknown`.
pub const WINDOW_CAP: usize = 2000;

#[derive(Debug, Clone, PartialEq)]
pub struct CatchUpResult {
    pub events: Vec<RoomEvent>,
    pub latest_seq: i64,
    pub has_more: bool,
    /// true ONLY when paging reached the tail.
    pub complete: bool,
}

// Found is the common case and the enum is short-lived, so boxing it would only add an allocation.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum TaskLookup {
    Found(BoardTaskRow),
    Missing,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DriverRead {
    Unreadable,
    /// `groups.state` returned no driver status.
    Unknown,
    Status(DriverStatus),
}

pub struct DecideCtx<'a> {
    pub catchup: &'a CatchUpResult,
    pub driver: DriverRead,
    /// One entry per enrolled task id (None = unreadable or missing).
    pub tasks: &'a [(String, Option<BoardTaskRow>)],
    /// Continuation rounds still allowed for this goal (None = unlimited). Soft limit: 0 holds, never drops anything.
    pub rounds_left: Option<u32>,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    /// No append. `reason == None` means "nothing to do yet" (idle / native work running).
    Hold {
        reason: Option<HoldReason>,
    },
    ChairDone {
        seq: i64,
        event_id: String,
    },
    /// Append this intent through the room port, then call `resolve_send`.
    Send(RootIntent),
}

impl Decision {
    pub fn hold_reason(&self) -> Option<HoldReason> {
        match self {
            Self::Hold { reason } => *reason,
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SendResult {
    Accepted {
        native_event_id: String,
        seq: i64,
    },
    /// Refused before any RPC (live sends gated): nothing was sent.
    Disabled,
    /// An RPC was attempted and the reply is uncertain.
    Uncertain(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArmOutcome {
    pub ok: bool,
    pub hold: Option<HoldReason>,
}

pub enum ArmStart {
    Refused(ArmOutcome),
    Proceed { is_new: bool },
}

/// Room events after the selected target, paged to the tail by the caller.
#[derive(Debug, Clone, PartialEq)]
pub struct LaterLog {
    pub events: Vec<RoomEvent>,
    pub complete: bool,
}

/// Result of [`Engine::adopt_task`] (the runner adds the read failures).
#[derive(Debug, Clone, PartialEq)]
pub enum AdoptOutcome {
    Adopted {
        delivers_result: bool,
    },
    AlreadyTracked,
    NotArmed,
    NoBoard,
    WrongBoard {
        card_board: String,
        goal_board: String,
    },
}

pub struct Engine<C: Clock> {
    pub store: Store,
    clock: C,
    windows: HashMap<String, Vec<RoomEvent>>,
    attention: Vec<Attention>,
    /// Roots ask the council to phrase owner questions as `Ask-Owner:` lines (see `root::ASK_CONVENTION`).
    pub ask_convention: bool,
    /// Roots carry the `Briefing:` convention for the Chair (see `root::BRIEFING_CONVENTION`).
    pub briefing_convention: bool,
}

fn text_of(e: &RoomEvent) -> Option<String> {
    e.payload
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn disarm_name(r: Option<DisarmReason>) -> &'static str {
    match r.unwrap_or(DisarmReason::Initial) {
        DisarmReason::UserStop => "user_stop",
        DisarmReason::UserDisarm => "user_disarm",
        DisarmReason::ChairDone => "chair_done",
        DisarmReason::Initial => "initial",
    }
}

impl<C: Clock> Engine<C> {
    pub fn new(store: Store, clock: C) -> Self {
        Self {
            store,
            clock,
            windows: HashMap::new(),
            attention: vec![],
            ask_convention: true,
            briefing_convention: true,
        }
    }

    pub fn clock(&self) -> &C {
        &self.clock
    }

    pub fn record(&self, b: &Binding) -> Option<&BridgeRecord> {
        self.store.record(b)
    }

    pub fn drain_attention(&mut self) -> Vec<Attention> {
        std::mem::take(&mut self.attention)
    }

    pub fn window(&self, b: &Binding) -> &[RoomEvent] {
        self.windows
            .get(&b.lineage())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn push_attention(&mut self, kind: &str, reason: &str) {
        self.attend(kind, reason.to_string());
    }

    fn attend(&mut self, kind: &str, reason: String) {
        let at = self.clock.now_ms();
        self.attention.push(Attention {
            kind: kind.into(),
            reason,
            at,
        });
    }

    fn update(&mut self, b: &Binding, f: impl FnOnce(&mut BridgeRecord)) -> bool {
        let now = self.clock.now_ms();
        match self.store.record_mut(b) {
            Some(r) => {
                f(r);
                r.updated_at = now;
                true
            }
            None => false,
        }
    }

    fn absorb(&mut self, b: &Binding, events: &[RoomEvent]) {
        if events.is_empty() {
            return;
        }
        let w = self.windows.entry(b.lineage()).or_default();
        let seen: HashSet<i64> = w.iter().map(|e| e.seq).collect();
        for e in events {
            if !seen.contains(&e.seq) {
                w.push(e.clone());
            }
        }
        w.sort_by_key(|e| e.seq);
        if w.len() > WINDOW_CAP {
            let drop = w.len() - WINDOW_CAP;
            w.drain(0..drop);
        }
    }

    pub fn window_is_empty(&self, b: &Binding) -> bool {
        self.windows.get(&b.lineage()).is_none_or(Vec::is_empty)
    }

    /// Rebuild the event cache after a restart from events already covered by the persisted cursor.
    /// Does NOT run the reducer: those events were ingested before the restart.
    pub fn hydrate_window(&mut self, b: &Binding, events: &[RoomEvent]) {
        let Some(cursor) = self.store.record(b).map(|r| r.room_cursor) else {
            return;
        };
        let covered: Vec<RoomEvent> = events.iter().filter(|e| e.seq <= cursor).cloned().collect();
        self.absorb(b, &covered);
    }

    /// Latest GENUINE human seq. The window alone is not enough after a restart (older humans fall
    /// out of the cache), so the persisted high-water mark is the floor — otherwise the trigger key
    /// would change across a restart and mint a duplicate root.
    fn latest_human_effective(rec: &BridgeRecord, events: &[RoomEvent]) -> i64 {
        let issued: HashSet<&str> = rec
            .issued_native_event_ids
            .iter()
            .map(String::as_str)
            .collect();
        latest_genuine_human(events, |id| issued.contains(id))
            .0
            .max(rec.latest_human_seq)
    }

    /// Drop the event cache for a lineage (rooms number seq independently; never mix them).
    pub fn clear_window(&mut self, b: &Binding) {
        self.windows.remove(&b.lineage());
    }

    // ───────────────────────── catch-up ─────────────────────────

    pub fn catchup_acc(&self, b: &Binding) -> Option<CatchUpAcc> {
        let r = self.store.record(b)?;
        Some(CatchUpAcc::new(
            &b.room_id,
            r.room_cursor,
            r.room_authority.clone(),
        ))
    }

    /// Fold a finished read into the record + window. `None` when the record no longer exists.
    pub fn apply_catchup(&mut self, b: &Binding, read: CatchUpRead) -> Option<CatchUpResult> {
        self.store.record(b)?;
        self.absorb(b, &read.events);
        let win = std::mem::take(self.windows.entry(b.lineage()).or_default());
        let complete = read.complete;
        let cursor = read.cursor;
        let authority = read.authority.clone();
        self.update(b, |r| {
            r.room_cursor = cursor;
            r.room_authority = authority;
            if !complete {
                r.last_error = Some(
                    "catching_up: room log only PARTIALLY reconciled — the tail was not reached"
                        .into(),
                );
            } else if r
                .last_error
                .as_deref()
                .is_some_and(|e| e.starts_with("catching_up:"))
            {
                r.last_error = None;
            }
            for ev in &read.events {
                if ev.kind == "message.user"
                    && !crate::done::is_app_request(ev)
                    && !r.issued_native_event_ids.iter().any(|i| i == &ev.event_id)
                    && ev.seq > r.latest_human_seq
                {
                    r.latest_human_seq = ev.seq;
                    let ev_seq = ev.seq;
                    let mut hit = false;
                    if let Some(t) = r.target.as_mut() {
                        if ev_seq > t.original_seq {
                            hit = true;
                            if !t.followup_event_ids.contains(&ev.event_id) {
                                t.followup_event_ids.push(ev.event_id.clone());
                                if let Some(text) = text_of(ev) {
                                    t.followup_texts.push(TargetTextRef {
                                        seq: ev_seq,
                                        event_id: ev.event_id.clone(),
                                        text,
                                    });
                                }
                            }
                        }
                    }
                    if hit {
                        r.no_change_wait = None; // new human input clears the wait
                                                 // stop_hold is NOT cleared here: only exact native outcome reconciliation releases it.
                    }
                }
                if ev.kind == "room.stop_requested" && ev.seq > r.latest_stop_seq {
                    r.latest_stop_seq = ev.seq;
                    r.armed = false;
                    r.disarm_reason = Some(DisarmReason::UserStop); // externally used native Stop also disarms
                }
                if ev.kind == "room.activity" {
                    let status = ev
                        .payload
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let st = match status {
                        "settled" => Some(EpisodeStatus::Settled),
                        "bounded" => Some(EpisodeStatus::Bounded),
                        _ => None,
                    };
                    if let Some(st) = st {
                        let disc = ev
                            .payload
                            .get("discussion_event_id")
                            .and_then(Value::as_str);
                        let had = win.iter().any(|m| {
                            m.kind == "message.member"
                                && m.payload.get("discussion_event_id").and_then(Value::as_str)
                                    == disc
                        });
                        // The end of the Chair's one-off briefing is not the council's boundary: it must not trigger a round.
                        let app_request = disc.is_some_and(|d| {
                            win.iter()
                                .any(|m| m.event_id == d && crate::done::is_app_request(m))
                        });
                        if !app_request
                            && !r
                                .pending_terminals
                                .iter()
                                .any(|t| t.event_id == ev.event_id)
                        {
                            r.pending_terminals.push(PendingTerminal {
                                seq: ev.seq,
                                event_id: ev.event_id.clone(),
                                status: st,
                                discussion_event_id: disc.map(str::to_string),
                                had_substantive_contribution: had,
                            });
                        }
                    }
                }
            }
        });
        self.windows.insert(b.lineage(), win);
        Some(CatchUpResult {
            events: self.window(b).to_vec(),
            latest_seq: read.latest_seq,
            has_more: read.has_more,
            complete,
        })
    }

    pub fn note_catchup_error(&mut self, b: &Binding, err: &str) {
        let cursor = self.store.record(b).map(|r| r.room_cursor).unwrap_or(0);
        self.update(b, |r| r.last_error = Some(err.to_string()));
        self.attend(
            "source_error",
            format!("Room catch-up failed: {err}. Automatic appends are held (cursor {cursor})."),
        );
    }

    // ───────────────────────── board ─────────────────────────

    /// Task ids the reducer will need to classify this page (prefetch set).
    pub fn board_tasks_needed(&self, b: &Binding, events: &[BoardEventRow]) -> Vec<String> {
        let Some(rec) = self.store.record(b) else {
            return vec![];
        };
        let mut out: Vec<String> = vec![];
        for ev in events {
            if !is_wake_kind(&ev.kind) {
                continue;
            }
            let enrolled = rec.enrolled_task_ids.contains(&ev.task_id);
            let from = rec
                .enrolled_from
                .as_ref()
                .and_then(|m| m.get(&ev.task_id))
                .copied();
            if enrolled && from.is_some_and(|f| ev.id < f) {
                continue;
            }
            if !out.contains(&ev.task_id) {
                out.push(ev.task_id.clone());
            }
        }
        out
    }

    /// Apply one board page atomically: on `Err` nothing is applied (cursor stays before the event).
    pub fn apply_board_page(
        &mut self,
        b: &Binding,
        events: &[BoardEventRow],
        tasks: &HashMap<String, TaskLookup>,
    ) -> Result<(), String> {
        let rec = self.store.record(b).ok_or("no bridge record")?.clone();
        let mut cursor = rec.board_cursor;
        let mut eligible: Vec<PendingBoardEvent> = vec![];
        let mut discovered: BTreeMap<String, i64> = BTreeMap::new();
        for ev in events {
            if ev.id <= cursor {
                return Err("Nonadvancing/malformed board event id".into());
            }
            if !is_wake_kind(&ev.kind) {
                cursor = ev.id;
                continue;
            }
            let enrolled = rec.enrolled_task_ids.contains(&ev.task_id);
            let from = rec
                .enrolled_from
                .as_ref()
                .and_then(|m| m.get(&ev.task_id))
                .copied();
            // Results older than the task's first eligible event are history, not fresh results.
            if enrolled && from.is_some_and(|f| ev.id < f) {
                cursor = ev.id;
                continue;
            }
            let task = match tasks.get(&ev.task_id).unwrap_or(&TaskLookup::Unavailable) {
                TaskLookup::Unavailable => {
                    return Err(format!(
                        "Task {} unreadable — event {} retained before cursor",
                        ev.task_id, ev.id
                    ))
                }
                TaskLookup::Missing => {
                    if enrolled {
                        return Err(format!(
                            "Enrolled task {} missing — event {} retained before cursor",
                            ev.task_id, ev.id
                        ));
                    }
                    cursor = ev.id;
                    continue;
                }
                TaskLookup::Found(t) => t,
            };
            let marker = parse_linkage_marker(&task.body);
            let linked = task.board == rec.board
                && (rec.adopted_task_ids.contains(&ev.task_id)
                    || marker.as_ref().is_some_and(|m| {
                        m.board == rec.board && m.goal_id == rec.goal_id && m.room_id == b.room_id
                    }));
            cursor = ev.id;
            if !linked {
                continue;
            }
            if !enrolled && !discovered.contains_key(&ev.task_id) {
                discovered.insert(ev.task_id.clone(), ev.id);
            }
            eligible.push(PendingBoardEvent {
                id: ev.id,
                task_id: ev.task_id.clone(),
                run_id: ev.run_id,
                kind: ev.kind.clone(),
                created_at: ev.created_at,
            });
        }
        self.update(b, |r| {
            for (task_id, first) in &discovered {
                if !r.enrolled_task_ids.contains(task_id) {
                    r.enrolled_task_ids.push(task_id.clone());
                }
                let m = r.enrolled_from.get_or_insert_with(BTreeMap::new);
                let v = m.get(task_id).map_or(*first, |old| (*first).min(*old));
                m.insert(task_id.clone(), v);
            }
            for e in eligible {
                if !r.pending_board_events.iter().any(|p| p.id == e.id) && r.armed {
                    r.pending_board_events.push(e);
                    r.no_change_wait = None;
                }
            }
            r.board_cursor = cursor;
        });
        Ok(())
    }

    pub fn note_board_error(&mut self, b: &Binding, err: &str) {
        self.attend("source_error", format!("Board catch-up failed: {err}."));
        let _ = b;
    }

    // ───────────────────────── arm / pause / stop ─────────────────────────

    /// Step 1 of Arm (no IO): validate the target and make sure a record exists to catch up on.
    pub fn arm_start(
        &mut self,
        b: &Binding,
        chair: &str,
        board: &str,
        target: Option<&RoomEvent>,
    ) -> ArmStart {
        if let Some(t) = target {
            let issued = self
                .store
                .record(b)
                .map(|r| r.issued_native_event_ids.iter().any(|i| i == &t.event_id))
                .unwrap_or(false);
            if t.kind != "message.user" || issued {
                self.attend(
                    "source_error",
                    format!(
                        "Arm refused: event '{}' is not a genuine human message (kind {}{}). Choose a native message.user event id that is not an issued bridge root.",
                        t.event_id,
                        t.kind,
                        if issued { ", recorded bridge-issued root" } else { "" }
                    ),
                );
                if self.store.record(b).is_some() {
                    self.update(b, |r| {
                        r.last_error = Some("invalid_target: Selected target is not a genuine human message; existing binding kept.".into())
                    });
                }
                return ArmStart::Refused(ArmOutcome {
                    ok: false,
                    hold: Some(HoldReason::InvalidTarget),
                });
            }
        }
        let is_new = self.store.record(b).is_none();
        if is_new {
            let goal = self.clock.uuid();
            let now = self.clock.now_ms();
            self.store.create_record(b, &goal, board, chair, 0, now);
        }
        ArmStart::Proceed { is_new }
    }

    /// A NEW binding anchors its board cursor at the current tail: earlier events are history.
    pub fn arm_anchor_board(&mut self, b: &Binding, max_id: i64) {
        self.update(b, |r| r.board_cursor = max_id);
    }

    /// Failure exit between Arm's IO steps: hold on the clicked binding's own record (if present).
    pub fn arm_hold(&mut self, b: &Binding, reason: HoldReason, detail: &str) -> ArmOutcome {
        if self.store.record(b).is_none() {
            self.attend("source_error", "Arm aborted: the bridge record for this group no longer exists. Nothing was armed.".into());
            return ArmOutcome {
                ok: false,
                hold: Some(HoldReason::ArmAborted),
            };
        }
        self.update(b, |r| {
            r.last_error = Some(format!("{}: {detail}", reason.as_str()))
        });
        ArmOutcome {
            ok: false,
            hold: Some(reason),
        }
    }

    /// Final step of Arm. Preconditions checked by the caller: catch-up COMPLETE; when a target is
    /// selected, `later` was read to the tail (`complete`).
    pub fn arm_commit(
        &mut self,
        b: &Binding,
        chair: &str,
        board: &str,
        target: Option<&RoomEvent>,
        catchup: &CatchUpResult,
        later: Option<&LaterLog>,
    ) -> ArmOutcome {
        if !catchup.complete {
            return self.arm_hold(
                b,
                HoldReason::CatchingUp,
                "Room log only partially reconciled — arming requires the tail.",
            );
        }
        if target.is_some() && !later.is_some_and(|l| l.complete) {
            return self.arm_hold(b, HoldReason::CatchingUp, "Group log re-read for the selected target stopped before the tail (partial) — arming requires the whole log.");
        }
        let Some(rec) = self.store.record(b) else {
            self.attend(
                "source_error",
                "Arm aborted mid-flight: the bridge record vanished. Nothing was armed.".into(),
            );
            return ArmOutcome {
                ok: false,
                hold: Some(HoldReason::ArmAborted),
            };
        };
        let issued: HashSet<String> = rec.issued_native_event_ids.iter().cloned().collect();

        // Genuine human messages LATER than the selected target belong to the target (Rev5 §5.4).
        let mut bound: Option<(TargetRefs, i64)> = None;
        if let (Some(t), Some(l)) = (target, later) {
            let mut fu_ids: Vec<String> = vec![];
            let mut fu_texts: Vec<TargetTextRef> = vec![];
            let mut max_seq = t.seq;
            for ev in &l.events {
                if ev.seq <= t.seq
                    || ev.kind != "message.user"
                    || issued.contains(&ev.event_id)
                    || crate::done::is_app_request(ev)
                {
                    continue;
                }
                if fu_ids.contains(&ev.event_id) {
                    continue;
                }
                fu_ids.push(ev.event_id.clone());
                if let Some(text) = text_of(ev) {
                    fu_texts.push(TargetTextRef {
                        seq: ev.seq,
                        event_id: ev.event_id.clone(),
                        text,
                    });
                }
                max_seq = max_seq.max(ev.seq);
            }
            bound = Some((
                TargetRefs {
                    original_event_id: t.event_id.clone(),
                    original_seq: t.seq,
                    original_text: text_of(t), // missing text stays missing — never ""
                    followup_event_ids: fu_ids,
                    followup_texts: fu_texts,
                },
                max_seq,
            ));
        }

        let latest = catchup.latest_seq;
        let chair = chair.to_string();
        let board = board.to_string();
        self.update(b, |r| {
            if !chair.is_empty() {
                r.chair_member_id = chair;
            }
            if !board.is_empty() {
                r.board = board;
            }
            r.armed = true;
            r.disarm_reason = None;
            r.arming_boundary_seq = latest;
            r.room_cursor = latest;
            r.pending_terminals.clear(); // anything the initial catch-up queued predates the boundary
            if let Some((t, max_seq)) = bound {
                r.target = Some(t);
                r.latest_human_seq = r.latest_human_seq.max(max_seq);
            }
            r.stop_hold = false;
            r.no_change_wait = None;
            r.last_error = None;
        });
        if let Some(l) = later {
            self.absorb(b, &l.events);
        }
        ArmOutcome {
            ok: true,
            hold: None,
        }
    }

    /// "Pause continuation" disarms bridge appends ONLY; native discussion and work are untouched.
    pub fn pause(&mut self, b: &Binding) -> bool {
        self.update(b, |r| {
            r.armed = false;
            r.disarm_reason = Some(DisarmReason::UserDisarm);
        })
    }

    /// Stop + disarm locally FIRST (before the native Stop RPC). Unresolved stop leaves a hold.
    pub fn stop_begin(&mut self, b: &Binding) -> bool {
        let mut superseded: Option<String> = None;
        let ok = self.update(b, |r| {
            r.armed = false;
            r.disarm_reason = Some(DisarmReason::UserStop);
            r.stop_hold = true;
            if let Some(o) = r.outstanding_root.as_ref() {
                if o.outcome != RootOutcome::Accepted {
                    superseded = Some(o.client_event_id.clone());
                }
            }
            if superseded.is_some() {
                r.outstanding_root = None;
            }
        });
        if let Some(cid) = superseded {
            self.store
                .update_intent(b, &cid, |i| i.outcome = RootOutcome::Superseded);
        }
        ok
    }

    /// Native read-back showed the driver idle and not blocked: release the stop fence.
    pub fn stop_confirmed(&mut self, b: &Binding) {
        self.update(b, |r| r.stop_hold = false);
    }

    /// Accepted continuation roots for the record's current goal.
    pub fn rounds_used(&self, b: &Binding) -> usize {
        let Some(rec) = self.store.record(b) else {
            return 0;
        };
        self.store.accepted_roots_for_goal(&rec.goal_id)
    }

    /// Members whose newest turns failed (read from the cached room log; empty when nothing is wrong).
    pub fn member_health(&self, b: &Binding) -> Vec<crate::health::MemberHealth> {
        let ack = self.store.record(b).map_or(0, |r| r.trouble_ack_seq);
        self.windows
            .get(&b.lineage())
            .map(|w| crate::health::member_health(w, ack))
            .unwrap_or_default()
    }

    fn blocking_trouble(&self, b: &Binding) -> Option<crate::health::MemberHealth> {
        let ack = self.store.record(b).map_or(0, |r| r.trouble_ack_seq);
        crate::health::blocking(&self.member_health(b), ack).cloned()
    }

    /// Owner pressed Resume: failures up to now no longer hold the rounds (one new failure of the same kind will hold them again).
    pub fn resume_members(&mut self, b: &Binding) {
        let latest = self
            .windows
            .get(&b.lineage())
            .and_then(|w| w.iter().map(|e| e.seq).max())
            .unwrap_or(0);
        self.update(b, |r| {
            r.trouble_ack_seq = r.trouble_ack_seq.max(latest).max(1);
            if r.last_error
                .as_deref()
                .is_some_and(|e| e.starts_with("member_trouble:"))
            {
                r.last_error = None;
            }
        });
    }

    /// Owner grants `n` more rounds past the limit and clears the hold message.
    pub fn grant_rounds(&mut self, b: &Binding, n: u32) {
        self.update(b, |r| {
            r.rounds_granted = Some(r.rounds_granted.unwrap_or(0).saturating_add(n));
            if r.last_error
                .as_deref()
                .is_some_and(|e| e.starts_with("round_limit:"))
            {
                r.last_error = None;
            }
        });
    }

    /// A turn Hermes set aside (`turn.deferred` / `turn.indeterminate`) is moot once the same member has spoken or settled a later turn: the council went on
    /// without it. Carry on without it automatically so the owner is never asked about a turn that no longer matters. Returns the ids skipped.
    pub fn skip_superseded_native(
        &mut self,
        b: &Binding,
        pending: &[(String, String)],
        events: &[RoomEvent],
    ) -> Vec<String> {
        let mut skipped = vec![];
        for (kind, task_id) in pending {
            if kind != "retry"
                || self
                    .store
                    .record(b)
                    .is_some_and(|r| r.ignored_native_tasks.contains(task_id))
            {
                continue;
            }
            let Some(d) = events.iter().rfind(|e| {
                (e.kind == "turn.deferred" || e.kind == "turn.indeterminate")
                    && e.payload.get("task_id").and_then(Value::as_str) == Some(task_id.as_str())
            }) else {
                continue;
            };
            let Some(member) = d.payload.get("member_id").and_then(Value::as_str) else {
                continue;
            };
            let spoke_since = events.iter().any(|e| {
                e.seq > d.seq
                    && (e.kind == "message.member" || e.kind == "turn.settled")
                    && e.payload
                        .get("member_id")
                        .and_then(Value::as_str)
                        .or(Some(e.actor.id.as_str()))
                        == Some(member)
            });
            if spoke_since {
                let id = task_id.clone();
                self.update(b, |r| {
                    if !r.ignored_native_tasks.contains(&id) {
                        r.ignored_native_tasks.push(id.clone());
                    }
                });
                skipped.push(task_id.clone());
            }
        }
        skipped
    }

    /// Owner decision: stop holding for Hermes turn `task_id` (or hold for it again when `on` is false).
    pub fn ignore_native(&mut self, b: &Binding, task_id: &str, on: bool) -> bool {
        let id = task_id.to_string();
        self.update(b, |r| {
            r.ignored_native_tasks.retain(|t| t != &id);
            if on {
                r.ignored_native_tasks.push(id.clone());
            }
            // the "waiting on Hermes" note is stale either way; the next look rewrites it
            r.no_change_wait = None;
        })
    }

    /// Owner: carry on without linked card `task_id` (`on`), or wait for it again (`!on`). Local app state only; nothing is written to the
    /// card, and if it does finish later its result still wakes the room.
    pub fn release_card(&mut self, b: &Binding, task_id: &str, on: bool) -> bool {
        let id = task_id.to_string();
        self.update(b, |r| {
            r.released_cards.retain(|t| t != &id);
            if on {
                r.released_cards.push(id.clone());
            }
            r.no_change_wait = None;
        })
    }

    /// Every stuck enrolled card with whether the owner already released it (display + the Release/Wait buttons).
    pub fn now_secs(&self) -> f64 {
        self.clock.now_ms() as f64 / 1000.0
    }

    pub fn stuck_view(
        &self,
        b: &Binding,
        tasks: &[(String, Option<BoardTaskRow>)],
    ) -> Vec<(crate::stuck::StuckCard, bool)> {
        let Some(rec) = self.store.record(b) else {
            return vec![];
        };
        let now = self.clock.now_ms() as f64 / 1000.0;
        tasks
            .iter()
            .filter(|(id, _)| rec.enrolled_task_ids.contains(id))
            .filter_map(|(_, t)| t.as_ref().and_then(|t| crate::stuck::assess(t, now)))
            .map(|s| {
                let released = rec.released_cards.contains(&s.task_id);
                (s, released)
            })
            .collect()
    }

    /// Owner adopts a card by id (it has no link line). `task` and `last_event` were READ from the board by the caller;
    /// nothing is ever written to the card. An already-finished card delivers its result to the council once.
    pub fn adopt_task(
        &mut self,
        b: &Binding,
        task: &BoardTaskRow,
        last_event: Option<&BoardEventRow>,
    ) -> AdoptOutcome {
        let Some(rec) = self.store.record(b).cloned() else {
            return AdoptOutcome::NotArmed;
        };
        if !rec.armed {
            return AdoptOutcome::NotArmed;
        }
        if rec.board.is_empty() {
            return AdoptOutcome::NoBoard;
        }
        if task.board != rec.board {
            return AdoptOutcome::WrongBoard {
                card_board: task.board.clone(),
                goal_board: rec.board,
            };
        }
        if rec.enrolled_task_ids.contains(&task.id) {
            return AdoptOutcome::AlreadyTracked;
        }
        let pending = last_event
            .filter(|e| is_wake_kind(&e.kind) && e.task_id == task.id)
            .map(|e| PendingBoardEvent {
                id: e.id,
                task_id: e.task_id.clone(),
                run_id: e.run_id,
                kind: e.kind.clone(),
                created_at: e.created_at,
            });
        let delivers = pending.is_some();
        let id = task.id.clone();
        self.update(b, |r| {
            r.adopted_task_ids.push(id.clone());
            r.enrolled_task_ids.push(id.clone());
            if let Some(p) = pending {
                // events at or before this id are already history for this card; later ones are fresh
                r.enrolled_from
                    .get_or_insert_with(BTreeMap::new)
                    .insert(id.clone(), p.id);
                if !r.pending_board_events.iter().any(|x| x.id == p.id) {
                    r.pending_board_events.push(p);
                }
                r.no_change_wait = None;
            }
        });
        AdoptOutcome::Adopted {
            delivers_result: delivers,
        }
    }

    pub fn enroll_tasks(&mut self, b: &Binding, ids: &[String]) {
        self.update(b, |r| {
            for id in ids {
                if !r.enrolled_task_ids.contains(id) {
                    r.enrolled_task_ids.push(id.clone());
                }
            }
        });
    }

    // ───────────────────────── decide ─────────────────────────

    /// A bridge root ingested as "human" before it was recorded as issued (lost-reply path) would
    /// inflate `latest_human_seq`. Recompute from the window (+ the bound target) when it did.
    fn unpollute_human_seq(&mut self, b: &Binding, root_seq: i64) {
        let Some(rec) = self.store.record(b) else {
            return;
        };
        if rec.latest_human_seq != root_seq {
            return;
        }
        let issued: HashSet<&str> = rec
            .issued_native_event_ids
            .iter()
            .map(String::as_str)
            .collect();
        let from_window = latest_genuine_human(self.window(b), |id| issued.contains(id)).0;
        let from_target = rec
            .target
            .as_ref()
            .map(|t| {
                t.followup_texts
                    .iter()
                    .map(|f| f.seq)
                    .fold(t.original_seq, i64::max)
            })
            .unwrap_or(0);
        let fixed = from_window.max(from_target);
        self.update(b, |r| r.latest_human_seq = fixed);
    }

    fn hold(&mut self, b: &Binding, reason: Option<HoldReason>, detail: &str) -> Decision {
        if !detail.is_empty() {
            self.update(b, |r| {
                r.last_error = reason.map(|x| format!("{}: {detail}", x.as_str()));
            });
        }
        Decision::Hold { reason }
    }

    /// The reconcile→decide step. All sources have already been read into `ctx`.
    pub fn decide(&mut self, b: &Binding, ctx: &DecideCtx<'_>) -> Decision {
        let Some(rec) = self.store.record(b).cloned() else {
            return Decision::Hold {
                reason: Some(HoldReason::Disarmed),
            };
        };
        // 0. Disarmed / stop hold
        if !rec.armed {
            return self.hold(
                b,
                Some(HoldReason::Disarmed),
                disarm_name(rec.disarm_reason),
            );
        }
        if rec.stop_hold {
            return self.hold(
                b,
                Some(HoldReason::StopHold),
                "Native Stop outcome not yet reconciled; no new root an old stop might cancel.",
            );
        }

        // 1. At most ONE outstanding root.
        if let Some(o) = rec.outstanding_root.clone() {
            match o.outcome {
                RootOutcome::Pending => {
                    return self.hold(
                        b,
                        Some(HoldReason::OutstandingRoot),
                        "Bridge root send in flight.",
                    )
                }
                RootOutcome::Unknown => {
                    let predicted = predict_native_user_event_id(&o.client_event_id).ok();
                    let found = ctx.catchup.events.iter().find(|e| {
                        predicted.as_deref() == Some(e.event_id.as_str())
                            || e.event_id == o.client_event_id
                            || o.native_event_id.as_deref() == Some(e.event_id.as_str())
                    });
                    match found {
                        Some(f) => {
                            let (fid, fseq) = (f.event_id.clone(), f.seq);
                            self.store.update_intent(b, &o.client_event_id, |i| {
                                i.outcome = RootOutcome::Accepted;
                                i.native_event_id = Some(fid.clone());
                                i.root_seq = Some(fseq);
                            });
                            self.store.record_issued(b, &fid);
                            self.unpollute_human_seq(b, fseq);
                        }
                        None => return self.hold(
                            b,
                            Some(HoldReason::UnknownRootOutcome),
                            "Could not confirm bridge root outcome — automatic appends are held.",
                        ),
                    }
                }
                // `Refused` falls through: the same intent is re-sent below once triggers re-enter emit.
                RootOutcome::Refused | RootOutcome::Accepted | RootOutcome::Superseded => {}
            }
        }
        let rec = self.store.record(b).cloned().expect("record present");
        if let Some(o) = rec
            .outstanding_root
            .as_ref()
            .filter(|o| o.outcome == RootOutcome::Accepted)
        {
            let key = o
                .native_event_id
                .clone()
                .unwrap_or_else(|| o.client_event_id.clone());
            let terminal = ctx.catchup.events.iter().any(|e| {
                e.kind == "room.activity"
                    && e.payload.get("discussion_event_id").and_then(Value::as_str)
                        == Some(key.as_str())
            });
            if !terminal {
                return self.hold(
                    b,
                    Some(HoldReason::OutstandingRoot),
                    "Bridge root episode active.",
                );
            }
            self.update(b, |r| r.outstanding_root = None); // the terminal was queued by catch-up
        }

        // 2. Native room conditions take priority. Pending actions the owner chose to carry on without do not block.
        let ignored = rec.ignored_native_tasks.clone();
        let blocking_actions = |ds: &DriverStatus| {
            ds.pending_actions
                .iter()
                .any(|a| !pending_is_ignored(a, &ignored))
        };
        match &ctx.driver {
            DriverRead::Unreadable => {
                return self.hold(
                    b,
                    Some(HoldReason::CatchingUp),
                    "Room state unreadable — hold.",
                )
            }
            DriverRead::Status(ds) if ds.blocked => return self.hold(
                b,
                Some(HoldReason::NativeBlocked),
                "Native discussion is blocked; bridge holds (no root into a pending cancellation).",
            ),
            DriverRead::Unknown => {
                return self.hold(
                    b,
                    Some(HoldReason::CatchingUp),
                    "Native driver state unknown — no automatic admission.",
                )
            }
            DriverRead::Status(ds) if blocking_actions(ds) => {
                return self.hold(
                    b,
                    Some(HoldReason::PendingHuman),
                    "Native pending actions own the next turn.",
                )
            }
            DriverRead::Status(ds) if ds.working => {
                return self.hold(
                    b,
                    None,
                    "Native episode running — results remain pending until an idle boundary.",
                )
            }
            DriverRead::Status(_) => {}
        }

        // 3. Fresh Chair done → disarm BEFORE minting any root.
        let rec = self.store.record(b).cloned().expect("record present");
        let issued_map = self.store.issued_root_map(b);
        if let DoneVerdict::Accepted { event } =
            evaluate_chair_done(&rec, &ctx.catchup.events, &issued_map)
        {
            self.update(b, |r| {
                r.armed = false;
                r.disarm_reason = Some(DisarmReason::ChairDone);
                r.pending_terminals.clear();
                r.pending_board_events.clear();
                r.outstanding_root = None;
            });
            self.attend(
                "chair_fulfilled",
                "Chair declared the target fulfilled (fresh committed token; semantic declaration, not a correctness guarantee).".into(),
            );
            return Decision::ChairDone {
                seq: event.seq,
                event_id: event.event_id,
            };
        }

        // 4. A genuine human message not yet answered by an episode terminal: the native drive owns it.
        let issued_set: HashSet<&str> = rec
            .issued_native_event_ids
            .iter()
            .map(String::as_str)
            .collect();
        let latest_human = Self::latest_human_effective(&rec, &ctx.catchup.events);
        let awaiting = latest_human > rec.arming_boundary_seq
            && !ctx
                .catchup
                .events
                .iter()
                .any(|e| e.kind == "room.activity" && e.seq > latest_human);
        if awaiting {
            return self.hold(
                b,
                Some(HoldReason::PendingHuman),
                "Genuine human input is pending an episode; automatic root deferred.",
            );
        }

        // 5. Linked work in flight and no new actionable result → wait, no empty chat.
        //    A card Hermes itself says nobody is working on (stuck), or one the owner chose to carry on without, is not "in flight":
        //    waiting for it would be waiting forever.
        let now_secs = self.clock.now_ms() as f64 / 1000.0;
        let every_stuck = stuck_all(&rec, ctx, now_secs);
        let stuck_ids: Vec<&str> = every_stuck.iter().map(|s| s.task_id.as_str()).collect();
        let still: Vec<String> = rec
            .stuck_notified
            .iter()
            .filter(|i| stuck_ids.contains(&i.as_str()))
            .cloned()
            .collect();
        if still.len() != rec.stuck_notified.len() {
            // a card that recovered may be reported again if it gets stuck again
            self.update(b, |r| r.stuck_notified = still);
        }
        let rec = self.store.record(b).cloned().expect("record present");
        let stuck_open = stuck_unreleased(&rec, &every_stuck);
        let fresh_stuck = stuck_open
            .iter()
            .any(|s| !rec.stuck_notified.contains(&s.task_id));
        let work_in_flight = !rec.enrolled_task_ids.is_empty()
            && ctx.tasks.iter().any(|(id, t)| {
                t.as_ref()
                    .is_some_and(|t| !["done", "blocked", "archived"].contains(&t.status.as_str()))
                    && !stuck_ids.contains(&id.as_str())
                    && !rec.released_cards.contains(id)
            });
        let actionable = !rec.pending_board_events.is_empty();
        // A request the Chair made that the member never answered (see `directive`): only meaningful at a boundary, and told once.
        let fresh_reqs = !crate::directive::open_requests(
            &ctx.catchup.events,
            &rec.chair_member_id,
            &rec.requests_told,
        )
        .is_empty();

        // 6. Trigger selection + coalescing (A+B → ONE root).
        let settled: Vec<&PendingTerminal> = rec
            .pending_terminals
            .iter()
            .filter(|t| t.status == EpisodeStatus::Settled)
            .collect();
        let bounded = rec
            .pending_terminals
            .iter()
            .any(|t| t.status == EpisodeStatus::Bounded);
        let has_terminal = !settled.is_empty() || bounded;

        if !has_terminal && !actionable {
            if fresh_stuck {
                return self.emit_root(b, RootReason::StuckWork, ctx, latest_human);
            }
            return self.hold(b, None, "No new native boundary or result.");
        }
        if !has_terminal && actionable {
            return self.emit_root(b, RootReason::BoardResult, ctx, latest_human);
        }
        if let Some(last) = settled.last() {
            let sig = last.event_id.clone();
            // The last round was empty because Hermes failed every turn (restarting / draining / overloaded), not because the council had nothing to say:
            // never park it in the no-change wait. Ask again after a pause, a few times in a row at most.
            if !actionable && !fresh_stuck && !fresh_reqs {
                if let Some((failed_at, rounds)) = last
                    .discussion_event_id
                    .as_deref()
                    .and_then(|d| crate::health::transient_failed_round(&ctx.catchup.events, d))
                {
                    if rounds > crate::health::TRANSIENT_MAX_ROUNDS {
                        return self.hold(b, Some(HoldReason::NoChangeWait), "Hermes failed every turn of the last rounds (it was busy or restarting). Waiting for the owner.");
                    }
                    if now_secs - failed_at < crate::health::TRANSIENT_RETRY_SECS {
                        self.update(b, |r| r.no_change_wait = None);
                        return self.hold(b, Some(HoldReason::NoChangeWait), "Hermes failed every turn of the last round (busy or restarting). Asking again shortly.");
                    }
                    self.update(b, |r| r.no_change_wait = None);
                    return self.emit_root(
                        b,
                        RootReason::EpisodeSettledDecision,
                        ctx,
                        latest_human,
                    );
                }
            }
            if !actionable
                && !fresh_stuck
                && !fresh_reqs
                && rec.no_change_wait.as_ref().is_some_and(|w| {
                    w.decision_root_signature == sig && w.since_seq == rec.room_cursor
                })
            {
                return self.hold(
                    b,
                    Some(HoldReason::NoChangeWait),
                    "Council idle — no new decision; waiting for input or a linked result.",
                );
            }
            if !actionable
                && !fresh_stuck
                && !fresh_reqs
                && last
                    .discussion_event_id
                    .as_ref()
                    .is_some_and(|d| issued_set.contains(d.as_str()))
                && !last.had_substantive_contribution
            {
                let since = rec.room_cursor;
                self.update(b, |r| {
                    r.no_change_wait = Some(NoChangeWait {
                        decision_root_signature: sig,
                        since_seq: since,
                    })
                });
                return self.hold(
                    b,
                    Some(HoldReason::NoChangeWait),
                    "Council idle — no new decision; waiting for input or a linked result.",
                );
            }
            if work_in_flight && !actionable && !fresh_reqs {
                return self.hold(
                    b,
                    Some(HoldReason::WorkInFlight),
                    "Waiting for linked work result before a decision root.",
                );
            }
            let reason = if actionable {
                RootReason::Combined
            } else {
                RootReason::EpisodeSettledDecision
            };
            return self.emit_root(b, reason, ctx, latest_human);
        }
        // bounded with unresolved target
        if work_in_flight && !actionable && !fresh_reqs {
            return self.hold(b, Some(HoldReason::WorkInFlight), "Bounded episode; linked work in flight — waiting for a result rather than producing empty chat.");
        }
        let reason = if actionable {
            RootReason::Combined
        } else {
            RootReason::EpisodeBoundedContinuation
        };
        self.emit_root(b, reason, ctx, latest_human)
    }

    fn emit_root(
        &mut self,
        b: &Binding,
        reason: RootReason,
        ctx: &DecideCtx<'_>,
        latest_human_seq: i64,
    ) -> Decision {
        let rec = self.store.record(b).cloned().expect("record present");
        if ctx.rounds_left == Some(0) {
            let msg = format!(
                "round_limit: {} continuation rounds sent for this goal — holding. Pending triggers are kept; continue to allow more rounds.",
                self.rounds_used(b)
            );
            if rec.last_error.as_deref() != Some(msg.as_str()) {
                self.attend("round_limit", msg.clone());
                self.update(b, |r| r.last_error = Some(msg));
            }
            return Decision::Hold {
                reason: Some(HoldReason::RoundLimit),
            };
        }
        // A member whose turns keep failing for a reason only the owner can fix (credits, key) would fail again in the next round too:
        // keep the triggers, stop spending rounds, say why. (The log keeps flowing in, so a settled turn clears this by itself.)
        if let Some(h) = self.blocking_trouble(b) {
            let msg = format!(
                "member_trouble: {} cannot run ({}); {} turns failed in a row — holding the automatic rounds. Pending triggers are kept. Fix it in Hermes, then press Resume.",
                crate::digest::short_author(&h.member_id),
                h.class.label(),
                h.failures
            );
            if rec.last_error.as_deref() != Some(msg.as_str()) {
                self.attend("member_trouble", msg.clone());
                self.update(b, |r| r.last_error = Some(msg));
            }
            return Decision::Hold {
                reason: Some(HoldReason::MemberTrouble),
            };
        }
        let now_secs = self.clock.now_ms() as f64 / 1000.0;
        let stuck_now = stuck_unreleased(&rec, &stuck_all(&rec, ctx, now_secs));
        let open_reqs = crate::directive::open_requests(
            &ctx.catchup.events,
            &rec.chair_member_id,
            &rec.requests_told,
        );
        let mut source_ids: Vec<String> = rec
            .pending_terminals
            .iter()
            .map(|t| t.event_id.clone())
            .chain(
                rec.pending_board_events
                    .iter()
                    .map(|e| format!("board:{}:{}:{}", e.task_id, e.id, e.kind)),
            )
            .chain(
                stuck_now
                    .iter()
                    .map(|s| format!("{STUCK_SOURCE_PREFIX}{}", s.task_id)),
            )
            .chain(
                open_reqs
                    .iter()
                    .map(|q| format!("{REQUEST_SOURCE_PREFIX}{}", q.key())),
            )
            .collect();
        source_ids.sort();
        let tkey = TriggerKey {
            binding_lineage: b.lineage(),
            goal_id: rec.goal_id.clone(),
            reason,
            source_event_ids: source_ids,
            target_through_human_seq: latest_human_seq,
        };
        let events = &ctx.catchup.events;
        let skip = events.len().saturating_sub(8);
        let facts = RootFacts {
            open_requests: open_reqs
                .iter()
                .map(|q| RequestFact {
                    handle: q.handle.clone(),
                    seq: q.seq,
                    excerpt: q.excerpt.clone(),
                })
                .collect(),
            stuck: stuck_now
                .iter()
                .map(|s| StuckFact {
                    id: s.task_id.clone(),
                    assignee: s.assignee.clone(),
                    status: s.status.clone(),
                    age: crate::stuck::human_age(s.age_secs),
                    reason: s.reason.clone(),
                })
                .collect(),
            ask_convention: self.ask_convention,
            briefing_convention: self.briefing_convention,
            link_line: Some(rec.board.as_str())
                .filter(|b| !b.is_empty())
                .map(|bd| crate::root::link_line(&rec.goal_id, &b.room_id, bd)),
            recent_room_refs: events
                .iter()
                .skip(skip)
                .map(|e| RoomRef {
                    seq: e.seq,
                    event_id: e.event_id.clone(),
                    kind: e.kind.clone(),
                    actor: format!("{}:{}", e.actor.kind, e.actor.id),
                })
                .collect(),
            linked_tasks: ctx
                .tasks
                .iter()
                .filter_map(|(_, t)| t.as_ref())
                .map(|t| LinkedTask {
                    id: t.id.clone(),
                    status: t.status.clone(),
                    title: t.title.clone(),
                })
                .collect(),
            latest_chair_decision_ref: latest_chair_ref(events, &rec.chair_member_id),
            unresolved_question: continuation_question(
                reason,
                rec.target
                    .as_ref()
                    .is_some_and(|t| events.iter().any(|e| e.event_id == t.original_event_id)),
            ),
            pending_milestone_events: rec
                .pending_board_events
                .iter()
                .map(|e| format!("task {} {} (event {})", e.task_id, e.kind, e.id))
                .collect(),
        };
        let text = match build_root_text(&rec, &facts) {
            Ok(t) => t,
            Err(o) => {
                self.attend("overflow", format!("{o} Clarification or supported attachment handling is needed; nothing was truncated."));
                return self.hold(b, Some(HoldReason::Overflow), &o.to_string());
            }
        };
        let now = self.clock.now_ms();
        let (intent, is_new) = self.store.intent_for(&tkey, &text, now);
        if !is_new && intent.outcome == RootOutcome::Accepted {
            return self.hold(
                b,
                Some(HoldReason::OutstandingRoot),
                "Duplicate trigger for accepted intent; suppressed.",
            );
        }
        let i2 = intent.clone();
        self.update(b, |r| r.outstanding_root = Some(i2));
        Decision::Send(intent)
    }

    /// Record the result of `append_root` for `intent`.
    pub fn resolve_send(
        &mut self,
        b: &Binding,
        intent: &RootIntent,
        result: SendResult,
    ) -> Decision {
        match result {
            SendResult::Accepted {
                native_event_id,
                seq,
            } => {
                let nid = native_event_id.clone();
                self.store.update_intent(b, &intent.client_event_id, |i| {
                    i.outcome = RootOutcome::Accepted;
                    i.native_event_id = Some(nid.clone());
                    i.root_seq = Some(seq);
                });
                self.store.record_issued(b, &native_event_id);
                let told: Vec<String> = intent
                    .trigger_key
                    .source_event_ids
                    .iter()
                    .filter_map(|s| s.strip_prefix(STUCK_SOURCE_PREFIX).map(str::to_string))
                    .collect();
                let reqs_told: Vec<String> = intent
                    .trigger_key
                    .source_event_ids
                    .iter()
                    .filter_map(|s| s.strip_prefix(REQUEST_SOURCE_PREFIX).map(str::to_string))
                    .collect();
                self.update(b, |r| {
                    r.no_change_wait = None;
                    r.pending_terminals.clear();
                    r.pending_board_events.clear();
                    for k in reqs_told {
                        if !r.requests_told.contains(&k) {
                            r.requests_told.push(k);
                        }
                    }
                    for id in told {
                        if !r.stuck_notified.contains(&id) {
                            r.stuck_notified.push(id);
                        }
                    }
                });
                Decision::Send(intent.clone())
            }
            SendResult::Disabled => {
                self.store.update_intent(b, &intent.client_event_id, |i| {
                    if i.outcome != RootOutcome::Accepted {
                        i.outcome = RootOutcome::Refused;
                    }
                });
                self.update(b, |r| {
                    r.last_error = Some("d11_disabled: automatic appends are refused before any RPC — nothing was sent; the same intent is kept for a later authorized tick.".into())
                });
                self.attend(
                    "automation_disabled",
                    "Automated continuation sends are disabled: D11 identity consent and sandbox activation are separate owner approvals. Nothing was sent; the bridge keeps the same intent and does NOT claim an unconfirmed root.".into(),
                );
                Decision::Hold {
                    reason: Some(HoldReason::D11Disabled),
                }
            }
            SendResult::Uncertain(_) => {
                self.store.update_intent(b, &intent.client_event_id, |i| {
                    if i.outcome != RootOutcome::Accepted {
                        i.outcome = RootOutcome::Unknown;
                    }
                });
                self.update(b, |r| {
                    r.last_error =
                        Some("unknown_root_outcome: send uncertain — same intent kept".into())
                });
                self.attend(
                    "send_unknown",
                    format!("Could not confirm bridge root outcome — automatic appends are held. Same intent preserved (client {}).", intent.client_event_id),
                );
                Decision::Hold {
                    reason: Some(HoldReason::UnknownRootOutcome),
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinkageMarker {
    pub goal_id: String,
    pub room_id: String,
    pub board: String,
}

/// Exact machine line `Konklav-Link: {"v":1,...}` (NOT authority). First match only.
/// The pre-rename `Patch-Parliament-Link:` form is still read, so cards linked before the rename keep working.
pub fn parse_linkage_marker(body: &str) -> Option<LinkageMarker> {
    use regex::Regex;
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?m)^(?:Konklav|Patch-Parliament)-Link:\s*(\{.*\})\s*$").unwrap()
    });
    let cap = re.captures(body)?;
    let v: Value = serde_json::from_str(cap.get(1)?.as_str()).ok()?;
    if v.get("v") != Some(&Value::from(1)) {
        return None;
    }
    Some(LinkageMarker {
        goal_id: v.get("goal_id")?.as_str()?.to_string(),
        room_id: v.get("room_id")?.as_str()?.to_string(),
        board: v.get("board")?.as_str()?.to_string(),
    })
}

/// Prefix of the trigger-key source ids that stand for "this stuck card was told to the council".
const STUCK_SOURCE_PREFIX: &str = "stuck:";
/// Same for "this open Chair request was put to the council".
const REQUEST_SOURCE_PREFIX: &str = "req:";

/// Every enrolled card that is stuck right now (released or not).
fn stuck_all(
    rec: &BridgeRecord,
    ctx: &DecideCtx<'_>,
    now_secs: f64,
) -> Vec<crate::stuck::StuckCard> {
    ctx.tasks
        .iter()
        .filter(|(id, _)| rec.enrolled_task_ids.contains(id))
        .filter_map(|(_, t)| t.as_ref().and_then(|t| crate::stuck::assess(t, now_secs)))
        .collect()
}

/// The stuck cards the owner has not released.
fn stuck_unreleased(
    rec: &BridgeRecord,
    all: &[crate::stuck::StuckCard],
) -> Vec<crate::stuck::StuckCard> {
    all.iter()
        .filter(|s| !rec.released_cards.contains(&s.task_id))
        .cloned()
        .collect()
}

/// Is this Hermes pending action one the owner told the app to carry on without?
pub fn pending_is_ignored(action: &Value, ignored: &[String]) -> bool {
    action
        .get("task_id")
        .and_then(Value::as_str)
        .is_some_and(|t| ignored.iter().any(|i| i == t))
}
