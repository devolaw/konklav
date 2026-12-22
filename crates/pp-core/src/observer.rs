//! Read-only, change-gated observation (the plugin's `ReadObserver` + `observe` closure, pure part).
//! One observation = catch up the room (+board), read native status, and run a decision cycle ONLY
//! when the pending facts changed since the last attempted decision. Ingested cursors are not
//! decision receipts: `attempted_signature` is.
use crate::model::*;
use crate::ports::*;
use crate::runner::*;
use serde_json::json;

/// Base poll interval and cap — identical to the plugin (5 s doubling to 60 s).
pub const BASE_DELAY_MS: u64 = 5_000;
pub const MAX_DELAY_MS: u64 = 60_000;
/// Per-read deadline the daemon applies around port calls.
/// A healthy server measured 15-21 s per `groups.state` while the host was swapping (load ~300); 10 s made every read fail.
pub const READ_DEADLINE_MS: u64 = 60_000;

/// Delay before the next observation: `failures == 0` => base; backs off on consecutive failures.
pub fn next_delay_ms(failures: u32) -> u64 {
    let exp = failures.saturating_sub(1).min(16);
    MAX_DELAY_MS.min(BASE_DELAY_MS.saturating_mul(1u64 << exp))
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum ObserveOutcome {
    /// Room could not be reconciled to the tail; decisions are held.
    Incomplete,
    /// Nothing pending / disarmed / stopped: state saved, no decision attempted.
    Quiet,
    /// Decisions are not allowed for this process (ownership unverified).
    HeldOwnership,
    /// Linked tasks exist but the board view is unavailable: decisions held.
    HeldBoard,
    /// Native driver busy/blocked/pending/unknown: wait for an idle boundary.
    WaitingNative,
    /// Same facts as the last attempted decision: nothing re-attempted.
    Unchanged,
    /// A decision cycle ran.
    Decided(TickResult),
}

/// `gate_open` is part of the signature: opening the send gate is a change that must re-attempt a
/// previously REFUSED intent (same intent, no second mint), while polling with unchanged facts must not.
///
/// `stuck` is the ids of linked cards that are stuck right now and not released: a card going stuck (or recovering) is a change in the
/// facts even though no room or board event arrived, and the owner's release / wait-again choice is one too. Without them an unchanged
/// room would never be looked at again and the stuck card would hold it for good.
pub fn signature(
    key: &str,
    r: &BridgeRecord,
    gate_open: bool,
    stuck: &[String],
    open_reqs: &[String],
) -> String {
    let mut terms: Vec<&str> = r
        .pending_terminals
        .iter()
        .map(|t| t.event_id.as_str())
        .collect();
    terms.sort();
    let mut boards: Vec<i64> = r.pending_board_events.iter().map(|e| e.id).collect();
    boards.sort();
    let mut enrolled = r.enrolled_task_ids.clone();
    enrolled.sort();
    let mut stuck = stuck.to_vec();
    stuck.sort();
    let mut released = r.released_cards.clone();
    released.sort();
    let mut notified = r.stuck_notified.clone();
    notified.sort();
    let mut open_reqs = open_reqs.to_vec();
    open_reqs.sort();
    json!([
        key,
        terms,
        boards,
        r.latest_human_seq,
        r.latest_stop_seq,
        enrolled,
        gate_open,
        r.rounds_granted,
        stuck,
        released,
        notified,
        open_reqs
    ])
    .to_string()
}

fn allows_decisions(o: Ownership) -> bool {
    matches!(o, Ownership::FixtureSingle | Ownership::ProcessLock)
}

impl<C: Clock, R: RoomPort, B: BoardPort, P: Persist> Runner<C, R, B, P> {
    /// One observation pass. Never schedules members or tasks; only ever calls `tick()` (which is
    /// itself gated by the room port's send gate).
    pub async fn observe(&mut self, ownership: Ownership, gate_open: bool) -> ObserveOutcome {
        let b = self.binding().clone();
        if self.engine.record(&b).is_none() {
            return ObserveOutcome::Quiet;
        }
        if self.save_uncertain() {
            // A save that never confirmed: do not decide on state that may not be durable.
            self.persist_now();
            if self.save_uncertain() {
                return ObserveOutcome::Incomplete;
            }
        }
        let Some(caught) = self.catch_up().await else {
            return ObserveOutcome::Incomplete;
        };
        if !caught.complete {
            return ObserveOutcome::Incomplete;
        }
        let board = self.catch_up_board().await;
        let status = self.room().read_room_status().await;
        let Ok(st) = status else {
            return ObserveOutcome::Incomplete;
        };
        self.native_pending = parse_pending(
            &st.driver_status
                .as_ref()
                .map(|d| d.pending_actions.clone())
                .unwrap_or_default(),
        );
        let listed: Vec<(String, String)> = self
            .native_pending
            .iter()
            .map(|p| (p.kind.clone(), p.task_id.clone()))
            .collect();
        if !self
            .engine
            .skip_superseded_native(&b, &listed, &caught.events)
            .is_empty()
        {
            self.persist_now();
        }
        let Some(rec) = self.engine.record(&b).cloned() else {
            return ObserveOutcome::Quiet;
        };

        let key = observation_key(
            &b,
            "local",
            &st.room.authority_gateway_id,
            st.room.authority_epoch,
            &rec.board,
            &rec.goal_id,
        );
        let board_ok = board == BoardCatch::Complete;
        {
            let r = self.engine.store.record_mut(&b).expect("record");
            if r.observer.as_ref().is_none_or(|o| o.key != key) {
                r.observer = Some(ObservationCheckpoint {
                    observer_version: 1,
                    key: key.clone(),
                    attempted_signature: None,
                    disposition: Disposition::Pending,
                    intent_id: None,
                    room_status: PlaneStatus::Complete,
                    board_status: PlaneStatus::Unavailable,
                    ownership,
                });
            }
            let cp = r.observer.as_mut().unwrap();
            cp.room_status = PlaneStatus::Complete;
            cp.board_status = if board_ok {
                PlaneStatus::Complete
            } else {
                PlaneStatus::Unavailable
            };
            cp.ownership = ownership;
        }
        // Which waited-for cards are stuck right now (read from the board; the service reads the same cards after every pass anyway).
        let stuck: Vec<String> =
            if rec.armed && !rec.stop_hold && !rec.enrolled_task_ids.is_empty() && board_ok {
                let tasks = self.linked_tasks().await;
                self.engine
                    .stuck_view(&b, &tasks)
                    .into_iter()
                    .filter(|(_, released)| !released)
                    .map(|(s, _)| s.task_id)
                    .collect()
            } else {
                vec![]
            };
        let fresh_stuck = stuck.iter().any(|id| !rec.stuck_notified.contains(id));
        // Chair requests the asked member never answered (only looked at while a round boundary is waiting to be decided).
        let open_reqs: Vec<String> = if rec.pending_terminals.is_empty() {
            vec![]
        } else {
            crate::directive::open_requests(
                &caught.events,
                &rec.chair_member_id,
                &rec.requests_told,
            )
            .iter()
            .map(|q| q.key())
            .collect()
        };
        // A round that Hermes failed entirely (busy / restarting) is asked again after a pause: the clock bucket moves the signature so the
        // engine looks at it again; the engine itself enforces the pause and the retry limit.
        let mut open_reqs = open_reqs;
        if let Some(d) = rec
            .pending_terminals
            .iter()
            .rfind(|t| t.status == EpisodeStatus::Settled)
            .and_then(|t| t.discussion_event_id.as_deref())
        {
            if crate::health::transient_failed_round(&caught.events, d).is_some() {
                open_reqs.push(format!(
                    "retry:{}",
                    (self.engine.now_secs() / crate::health::TRANSIENT_RETRY_SECS) as i64
                ));
            }
        }
        let pending =
            rec.pending_terminals.len() + rec.pending_board_events.len() > 0 || fresh_stuck;
        if !rec.armed || rec.stop_hold || !pending {
            self.persist_now();
            return ObserveOutcome::Quiet;
        }
        if !rec.enrolled_task_ids.is_empty() && !board_ok {
            self.set_disposition(&b, Disposition::Held);
            return ObserveOutcome::HeldBoard;
        }
        if !allows_decisions(ownership) {
            self.set_disposition(&b, Disposition::Held);
            self.engine.push_attention(
                "ownership_unverified",
                "Another copy of this app may be in charge. Automatic rounds are on hold. Reading goes on.",
            );
            return ObserveOutcome::HeldOwnership;
        }
        let ds_busy = match &st.driver_status {
            None => true,
            Some(ds) => {
                ds.working
                    || ds.blocked
                    || ds
                        .pending_actions
                        .iter()
                        .any(|a| !crate::engine::pending_is_ignored(a, &rec.ignored_native_tasks))
            }
        };
        if ds_busy {
            self.persist_now();
            return ObserveOutcome::WaitingNative;
        }
        let sig = signature(&key, &rec, gate_open, &stuck, &open_reqs);
        if rec
            .observer
            .as_ref()
            .and_then(|o| o.attempted_signature.as_ref())
            == Some(&sig)
        {
            return ObserveOutcome::Unchanged;
        }
        let result = self.tick().await;
        // A decision that could not read the room or board (timeout, host under load) decided NOTHING: do not remember it as attempted,
        // or every later poll would say "unchanged" and the room would stay frozen until some other fact moved.
        if matches!(
            result.hold,
            Some(HoldReason::CatchingUp | HoldReason::BoardGap | HoldReason::TickAborted)
        ) && result.appended.is_none()
        {
            self.persist_now();
            return ObserveOutcome::Incomplete;
        }
        if let Some(r) = self.engine.store.record_mut(&b) {
            let disposition = match (&r.outstanding_root, r.disarm_reason) {
                (Some(o), _) if o.outcome == RootOutcome::Refused => Disposition::Refused,
                (_, Some(DisarmReason::ChairDone)) => Disposition::Fulfilled,
                (Some(_), _) => Disposition::IntentLinked,
                _ => Disposition::Held,
            };
            let intent = r
                .outstanding_root
                .as_ref()
                .map(|o| o.client_event_id.clone());
            if let Some(cp) = r.observer.as_mut() {
                cp.attempted_signature = Some(sig);
                cp.disposition = disposition;
                cp.intent_id = intent;
            }
        }
        self.persist_now();
        ObserveOutcome::Decided(result)
    }

    fn set_disposition(&mut self, b: &Binding, d: Disposition) {
        if let Some(cp) = self
            .engine
            .store
            .record_mut(b)
            .and_then(|r| r.observer.as_mut())
        {
            cp.disposition = d;
        }
        self.persist_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use crate::sim::*;
    use crate::store::Store;
    use crate::testutil::binding;

    const CHAIR: &str = "mbchair00000000000001";
    const EM: &str = "mbpeer0000000000000001";
    type R = Runner<TestClock, FakeRoom, FakeBoard, MemPersist>;

    fn setup() -> (R, FakeRoom, FakeBoard, MemPersist) {
        let room = FakeRoom::new("room-1");
        let board = FakeBoard::default();
        let persist = MemPersist::default();
        let r = Runner::new(
            Engine::new(Store::empty(), TestClock::new()),
            binding(),
            room.clone(),
            Some(board.clone()),
            persist.clone(),
        );
        (r, room, board, persist)
    }

    #[test]
    fn backoff_schedule_matches_the_plugin() {
        let d: Vec<u64> = (0..8).map(next_delay_ms).collect();
        assert_eq!(
            d,
            vec![5_000, 5_000, 10_000, 20_000, 40_000, 60_000, 60_000, 60_000]
        );
        assert_eq!(next_delay_ms(u32::MAX), 60_000);
    }

    #[tokio::test]
    async fn unchanged_facts_decide_once_not_every_poll() {
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.settle("settled", &[(EM, "no decision")]);
        let first = r.observe(Ownership::ProcessLock, true).await;
        assert!(
            matches!(first, ObserveOutcome::Decided(ref t) if t.appended.is_some()),
            "{first:?}"
        );
        assert_eq!(room.send_count(), 1);
        for _ in 0..5 {
            let o = r.observe(Ownership::ProcessLock, true).await;
            assert!(!matches!(o, ObserveOutcome::Decided(_)), "{o:?}");
        }
        assert_eq!(room.send_count(), 1, "polling never re-sends");
    }

    const STRANDED: (&str, &str, &str, i64) = (
        "stranded_in_ready",
        "critical",
        "Ready for 17.6h with no worker",
        63376,
    );

    #[tokio::test]
    async fn the_observer_wakes_an_idle_room_once_when_a_waited_for_card_turns_stuck() {
        let (mut r, room, board, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.with(|s| s.driver.working = false);
        board.add_task("t1", "fixture-board", "x", "ready");
        r.engine.enroll_tasks(&binding(), &["t1".into()]);
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Quiet,
            "healthy card, nothing pending"
        );
        board.set_diagnostic("t1", STRANDED.0, STRANDED.1, STRANDED.2, STRANDED.3);
        let o = r.observe(Ownership::ProcessLock, true).await;
        assert!(
            matches!(o, ObserveOutcome::Decided(ref t) if t.appended.as_ref().is_some_and(|i| i.reason == RootReason::StuckWork)),
            "{o:?}"
        );
        assert_eq!(room.send_count(), 1);
        for _ in 0..3 {
            let o = r.observe(Ownership::ProcessLock, true).await;
            assert!(!matches!(o, ObserveOutcome::Decided(_)), "told once: {o:?}");
        }
        assert_eq!(room.send_count(), 1);
    }

    #[tokio::test]
    async fn a_hold_for_a_card_is_decided_again_when_the_card_turns_stuck_and_when_the_owner_releases_it(
    ) {
        // (the facts the old signature looked at do not change in either case)
        let (mut r, room, board, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        board.add_task("t1", "fixture-board", "x", "ready");
        board.add_task("t2", "fixture-board", "x", "ready");
        r.engine
            .enroll_tasks(&binding(), &["t1".into(), "t2".into()]);
        room.settle("bounded", &[(EM, "waiting")]);
        let o = r.observe(Ownership::ProcessLock, true).await;
        assert!(
            matches!(o, ObserveOutcome::Decided(ref t) if t.hold == Some(HoldReason::WorkInFlight)),
            "{o:?}"
        );
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Unchanged
        );
        // both cards go stuck: the held round is released
        board.set_diagnostic("t1", STRANDED.0, STRANDED.1, STRANDED.2, STRANDED.3);
        board.set_diagnostic("t2", STRANDED.0, STRANDED.1, STRANDED.2, STRANDED.3);
        let o = r.observe(Ownership::ProcessLock, true).await;
        assert!(
            matches!(o, ObserveOutcome::Decided(ref t) if t.appended.is_some()),
            "{o:?}"
        );
    }

    #[tokio::test]
    async fn releasing_a_card_makes_the_observer_decide_again() {
        let (mut r, room, board, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        board.add_task("t1", "fixture-board", "x", "ready");
        r.engine.enroll_tasks(&binding(), &["t1".into()]);
        room.settle("bounded", &[(EM, "waiting")]);
        let o = r.observe(Ownership::ProcessLock, true).await;
        assert!(
            matches!(o, ObserveOutcome::Decided(ref t) if t.hold == Some(HoldReason::WorkInFlight)),
            "{o:?}"
        );
        assert!(r.release_card("t1", true));
        let o = r.observe(Ownership::ProcessLock, true).await;
        assert!(
            matches!(o, ObserveOutcome::Decided(ref t) if t.appended.is_some()),
            "a released card no longer holds the round: {o:?}"
        );
    }

    #[test]
    fn the_signature_moves_with_stuck_cards_release_choices_and_open_requests() {
        let r = crate::testutil::record("g1", "m");
        let base = signature("k", &r, true, &[], &[]);
        assert_ne!(base, signature("k", &r, true, &["t1".into()], &[]));
        assert_ne!(base, signature("k", &r, true, &[], &["e1:m-x".into()]));
        let mut released = r.clone();
        released.released_cards.push("t1".into());
        assert_ne!(base, signature("k", &released, true, &[], &[]));
        let mut told = r.clone();
        told.stuck_notified.push("t1".into());
        assert_ne!(base, signature("k", &told, true, &[], &[]));
        assert_eq!(
            base,
            signature("k", &r, true, &[], &[]),
            "unchanged facts, unchanged signature"
        );
    }

    #[tokio::test]
    async fn a_decision_that_could_not_read_the_room_is_retried_not_remembered_as_attempted() {
        // found live: the host was swapping, groups.state timed out inside the decision, and the failed attempt was stored as the attempted
        // signature, so every later poll said "unchanged" and the room stayed frozen for a day.
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.settle("settled", &[(EM, "no decision")]);
        let reads = room.with(|s| s.status_reads);
        room.with(|s| s.fail_status_on_read = Some(reads + 2)); // observe's own read works, tick's read fails
        let first = r.observe(Ownership::ProcessLock, true).await;
        assert_eq!(first, ObserveOutcome::Incomplete, "{first:?}");
        assert!(
            r.record()
                .unwrap()
                .observer
                .as_ref()
                .unwrap()
                .attempted_signature
                .is_none(),
            "a failed read is not an attempt"
        );
        let again = r.observe(Ownership::ProcessLock, true).await;
        assert!(
            matches!(again, ObserveOutcome::Decided(ref t) if t.appended.is_some()),
            "the next poll decides: {again:?}"
        );
        assert_eq!(room.send_count(), 1);
    }

    #[tokio::test]
    async fn a_set_aside_turn_whose_member_has_since_spoken_is_skipped_by_itself_and_one_that_is_still_open_is_not(
    ) {
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.defer_turn(EM, "dtask:old");
        room.settle("settled", &[(EM, "spoke after being set aside")]);
        room.defer_turn(CHAIR, "dtask:open"); // the Chair has not spoken since
        let _ = r.observe(Ownership::ProcessLock, true).await;
        let ignored = r.record().unwrap().ignored_native_tasks.clone();
        assert_eq!(
            ignored,
            vec!["dtask:old".to_string()],
            "only the moot one is skipped"
        );
        let waiting: Vec<String> = r.native_pending().into_iter().map(|p| p.task_id).collect();
        assert_eq!(
            waiting,
            vec!["dtask:open".to_string()],
            "the open one still asks the owner"
        );
    }

    #[tokio::test]
    async fn unverified_ownership_reads_but_never_decides_or_sends() {
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.settle("settled", &[(EM, "no decision")]);
        assert_eq!(
            r.observe(Ownership::Unverified, true).await,
            ObserveOutcome::HeldOwnership
        );
        assert_eq!(room.send_count(), 0);
        let rec = r.record().unwrap();
        assert_eq!(
            rec.observer.as_ref().unwrap().disposition,
            Disposition::Held
        );
        assert_eq!(
            rec.observer.as_ref().unwrap().ownership,
            Ownership::Unverified
        );
        assert!(r
            .engine
            .drain_attention()
            .iter()
            .any(|a| a.kind == "ownership_unverified"));
    }

    #[tokio::test]
    async fn closed_send_gate_makes_a_refused_attempt_and_polling_does_not_retry_it() {
        let (mut r, room, _b, _p) = setup();
        room.with(|s| s.allow_live_sends = false);
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.settle("settled", &[(EM, "nothing")]);
        let o = r.observe(Ownership::ProcessLock, false).await;
        assert!(
            matches!(o, ObserveOutcome::Decided(ref t) if t.hold == Some(HoldReason::D11Disabled)),
            "{o:?}"
        );
        assert_eq!(
            r.record().unwrap().observer.as_ref().unwrap().disposition,
            Disposition::Refused
        );
        assert_eq!(
            r.observe(Ownership::ProcessLock, false).await,
            ObserveOutcome::Unchanged
        );
        // Opening the gate is a change: the SAME refused intent is attempted once, not re-minted.
        let cid = r
            .record()
            .unwrap()
            .outstanding_root
            .clone()
            .unwrap()
            .client_event_id;
        room.with(|s| s.allow_live_sends = true);
        let o = r.observe(Ownership::ProcessLock, true).await;
        assert!(
            matches!(o, ObserveOutcome::Decided(ref t) if t.appended.as_ref().is_some_and(|i| i.client_event_id == cid)),
            "{o:?}"
        );
        assert_eq!(room.send_count(), 1);
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Quiet,
            "consumed: nothing pending"
        );
    }

    #[tokio::test]
    async fn native_work_in_progress_waits_for_an_idle_boundary() {
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.settle("settled", &[(EM, "x")]);
        room.with(|s| s.driver.working = true);
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::WaitingNative
        );
        room.with(|s| s.driver.working = false);
        assert!(matches!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Decided(_)
        ));
    }

    #[tokio::test]
    async fn a_stalled_member_turn_is_reported_and_one_confirmed_retry_lets_the_room_go_on() {
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.settle("settled", &[(EM, "x")]);
        room.with(|s| {
            s.driver.pending_actions = vec![json!({"kind": "retry", "task_id": "dtask:abc"})]
        });
        // Hermes lists a deferred turn: the app holds (no root into it) and says what is waiting
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::WaitingNative
        );
        assert_eq!(
            r.native_pending(),
            vec![NativePending {
                kind: "retry".into(),
                task_id: "dtask:abc".into()
            }]
        );
        assert_eq!(room.send_count(), 0);
        // only what Hermes listed can be retried; nothing is sent for anything else
        assert_eq!(r.retry_native("dtask:other").await, RetryNative::NotListed);
        assert!(room.with(|s| s.retry_calls.is_empty()));
        // a refused retry reports the reason and keeps the list
        room.with(|s| s.fail_retry = true);
        assert_eq!(
            r.retry_native("dtask:abc").await,
            RetryNative::Failed("retry refused (fixture)".into())
        );
        room.with(|s| s.fail_retry = false);
        // the real one
        assert_eq!(r.retry_native("dtask:abc").await, RetryNative::Retried);
        assert_eq!(
            room.with(|s| s.retry_calls.clone()),
            vec!["dtask:abc".to_string()]
        );
        assert!(r.native_pending().is_empty());
        // Hermes now lists nothing waiting, so the held work (the settled episode) is decided on the next look
        assert!(matches!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Decided(_)
        ));
        // a second click on the same task is harmless
        assert_eq!(r.retry_native("dtask:abc").await, RetryNative::NotListed);
        assert_eq!(room.with(|s| s.retry_calls.len()), 1);
    }

    #[tokio::test]
    async fn carrying_on_without_a_stalled_turn_releases_the_hold_without_touching_hermes_and_can_be_undone(
    ) {
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.settle("settled", &[(EM, "x")]);
        room.with(|s| {
            s.driver.pending_actions = vec![
                json!({"kind": "retry", "task_id": "dtask:abc"}),
                json!({"kind": "approval", "task_id": "dtask:appr"}),
            ]
        });
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::WaitingNative
        );
        // only a turn Hermes lists as a stalled `retry` can be chosen; nothing else
        assert!(!r.ignore_native("dtask:nope", true));
        assert!(
            !r.ignore_native("dtask:appr", true),
            "an approval request is a real decision, never skipped"
        );
        assert!(r.ignore_native("dtask:abc", true));
        // the approval still holds the room
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::WaitingNative
        );
        assert_eq!(
            r.native_pending()
                .iter()
                .map(|p| p.task_id.as_str())
                .collect::<Vec<_>>(),
            vec!["dtask:appr"]
        );
        assert_eq!(r.native_ignored(), vec!["dtask:abc".to_string()]);
        // once the approval is gone, the ignored stalled turn alone no longer holds the room
        room.with(|s| {
            s.driver.pending_actions = vec![json!({"kind": "retry", "task_id": "dtask:abc"})]
        });
        assert!(matches!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Decided(_)
        ));
        assert!(
            room.with(|s| s.retry_calls.is_empty() && s.stop_calls == 0),
            "nothing was written to Hermes"
        );
        assert!(r.native_pending().is_empty());
        // the choice is persisted with the record and can be undone
        assert_eq!(
            r.record().unwrap().ignored_native_tasks,
            vec!["dtask:abc".to_string()]
        );
        assert!(r.ignore_native("dtask:abc", false));
        assert_eq!(r.native_pending().len(), 1);
        assert!(r.record().unwrap().ignored_native_tasks.is_empty());
    }

    #[tokio::test]
    async fn retry_is_refused_before_any_call_where_sends_are_not_enabled() {
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.with(|s| {
            s.allow_live_sends = false;
            s.driver.pending_actions = vec![json!({"kind": "retry", "task_id": "dtask:abc"})];
        });
        r.observe(Ownership::ProcessLock, false).await;
        assert_eq!(r.retry_native("dtask:abc").await, RetryNative::Disabled);
        assert!(room.with(|s| s.retry_calls.is_empty()));
    }

    #[tokio::test]
    async fn partial_room_read_is_incomplete_and_decides_nothing() {
        let (mut r, room, _b, _p) = setup();
        r.arm(CHAIR, "fixture-board", None).await;
        room.with(|s| s.page_size = 1);
        for i in 0..60 {
            room.human(&format!("n{i}"));
        }
        room.settle("settled", &[(EM, "x")]);
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Incomplete
        );
        assert_eq!(room.send_count(), 0);
    }

    #[tokio::test]
    async fn linked_tasks_with_unavailable_board_hold_instead_of_deciding() {
        let (mut r, room, board, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        r.engine.enroll_tasks(&binding(), &["t1".into()]);
        room.settle("settled", &[(EM, "x")]);
        board.set_fail(true);
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::HeldBoard
        );
        assert_eq!(room.send_count(), 0);
    }

    #[tokio::test]
    async fn disarmed_or_nothing_pending_is_quiet() {
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Quiet,
            "nothing pending"
        );
        room.settle("settled", &[(EM, "x")]);
        r.pause();
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Quiet,
            "paused: immediate"
        );
        assert_eq!(room.send_count(), 0);
    }

    #[tokio::test]
    async fn authority_change_resets_the_checkpoint_key() {
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.settle("settled", &[(EM, "x")]);
        r.observe(Ownership::Unverified, true).await;
        let k1 = r.record().unwrap().observer.clone().unwrap().key;
        // A new authority epoch is a hard error for catch-up (no cursor reset) => Incomplete, key untouched.
        room.with(|s| s.authority.epoch = 2);
        assert_eq!(
            r.observe(Ownership::Unverified, true).await,
            ObserveOutcome::Incomplete
        );
        assert_eq!(r.record().unwrap().observer.clone().unwrap().key, k1);
    }

    #[tokio::test]
    async fn failed_save_blocks_decisions_until_durable() {
        let (mut r, room, _b, persist) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.settle("settled", &[(EM, "x")]);
        persist.fail_saves(true);
        r.pause();
        if let Some(x) = r.engine.store.record_mut(&binding()) {
            x.armed = true;
        }
        assert!(r.save_uncertain());
        assert_eq!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Incomplete
        );
        assert_eq!(room.send_count(), 0);
        persist.fail_saves(false);
        assert!(matches!(
            r.observe(Ownership::ProcessLock, true).await,
            ObserveOutcome::Decided(_)
        ));
    }

    #[tokio::test]
    async fn silent_root_episode_goes_idle_without_spinning_under_observation() {
        let (mut r, room, _b, _p) = setup();
        let m = room.human("target");
        r.arm(CHAIR, "fixture-board", Some(m)).await;
        room.settle("settled", &[(EM, "(pass)")]);
        assert!(
            matches!(r.observe(Ownership::ProcessLock, true).await, ObserveOutcome::Decided(ref t) if t.appended.is_some())
        );
        room.settle("settled", &[]);
        let o = r.observe(Ownership::ProcessLock, true).await;
        assert!(
            matches!(o, ObserveOutcome::Decided(ref t) if t.hold == Some(HoldReason::NoChangeWait)),
            "{o:?}"
        );
        for _ in 0..4 {
            r.observe(Ownership::ProcessLock, true).await;
        }
        assert_eq!(room.send_count(), 1);
    }
}
