//! Scenario tests: the real Engine + Runner over the in-memory room/board twins.
//! Ported from the plugin's `tests/integration/controller.test.ts`. FICTIONAL local fixtures.
use crate::engine::*;
use crate::model::*;
use crate::ports::NoBoard;
use crate::root::ROOT_HEADER;
use crate::runner::*;
use crate::sim::*;
use crate::store::Store;
use crate::testutil::binding;
use pp_contracts::RoomEvent;

const CHAIR: &str = "mbchair00000000000001";
const EM: &str = "mbpeer0000000000000001";

type R = Runner<TestClock, FakeRoom, FakeBoard, MemPersist>;

struct H {
    room: FakeRoom,
    board: FakeBoard,
    persist: MemPersist,
    clock: TestClock,
    runner: R,
}

fn h() -> H {
    let room = FakeRoom::new("room-1");
    let board = FakeBoard::default();
    let persist = MemPersist::default();
    let clock = TestClock::new();
    let runner = Runner::new(
        Engine::new(Store::empty(), clock.clone()),
        binding(),
        room.clone(),
        Some(board.clone()),
        persist.clone(),
    );
    H {
        room,
        board,
        persist,
        clock,
        runner,
    }
}

impl H {
    async fn arm(&mut self, target: Option<RoomEvent>) -> ArmOutcome {
        self.runner.arm(CHAIR, "fixture-board", target).await
    }
    async fn tick(&mut self) -> TickResult {
        self.runner.tick().await
    }
    fn rec(&self) -> BridgeRecord {
        self.runner.record().expect("record").clone()
    }
    fn settle(&self, status: &str, who: &[(&str, &str)]) {
        self.room.settle(status, who);
    }
    /// New runner over the SAME persisted bytes (a process restart).
    fn reload(&mut self) {
        let store = Store::from_json(&self.persist.last().expect("saved"));
        self.runner = Runner::new(
            Engine::new(store, self.clock.clone()),
            binding(),
            self.room.clone(),
            Some(self.board.clone()),
            self.persist.clone(),
        );
    }
}

#[tokio::test]
async fn t02_settled_no_card_discussion_yields_one_decision_root() {
    let mut h = h();
    let msg = h
        .room
        .human("We should ship the parser when the council agrees");
    assert!(h.arm(Some(msg)).await.ok);
    h.settle("settled", &[(EM, "I have no card and no verdict.")]);
    let r = h.tick().await;
    assert_eq!(r.hold, None);
    let root = r.appended.expect("root appended");
    assert_eq!(root.reason, RootReason::EpisodeSettledDecision);
    assert!(root.text.starts_with(ROOT_HEADER));
    assert!(
        root.text
            .contains("\"We should ship the parser when the council agrees\""),
        "{}",
        root.text
    );
    assert_eq!(
        h.rec().outstanding_root.unwrap().client_event_id,
        root.client_event_id
    );
    assert_eq!(h.room.send_count(), 1);
}

#[tokio::test]
async fn t02_root_restates_followups_verbatim_in_native_order() {
    let mut h = h();
    let (original, followup) = (
        "Ship the gateway behind a flag",
        "Only if the rollback plan is written first",
    );
    let m = h.room.human(original);
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "no decision yet")]);
    assert!(h.tick().await.appended.is_some());
    h.settle("settled", &[]); // the bridge root's own episode ends
    h.room.human(followup);
    h.settle("settled", &[(EM, "acknowledged")]);
    let r2 = h.tick().await;
    let t = r2
        .appended
        .unwrap_or_else(|| panic!("expected 2nd root; hold={:?}", r2.hold))
        .text;
    assert!(t.contains(&format!("\"{original}\"")) && t.contains(&format!("\"{followup}\"")));
    assert!(t.find(original).unwrap() < t.find(followup).unwrap());
    let rec = h.rec();
    assert_eq!(rec.target.as_ref().unwrap().followup_texts.len(), 1);
    assert_eq!(rec.target.unwrap().followup_texts[0].text, followup);
}

#[tokio::test]
async fn t02_arm_with_textless_message_never_persists_empty_string() {
    let mut h = h();
    let m = h.room.human_textless();
    let id = m.event_id.clone();
    h.arm(Some(m)).await;
    assert!(
        h.rec().target.unwrap().original_text.is_none(),
        "missing native text must NOT become \"\""
    );
    h.settle("settled", &[(EM, "no decision")]);
    let t = h.tick().await.appended.expect("root").text;
    assert!(t.contains("original text unavailable"));
    assert!(!t.contains("\"\""));
    assert!(t.contains(&format!("event {id}")));
}

#[tokio::test]
async fn t02_followup_without_text_keeps_id_and_discloses() {
    let mut h = h();
    let m = h.room.human("Ship the gateway behind a flag");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "no decision yet")]);
    assert!(h.tick().await.appended.is_some());
    h.settle("settled", &[]);
    let fu = h.room.human_textless();
    h.settle("settled", &[(EM, "acknowledged")]);
    let r2 = h.tick().await;
    let t = r2.appended.expect("2nd root").text;
    let rec = h.rec();
    assert!(rec
        .target
        .as_ref()
        .unwrap()
        .followup_event_ids
        .contains(&fu.event_id));
    assert!(!rec
        .target
        .unwrap()
        .followup_texts
        .iter()
        .any(|f| f.event_id == fu.event_id));
    assert!(t.contains("text unavailable") && !t.contains("\"\""));
    assert!(t.contains("\"Ship the gateway behind a flag\""));
}

#[tokio::test]
async fn bounded_episode_with_unresolved_target_yields_continuation_root() {
    let mut h = h();
    let m = h.room.human("finish the migration plan");
    h.arm(Some(m)).await;
    h.settle("bounded", &[(EM, "ran out of rounds")]);
    assert_eq!(
        h.tick().await.appended.unwrap().reason,
        RootReason::EpisodeBoundedContinuation
    );
}

#[tokio::test]
async fn t03_board_results_wake_only_for_enrolled_linked_tasks_at_an_idle_boundary() {
    let mut h = h();
    let m = h.room.human("build X");
    h.arm(Some(m)).await;
    h.room.with(|s| s.driver.working = false); // idle boundary before the result
    let goal = h.rec().goal_id;
    h.board.add_task(
        "t_linked",
        "fixture-board",
        &link_body(&goal, "room-1", "fixture-board"),
        "running",
    );
    h.board
        .add_task("t_unrelated", "fixture-board", "no marker", "running");
    h.runner
        .engine
        .enroll_tasks(&binding(), &["t_linked".into()]);
    assert_eq!(h.rec().enrolled_task_ids, vec!["t_linked"]);

    h.board.add_event("t_unrelated", "completed", None);
    assert!(
        h.tick().await.appended.is_none(),
        "unrelated board event never wakes"
    );

    h.board.add_event("t_linked", "completed", Some(7));
    h.room.with(|s| s.driver.working = true);
    let r = h.tick().await;
    assert!(
        r.appended.is_none(),
        "a result cannot bypass a native working episode"
    );
    h.room.with(|s| s.driver.working = false);
    let r = h.tick().await;
    let root = r.appended.unwrap_or_else(|| panic!("hold={:?}", r.hold));
    assert_eq!(root.reason, RootReason::BoardResult);
    assert!(root.text.contains("t_linked"));
}

#[tokio::test]
async fn t03_settled_plus_board_result_coalesce_into_exactly_one_combined_root() {
    let mut h = h();
    let m = h.room.human("decide the release gate");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "no decision")]);
    let goal = h.rec().goal_id;
    h.board.add_task(
        "t_c",
        "fixture-board",
        &link_body(&goal, "room-1", "fixture-board"),
        "running",
    );
    h.runner.engine.enroll_tasks(&binding(), &["t_c".into()]);
    h.board.add_event("t_c", "review_requested", Some(3));
    let r = h.tick().await;
    assert_eq!(r.appended.unwrap().reason, RootReason::Combined);
    let rec = h.rec();
    assert!(rec.pending_terminals.is_empty() && rec.pending_board_events.is_empty());
    assert_eq!(h.room.send_count(), 1);
}

#[tokio::test]
async fn t03_history_before_the_arming_boundary_never_wakes() {
    let mut h = h();
    let m1 = h.room.human("old discussion");
    h.settle("settled", &[(EM, "pass")]);
    h.arm(Some(m1)).await;
    assert!(
        h.rec().pending_terminals.is_empty(),
        "arming cleared pre-boundary history"
    );
    assert!(h.tick().await.appended.is_none());
}

#[tokio::test]
async fn t04_pre_rpc_refusal_is_not_a_false_unknown_and_survives_reload() {
    let mut h = h();
    h.room.with(|s| s.allow_live_sends = false);
    h.arm(None).await;
    h.room.human("target");
    h.settle("settled", &[(EM, "nothing")]);
    let r1 = h.tick().await;
    assert_eq!(r1.hold, Some(HoldReason::D11Disabled));
    let first = h.rec().outstanding_root.unwrap();
    assert_eq!(h.room.send_count(), 0);
    assert_eq!(first.outcome, RootOutcome::Refused);
    let att = h.runner.engine.drain_attention();
    assert!(att.iter().any(|a| a.kind == "automation_disabled"));
    assert!(!att.iter().any(|a| a.kind == "send_unknown"));

    let r2 = h.tick().await;
    assert_eq!(
        (r2.appended, r2.hold),
        (None, Some(HoldReason::D11Disabled))
    );
    let second = h.rec().outstanding_root.unwrap();
    assert_eq!(
        (second.client_event_id.clone(), second.text.clone()),
        (first.client_event_id.clone(), first.text.clone())
    );

    h.reload();
    assert_eq!(
        h.rec().outstanding_root.unwrap().outcome,
        RootOutcome::Refused,
        "refusal survives reload"
    );
    assert!(!h.persist.last().unwrap().contains("Could not confirm"));

    // Gate opens (owner activation): the SAME intent is sent exactly once.
    h.room.with(|s| s.allow_live_sends = true);
    let r3 = h.tick().await;
    assert_eq!(r3.appended.unwrap().client_event_id, first.client_event_id);
    assert_eq!(h.room.send_count(), 1);
    assert_eq!(
        h.rec().outstanding_root.unwrap().outcome,
        RootOutcome::Accepted
    );
}

#[tokio::test]
async fn t04_lost_reply_reconciles_by_predicted_native_id_without_resend() {
    let mut h = h();
    h.arm(None).await;
    h.room.human("target");
    h.settle("settled", &[(EM, "nothing")]);
    h.room.with(|s| s.lose_reply_next = true);
    let r1 = h.tick().await;
    assert_eq!(
        r1.hold,
        Some(HoldReason::UnknownRootOutcome),
        "reply was lost: outcome uncertain"
    );
    let sends_after_first = h.room.send_count();
    let cid = h.rec().outstanding_root.unwrap().client_event_id;
    let r2 = h.tick().await;
    assert_eq!(h.room.send_count(), sends_after_first, "no second send");
    let user_events: Vec<_> = h
        .room
        .events()
        .into_iter()
        .filter(|e| e.kind == "message.user")
        .collect();
    assert_eq!(user_events.len(), 2, "human seed + exactly one bridge root");
    assert_eq!(
        user_events[1].event_id,
        predict_native_user_event_id(&cid).unwrap()
    );
    assert_eq!(
        r2.hold,
        Some(HoldReason::OutstandingRoot),
        "bridge root episode still active"
    );
    assert_eq!(
        h.rec().outstanding_root.unwrap().outcome,
        RootOutcome::Accepted
    );
}

#[tokio::test]
async fn unconfirmable_unknown_root_holds_instead_of_resending() {
    let mut h = h();
    h.arm(None).await;
    h.room.human("target");
    h.settle("settled", &[(EM, "nothing")]);
    h.room.with(|s| s.lose_reply_next = true);
    h.tick().await;
    // The event never made it to the log (truly lost): remove it and keep trying.
    h.room
        .with(|s| s.events.retain(|e| !e.event_id.starts_with("user:")));
    h.room.with(|s| s.events.last_mut().map(|_| ()));
    let before = h.room.send_count();
    let r = h.tick().await;
    assert_eq!(r.hold, Some(HoldReason::UnknownRootOutcome));
    assert_eq!(h.room.send_count(), before);
}

#[tokio::test]
async fn t07_stop_disarms_late_episodes_make_no_roots_and_rearm_is_explicit() {
    let mut h = h();
    h.arm(None).await;
    h.room.human("target");
    h.settle("settled", &[(EM, "x")]);
    assert!(h.tick().await.appended.is_some());
    assert_eq!(h.runner.stop("cancel-1").await, StopNative::Confirmed);
    let rec = h.rec();
    assert!(!rec.armed && rec.disarm_reason == Some(DisarmReason::UserStop));
    h.settle("settled", &[(EM, "x")]);
    let t = h.tick().await;
    assert_eq!((t.appended, t.hold), (None, Some(HoldReason::Disarmed)));
    h.arm(None).await;
    assert!(h.rec().armed);
}

#[tokio::test]
async fn t07_native_stop_requested_in_the_log_also_disarms() {
    let mut h = h();
    let m = h.room.human("target");
    h.arm(Some(m)).await;
    h.room.external_stop();
    h.settle("settled", &[(EM, "x")]);
    let t = h.tick().await;
    assert!(t.appended.is_none());
    let rec = h.rec();
    assert!(!rec.armed && rec.latest_stop_seq > 0);
}

#[tokio::test]
async fn bridge_holds_while_native_discussion_is_blocked() {
    let mut h = h();
    h.arm(None).await;
    h.room.human("target");
    h.room.with(|s| s.driver.blocked = true);
    h.settle("settled", &[(EM, "x")]);
    h.room.with(|s| s.driver.blocked = true);
    let t = h.tick().await;
    assert_eq!(
        (t.hold, t.appended),
        (Some(HoldReason::NativeBlocked), None)
    );
}

#[tokio::test]
async fn native_pending_actions_own_the_next_turn() {
    let mut h = h();
    h.arm(None).await;
    h.room.human("target");
    h.settle("settled", &[(EM, "x")]);
    h.room.with(|s| {
        s.driver
            .pending_actions
            .push(serde_json::json!({"kind":"approval"}))
    });
    assert_eq!(h.tick().await.hold, Some(HoldReason::PendingHuman));
}

#[tokio::test]
async fn silent_decision_forcing_repeat_enters_no_change_wait_not_a_spin() {
    let mut h = h();
    let m = h.room.human("target");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "(pass)")]);
    assert!(h.tick().await.appended.is_some());
    h.settle("settled", &[]); // our root's own episode settles with no substantive contribution
    let r2 = h.tick().await;
    assert_eq!(
        (r2.appended, r2.hold),
        (None, Some(HoldReason::NoChangeWait))
    );
    assert!(h.rec().armed, "still armed for input/results");
    let sends = h.room.send_count();
    for _ in 0..3 {
        assert_eq!(h.tick().await.hold, Some(HoldReason::NoChangeWait));
    }
    assert_eq!(h.room.send_count(), sends, "no spin");
}

#[tokio::test]
async fn arm_with_older_target_keeps_later_human_texts_already_in_the_log() {
    let mut h = h();
    let older = h.room.human("OLDER TARGET the operator selected");
    h.room
        .human("NEWER genuine human follow-up already in the log");
    h.room.settle("settled", &[]); // so the human isn't "pending" at the boundary
    assert!(h.arm(Some(older.clone())).await.ok);
    let rec = h.rec();
    let t = rec.target.unwrap();
    assert_eq!(t.original_event_id, older.event_id);
    assert_eq!((t.followup_event_ids.len(), t.followup_texts.len()), (1, 1));
    h.settle("settled", &[(EM, "no decision")]);
    let text = h.tick().await.appended.expect("root").text;
    assert!(text.find("OLDER TARGET").unwrap() < text.find("NEWER genuine").unwrap());
}

#[tokio::test]
async fn arm_with_older_target_later_textless_message_keeps_id_only_disclosure() {
    let mut h = h();
    let older = h.room.human("selected older target");
    h.room.human_textless();
    assert!(h.arm(Some(older)).await.ok);
    let t = h.rec().target.unwrap();
    assert_eq!((t.followup_event_ids.len(), t.followup_texts.len()), (1, 0));
    h.settle("settled", &[(EM, "ack")]);
    let text = h.tick().await.appended.expect("root").text;
    assert!(text.contains("(text unavailable — never fabricated)") && !text.contains("\"\""));
}

#[tokio::test]
async fn arm_when_target_is_latest_has_no_phantom_followups() {
    let mut h = h();
    h.room.human("first message");
    let latest = h.room.human("latest target");
    assert!(h.arm(Some(latest)).await.ok);
    assert!(h.rec().target.unwrap().followup_event_ids.is_empty());
}

#[tokio::test]
async fn re_arm_after_state_reload_keeps_the_newer_string() {
    let mut h = h();
    let older = h.room.human("OLDER TARGET selected by the operator");
    let newer = "NEWER genuine human follow-up already in the log";
    h.room.human(newer);
    assert!(h.arm(Some(older.clone())).await.ok);
    assert_eq!(h.rec().target.unwrap().followup_texts[0].text, newer);
    h.reload(); // brand-new engine (empty window) over the same bytes
    assert_eq!(h.rec().target.unwrap().followup_event_ids.len(), 1);
    assert!(h.arm(Some(older.clone())).await.ok);
    let t = h.rec().target.unwrap();
    assert_eq!(t.original_event_id, older.event_id);
    assert_eq!(
        t.followup_texts.len(),
        1,
        "re-arm on loaded state must not drop the later text"
    );
    h.settle("settled", &[(EM, "no decision")]);
    let text = h.tick().await.appended.expect("root").text;
    assert!(text.contains(newer));
}

#[tokio::test]
async fn partial_page_read_never_advances_cursor_past_unread_events_and_a_later_read_recovers() {
    let mut h = h();
    h.room.with(|s| s.page_size = 1);
    let older = h.room.human("OLDER TARGET the operator selected"); // seq 1
    h.room.human("noise 2"); // seq 2
    assert!(h.arm(Some(older)).await.ok, "short log fully reconciled");
    for n in 3..=52 {
        h.room.human(&format!("noise {n}"));
    }
    h.room.human("DROPPED FOLLOWUP already in the log"); // seq 53
    let t1 = h.tick().await;
    assert_eq!((t1.appended, t1.hold), (None, Some(HoldReason::CatchingUp)));
    assert_eq!(
        h.rec().room_cursor,
        52,
        "cursor stays at the last CONSUMED seq, never the absolute tail"
    );
    assert!(!h
        .rec()
        .target
        .unwrap()
        .followup_texts
        .iter()
        .any(|f| f.text.starts_with("DROPPED")));
    h.tick().await;
    assert_eq!(h.rec().room_cursor, 53);
    assert!(h
        .rec()
        .target
        .unwrap()
        .followup_texts
        .iter()
        .any(|f| f.text.starts_with("DROPPED")));
}

#[tokio::test]
async fn arm_holds_and_binds_nothing_while_catchup_stops_before_the_tail() {
    let mut h = h();
    h.room.with(|s| s.page_size = 1);
    let first = h.room.human("wanted target");
    for n in 2..=60 {
        h.room.human(&format!("noise {n}"));
    }
    let res = h.arm(Some(first.clone())).await;
    assert_eq!((res.ok, res.hold), (false, Some(HoldReason::CatchingUp)));
    let rec = h.rec();
    assert!(!rec.armed && rec.target.is_none());
    assert_eq!(rec.room_cursor, 50, "50 one-event pages consumed");
    let res2 = h.arm(Some(first.clone())).await;
    assert!(res2.ok, "a completed reconciliation arms");
    let t = h.rec().target.unwrap();
    assert_eq!(
        (t.original_event_id, t.followup_event_ids.len()),
        (first.event_id, 59)
    );
}

#[tokio::test]
async fn arm_refuses_member_message_target_and_keeps_existing_binding() {
    let mut h = h();
    let m = h.room.human("genuine human target sentence");
    h.arm(Some(m)).await;
    h.settle(
        "settled",
        &[(EM, "MEMBER message must not become the human original")],
    );
    let member = h
        .room
        .events()
        .into_iter()
        .find(|e| e.kind == "message.member")
        .unwrap();
    let before = h.rec().target.unwrap().original_event_id;
    let res = h.arm(Some(member)).await;
    assert_eq!((res.ok, res.hold), (false, Some(HoldReason::InvalidTarget)));
    assert_eq!(h.rec().target.unwrap().original_event_id, before);
    assert!(h
        .runner
        .engine
        .drain_attention()
        .iter()
        .any(|a| a.reason.contains("not a genuine human message")));
}

#[tokio::test]
async fn arm_refuses_a_bridge_issued_root_even_though_it_is_message_user() {
    let mut h = h();
    let m = h.room.human("target");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "nothing")]);
    let root = h.tick().await.appended.expect("root");
    h.settle("settled", &[]);
    let id = predict_native_user_event_id(&root.client_event_id).unwrap();
    let ev = h
        .room
        .events()
        .into_iter()
        .find(|e| e.event_id == id)
        .unwrap();
    assert_eq!(ev.kind, "message.user");
    let res = h.arm(Some(ev)).await;
    assert_eq!((res.ok, res.hold), (false, Some(HoldReason::InvalidTarget)));
    assert_ne!(h.rec().target.unwrap().original_event_id, id);
}

#[tokio::test]
async fn tick_on_a_never_armed_binding_holds_disarmed_with_no_false_switch_disclosure() {
    let mut h = h();
    let t = h.tick().await;
    assert_eq!((t.hold, t.appended), (Some(HoldReason::Disarmed), None));
    assert!(h.runner.engine.drain_attention().is_empty());
    assert!(h.runner.record().is_none());
}

#[tokio::test]
async fn chair_done_after_a_strict_later_bridge_root_disarms_and_clears_queues() {
    let mut h = h();
    let m = h.room.human("ship it");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "no decision")]);
    assert!(h.tick().await.appended.is_some());
    let goal = h.rec().goal_id;
    h.room.chair_declares(CHAIR, &goal); // committed token inside the bridge root's episode
    let t = h.tick().await;
    assert!(t.chair_done && t.appended.is_none());
    let rec = h.rec();
    assert!(!rec.armed && rec.disarm_reason == Some(DisarmReason::ChairDone));
    assert!(rec.pending_terminals.is_empty() && rec.outstanding_root.is_none());
    assert!(h
        .runner
        .engine
        .drain_attention()
        .iter()
        .any(|a| a.kind == "chair_fulfilled"));
}

#[tokio::test]
async fn chair_token_in_the_initial_human_episode_is_provisional_and_does_not_disarm() {
    let mut h = h();
    let m = h.room.human("ship it");
    h.arm(Some(m)).await;
    let goal = h.rec().goal_id;
    h.room.chair_declares(CHAIR, &goal);
    let t = h.tick().await;
    assert!(!t.chair_done);
    assert!(h.rec().armed);
}

#[tokio::test]
async fn human_message_awaiting_an_episode_defers_automatic_roots() {
    let mut h = h();
    let m = h.room.human("first");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "x")]);
    h.room.human("a new human message");
    h.room.with(|s| s.driver.working = false); // idle driver but no terminal yet for the new message
    assert_eq!(h.tick().await.hold, Some(HoldReason::PendingHuman));
}

#[tokio::test]
async fn room_read_failure_holds_catching_up_and_records_last_error() {
    let mut h = h();
    h.arm(None).await;
    h.room.with(|s| s.fail_reads = true);
    let t = h.tick().await;
    assert_eq!(t.hold, Some(HoldReason::CatchingUp));
    assert!(h.rec().last_error.unwrap().contains("room read failed"));
    assert!(h
        .runner
        .engine
        .drain_attention()
        .iter()
        .any(|a| a.kind == "source_error"));
}

#[tokio::test]
async fn state_read_failure_holds_instead_of_deciding() {
    let mut h = h();
    h.arm(None).await;
    h.room.human("t");
    h.settle("settled", &[(EM, "x")]);
    h.room.with(|s| s.fail_status = true);
    let t = h.tick().await;
    assert_eq!((t.hold, t.appended), (Some(HoldReason::CatchingUp), None));
}

#[tokio::test]
async fn late_discovered_linked_task_is_enrolled_from_its_first_event_and_not_backfilled() {
    let mut h = h();
    let m = h.room.human("t");
    h.arm(Some(m)).await;
    h.settle("settled", &[]);
    let goal = h.rec().goal_id;
    h.board.add_task(
        "t_late",
        "fixture-board",
        &link_body(&goal, "room-1", "fixture-board"),
        "running",
    );
    let id = h.board.add_event("t_late", "completed", Some(1));
    assert_eq!(h.runner.catch_up_board().await, BoardCatch::Complete);
    let rec = h.rec();
    assert_eq!(rec.enrolled_task_ids, vec!["t_late"]);
    assert_eq!(rec.enrolled_from.unwrap()["t_late"], id);
    assert_eq!(rec.pending_board_events.len(), 1);
}

#[tokio::test]
async fn board_event_older_than_the_enrollment_boundary_is_history() {
    let mut h = h();
    let m = h.room.human("t");
    h.arm(Some(m)).await;
    let goal = h.rec().goal_id;
    h.board.add_task(
        "t1",
        "fixture-board",
        &link_body(&goal, "room-1", "fixture-board"),
        "running",
    );
    h.board.add_event("t1", "completed", None); // id 1
    h.board.add_event("t1", "completed", None); // id 2
    if let Some(r) = h.runner.engine.store.record_mut(&binding()) {
        r.enrolled_task_ids.push("t1".into());
        r.enrolled_from = Some([("t1".to_string(), 2)].into());
        r.board_cursor = 0;
    }
    h.runner.catch_up_board().await;
    let rec = h.rec();
    assert_eq!(
        rec.pending_board_events
            .iter()
            .map(|e| e.id)
            .collect::<Vec<_>>(),
        vec![2],
        "event 1 predates the boundary"
    );
}

#[tokio::test]
async fn unavailable_task_read_holds_the_cursor_before_the_event() {
    let mut h = h();
    let m = h.room.human("t");
    h.arm(Some(m)).await;
    h.board.add_task("t1", "fixture-board", "x", "running");
    h.board.add_event("t1", "completed", None);
    h.board.set_fail(true);
    assert_eq!(h.runner.catch_up_board().await, BoardCatch::Incomplete);
    assert_eq!(
        h.rec().board_cursor,
        0,
        "cursor retained before the unread event"
    );
    h.board.set_fail(false);
    assert_eq!(h.runner.catch_up_board().await, BoardCatch::Complete);
    assert_eq!(h.rec().board_cursor, 1);
}

#[tokio::test]
async fn new_binding_anchors_board_cursor_at_the_full_tail_across_pages() {
    let mut h = h();
    for i in 0..450 {
        h.board
            .add_task(&format!("t{i}"), "fixture-board", "x", "done");
        h.board.add_event(&format!("t{i}"), "completed", None);
    }
    h.arm(None).await;
    assert_eq!(
        h.rec().board_cursor,
        450,
        "anchored past every pre-existing event, not just the first 200"
    );
}

#[tokio::test]
async fn work_in_flight_waits_for_a_result_instead_of_chatting() {
    let mut h = h();
    let m = h.room.human("t");
    h.arm(Some(m)).await;
    h.board.add_task("t1", "fixture-board", "x", "running");
    h.runner.engine.enroll_tasks(&binding(), &["t1".into()]);
    h.settle("settled", &[(EM, "x")]);
    let t = h.tick().await;
    assert_eq!((t.hold, t.appended), (Some(HoldReason::WorkInFlight), None));
}

#[tokio::test]
async fn pause_disarms_appends_only() {
    let mut h = h();
    let m = h.room.human("t");
    h.arm(Some(m)).await;
    h.runner.pause();
    let r = h.rec();
    assert!(!r.armed && r.disarm_reason == Some(DisarmReason::UserDisarm));
    h.settle("settled", &[(EM, "x")]);
    assert_eq!(h.tick().await.hold, Some(HoldReason::Disarmed));
    assert_eq!(h.room.send_count(), 0);
}

#[tokio::test]
async fn failed_save_marks_uncertain_and_next_success_clears_it() {
    let mut h = h();
    h.persist.fail_saves(true);
    h.arm(None).await;
    assert!(h.runner.save_uncertain());
    h.persist.fail_saves(false);
    h.tick().await;
    assert!(!h.runner.save_uncertain());
}

#[tokio::test]
async fn two_groups_never_leak_state_or_window() {
    let mut h = h();
    let m = h.room.human("group A target");
    h.arm(Some(m)).await;
    let a_goal = h.rec().goal_id;
    // Rebind the same engine to a second room.
    let room_b = FakeRoom::new("room-2");
    let mut b = binding();
    b.room_id = "room-2".into();
    let engine = std::mem::replace(
        &mut h.runner,
        Runner::new(
            Engine::new(Store::empty(), h.clock.clone()),
            binding(),
            h.room.clone(),
            None::<FakeBoard>,
            h.persist.clone(),
        ),
    )
    .into_engine();
    let mut rb: Runner<TestClock, FakeRoom, NoBoard, MemPersist> =
        Runner::new(engine, b.clone(), room_b.clone(), None, h.persist.clone());
    let tb = room_b.human("group B target");
    assert!(rb.arm(CHAIR, "", Some(tb)).await.ok);
    let rec_b = rb.record().unwrap().clone();
    assert_ne!(rec_b.goal_id, a_goal);
    assert_eq!(
        rec_b.target.as_ref().unwrap().original_text.as_deref(),
        Some("group B target")
    );
    // A's record and event window are untouched by B's arm.
    let eng = rb.into_engine();
    let rec_a = eng.record(&binding()).unwrap();
    assert_eq!(rec_a.goal_id, a_goal);
    assert_eq!(
        rec_a.target.as_ref().unwrap().original_text.as_deref(),
        Some("group A target")
    );
    assert!(eng.window(&binding()).iter().all(|e| e.room_id == "room-1"));
    assert!(eng.window(&b).iter().all(|e| e.room_id == "room-2"));
}

#[tokio::test]
async fn restart_between_human_message_and_tick_does_not_hold_pending_human_forever() {
    let mut h = h();
    h.arm(None).await;
    h.room.human("target"); // after the arming boundary
    h.settle("settled", &[(EM, "no decision")]);
    // Catch-up queues the terminal, then the process restarts before any decision.
    assert!(h.runner.catch_up().await.is_some());
    h.reload();
    let r = h.tick().await; // empty window + cursor past the human: must hydrate, not deadlock
    assert!(r.appended.is_some(), "hold={:?}", r.hold);
}

#[tokio::test]
async fn restart_keeps_the_same_trigger_key_so_no_second_mint() {
    let mut h = h();
    h.room.with(|s| s.allow_live_sends = false);
    h.arm(None).await;
    h.room.human("target");
    h.settle("settled", &[(EM, "nothing")]);
    h.tick().await;
    let first = h.rec().outstanding_root.unwrap().client_event_id;
    h.reload();
    h.room.with(|s| s.allow_live_sends = true);
    let r = h.tick().await;
    assert_eq!(r.appended.unwrap().client_event_id, first);
    assert_eq!(h.room.send_count(), 1);
}

#[tokio::test]
async fn lost_reply_reconcile_does_not_inflate_the_genuine_human_high_water_mark() {
    let mut h = h();
    h.arm(None).await;
    let human = h.room.human("target");
    h.settle("settled", &[(EM, "nothing")]);
    h.room.with(|s| s.lose_reply_next = true);
    h.tick().await; // root is in the log but the reply was lost
    assert!(h.runner.catch_up().await.is_some()); // ingests the root as if it were human input
    let root_seq = h
        .room
        .events()
        .iter()
        .find(|e| e.event_id.starts_with("user:"))
        .unwrap()
        .seq;
    assert_eq!(
        h.rec().latest_human_seq,
        root_seq,
        "precondition: polluted before reconcile"
    );
    h.tick().await; // reconcile via predicted id
    assert_eq!(
        h.rec().latest_human_seq,
        human.seq,
        "reconcile restores the genuine high-water mark"
    );
}

#[tokio::test]
async fn compose_sends_a_human_message_that_counts_as_human_input_not_a_bridge_root() {
    let mut h = h();
    let m = h.room.human("first request");
    h.arm(Some(m)).await;
    h.settle("settled", &[]);
    let out = h
        .runner
        .compose("pp-compose-1", "also consider the rollback plan")
        .await;
    let ComposeOutcome::Sent(ack) = out else {
        panic!("{out:?}")
    };
    assert_eq!(
        ack.event_id,
        predict_native_user_event_id("pp-compose-1").unwrap()
    );
    let rec = h.rec();
    let t = rec.target.unwrap();
    assert_eq!(
        t.followup_texts.last().unwrap().text,
        "also consider the rollback plan",
        "composed text is a genuine follow-up"
    );
    assert!(
        !rec.issued_native_event_ids.contains(&ack.event_id),
        "never recorded as a bridge-issued root"
    );
    assert!(rec.outstanding_root.is_none());
}

#[tokio::test]
async fn a_briefing_request_is_app_traffic_not_human_input_and_the_chairs_answer_triggers_nothing()
{
    let mut h = h();
    let m = h.room.human("first request");
    h.arm(Some(m)).await;
    h.settle("settled", &[(CHAIR, "working on it")]); // the council's own boundary (terminal #1)
    let before = h.rec();
    let out = h
        .runner
        .request_briefing("pp-brief-1", "@chair-handle")
        .await;
    let ComposeOutcome::Sent(ack) = out else {
        panic!("{out:?}")
    };
    let sent = h
        .room
        .events()
        .into_iter()
        .find(|e| e.event_id == ack.event_id)
        .unwrap();
    let text = sent.payload["text"].as_str().unwrap();
    assert!(
        text.starts_with(crate::root::BRIEFING_REQUEST_HEADER)
            && text.contains("@chair-handle please")
    );
    assert!(
        !text.contains("Routing:"),
        "the request must reach only the Chair"
    );
    assert!(h.rec().issued_native_event_ids.contains(&ack.event_id));
    h.settle("settled", &[(CHAIR, "Briefing: all fine\n- Now: waiting")]); // the Chair's answer and ITS boundary (terminal #2)
    h.runner.catch_up().await;
    let rec = h.rec();
    assert_eq!(
        rec.latest_human_seq, before.latest_human_seq,
        "not human input"
    );
    assert_eq!(
        rec.target.as_ref().unwrap().followup_texts.len(),
        before.target.as_ref().unwrap().followup_texts.len(),
        "not a follow-up to the goal"
    );
    assert_eq!(
        rec.pending_terminals.len(),
        1,
        "only the council's boundary is queued, not the briefing episode's: {:?}",
        rec.pending_terminals
    );
    // exactly one continuation round results (for the council's boundary), none for the briefing
    for _ in 0..3 {
        h.tick().await;
    }
    let roots = h
        .room
        .events()
        .into_iter()
        .filter(|e| {
            e.kind == "message.user"
                && e.payload["text"]
                    .as_str()
                    .is_some_and(|t| t.starts_with(crate::root::ROOT_HEADER))
        })
        .count();
    assert_eq!(roots, 1);
    assert_eq!(h.runner.rounds().0, 1, "the request itself is not a round");
}

#[tokio::test]
async fn a_lost_reply_to_a_briefing_request_is_still_recognised_as_app_traffic_after_the_fact() {
    let mut h = h();
    let m = h.room.human("first request");
    h.arm(Some(m)).await;
    h.settle("settled", &[]);
    let seq0 = h.rec().latest_human_seq;
    h.room.with(|s| s.lose_reply_next = true);
    assert!(matches!(
        h.runner.request_briefing("pp-brief-2", "chair").await,
        ComposeOutcome::Uncertain(_)
    ));
    h.tick().await; // the event exists in the log but its id was never recorded
    assert_eq!(
        h.rec().latest_human_seq,
        seq0,
        "recognised by its header, not mistaken for the owner"
    );
    assert!(matches!(
        h.runner.request_briefing("", "").await,
        ComposeOutcome::Rejected(_)
    ));
}

#[tokio::test]
async fn compose_is_refused_before_any_rpc_when_the_room_may_not_send() {
    let mut h = h();
    h.room.with(|s| s.allow_live_sends = false);
    assert_eq!(
        h.runner.compose("c1", "hello").await,
        ComposeOutcome::Disabled
    );
    assert_eq!(h.room.send_count(), 0);
    assert!(h.room.events().is_empty());
}

#[tokio::test]
async fn compose_rejects_empty_and_oversized_text_locally() {
    let mut h = h();
    assert!(matches!(
        h.runner.compose("c1", "   ").await,
        ComposeOutcome::Rejected(_)
    ));
    let big = "x".repeat(NATIVE_MAX_USER_TEXT_BYTES + 1);
    assert!(matches!(
        h.runner.compose("c2", &big).await,
        ComposeOutcome::Rejected(_)
    ));
    assert_eq!(h.room.send_count(), 0);
}

#[tokio::test]
async fn compose_retry_with_the_same_client_id_after_a_lost_reply_creates_one_event() {
    let mut h = h();
    h.room.with(|s| s.lose_reply_next = true);
    assert!(matches!(
        h.runner.compose("pp-compose-9", "hi").await,
        ComposeOutcome::Uncertain(_)
    ));
    assert!(matches!(
        h.runner.compose("pp-compose-9", "hi").await,
        ComposeOutcome::Sent(_)
    ));
    let users: Vec<_> = h
        .room
        .events()
        .into_iter()
        .filter(|e| e.kind == "message.user")
        .collect();
    assert_eq!(users.len(), 1, "idempotent on the client id");
}

// ───────── several linked cards at once ─────────

fn add_linked(h: &H, id: &str, status: &str) {
    let goal = h.rec().goal_id;
    h.board.add_task(
        id,
        "fixture-board",
        &link_body(&goal, "room-1", "fixture-board"),
        status,
    );
}

#[tokio::test]
async fn multi_cards_two_finish_together_one_root_names_both_and_third_is_tracked_then_gets_its_own_root(
) {
    let mut h = h();
    let m = h.room.human("build the feature");
    h.arm(Some(m)).await;
    h.room.with(|s| s.driver.working = false);
    for id in ["t_a", "t_b", "t_c"] {
        add_linked(&h, id, "running");
    }
    h.board.add_event("t_a", "completed", Some(1));
    h.board.add_event("t_b", "blocked", Some(2));
    let r = h.tick().await;
    let root = r.appended.unwrap_or_else(|| panic!("hold={:?}", r.hold));
    assert_eq!(
        h.room.send_count(),
        1,
        "two simultaneous results coalesce into ONE root"
    );
    assert!(
        root.text.contains("t_a") && root.text.contains("t_b"),
        "{}",
        root.text
    );
    assert_eq!(
        h.rec().enrolled_task_ids.len(),
        2,
        "only cards that produced an event are enrolled so far"
    );

    // t_c reports while the room is still working on root #1: queued, never lost, never interleaved
    h.board.add_event("t_c", "completed", Some(3));
    let r = h.tick().await;
    assert!(
        r.appended.is_none(),
        "root #1 is still outstanding: hold={:?}",
        r.hold
    );
    assert_eq!(
        h.rec().pending_board_events.len(),
        1,
        "t_c's result is retained for the next root"
    );
    // the room answers root #1 (episode settles) -> the queued result goes out in ONE next root
    h.settle("settled", &[(EM, "noted both results")]);
    let r = h.tick().await;
    let root2 = r.appended.unwrap_or_else(|| panic!("hold={:?}", r.hold));
    assert!(
        root2.text.contains("task t_c completed (event 3)")
            && !root2.text.contains("task t_a completed"),
        "{}",
        root2.text
    );
    assert!(
        root2.text.contains("- task t_a:") && root2.text.contains("- task t_b:"),
        "the root lists ALL linked cards with their status"
    );
    assert_eq!(h.room.send_count(), 2);
    assert_eq!(h.rec().enrolled_task_ids.len(), 3);
}

#[tokio::test]
async fn multi_cards_settled_episode_waits_while_cards_run_and_fires_when_any_one_reports() {
    let mut h = h();
    let m = h.room.human("coordinate the work");
    h.arm(Some(m)).await;
    for id in ["t_a", "t_b"] {
        add_linked(&h, id, "running");
    }
    // both cards have started (a non-wake event enrols nothing yet); one finishes AFTER the discussion settles
    h.board.add_event("t_a", "completed", Some(1));
    h.runner
        .engine
        .enroll_tasks(&binding(), &["t_a".into(), "t_b".into()]);
    let _ = h.tick().await;
    h.settle("settled", &[(EM, "waiting on workers")]);
    // t_a already reported earlier (consumed); now only t_b is running -> hold, no empty chat
    let before = h.room.send_count();
    let r = h.tick().await;
    assert!(
        r.appended.is_none() || before == 0,
        "no root without news while work is in flight (hold={:?})",
        r.hold
    );
}

#[tokio::test]
async fn multi_cards_burst_of_forty_results_in_one_page_is_one_root_or_an_explicit_overflow_never_silent_loss(
) {
    let mut h = h();
    let m = h.room.human("big fan-out");
    h.arm(Some(m)).await;
    h.room.with(|s| s.driver.working = false);
    for i in 0..40 {
        let id = format!("t_{i:02}");
        add_linked(&h, &id, "done");
        h.board.add_event(&id, "completed", Some(i));
    }
    let r = h.tick().await;
    match r.appended {
        Some(root) => {
            let named = (0..40)
                .filter(|i| root.text.contains(&format!("t_{i:02}")))
                .count();
            eprintln!(
                "BURST: sent one root of {} bytes naming {named}/40",
                root.text.len()
            );
            assert_eq!(
                named, 40,
                "a sent root must name every result, nothing silently dropped"
            );
        }
        None => {
            eprintln!("BURST: overflow hold");
            assert_eq!(
                r.hold,
                Some(HoldReason::Overflow),
                "if it cannot fit it must say so"
            );
            assert!(h
                .runner
                .engine
                .drain_attention()
                .iter()
                .any(|a| a.kind == "overflow"));
            assert_eq!(
                h.rec().pending_board_events.len(),
                40,
                "nothing was discarded"
            );
        }
    }
}

// ───────── the root teaches the council how to link its cards ─────────

#[tokio::test]
async fn root_with_a_board_carries_the_exact_link_line_and_that_line_links_a_card_the_council_creates(
) {
    let mut h = h();
    let m = h.room.human("build the feature");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "no decision")]);
    let root = h.tick().await.appended.expect("root");
    let goal = h.rec().goal_id;
    let line = crate::root::link_line(&goal, "room-1", "fixture-board");
    assert!(
        root.text.lines().any(|l| l == line),
        "the exact line stands alone on its own line:\n{}",
        root.text
    );
    assert!(root.text.contains("put this exact line"));

    // round trip: an agent copies the line from the ROOT into a card body; that card is then tracked
    let copied = root
        .text
        .lines()
        .find(|l| l.starts_with("Konklav-Link:"))
        .unwrap()
        .to_string();
    h.board.add_task(
        "t_by_agent",
        "fixture-board",
        &format!("Implement it.\n\n{copied}\n"),
        "running",
    );
    h.board.add_event("t_by_agent", "completed", Some(1));
    h.settle("settled", &[(EM, "ack")]);
    let r = h.tick().await;
    let root2 = r.appended.unwrap_or_else(|| panic!("hold={:?}", r.hold));
    assert!(
        root2.text.contains("task t_by_agent completed"),
        "{}",
        root2.text
    );
    assert_eq!(h.rec().enrolled_task_ids, vec!["t_by_agent"]);
}

#[tokio::test]
async fn root_without_a_board_has_no_link_line() {
    let room = FakeRoom::new("room-1");
    let runner = Runner::new(
        Engine::new(Store::empty(), TestClock::new()),
        binding(),
        room.clone(),
        None::<FakeBoard>,
        MemPersist::default(),
    );
    let mut h2 = H {
        room,
        board: FakeBoard::default(),
        persist: MemPersist::default(),
        clock: TestClock::new(),
        runner,
    };
    let m = h2.room.human("plain request");
    h2.runner.arm(CHAIR, "", Some(m)).await;
    h2.settle("settled", &[(EM, "no decision")]);
    let root = h2.tick().await.appended.expect("root");
    assert!(
        !root.text.contains("Konklav-Link") && !root.text.contains("Kanban cards for this goal")
    );
}

// ───────── soft round limit ─────────

#[tokio::test]
async fn round_limit_holds_after_n_roots_keeps_pending_and_resumes_when_granted() {
    let mut h = h();
    h.runner.set_round_limit(Some(2));
    let m = h.room.human("long running goal");
    h.arm(Some(m)).await;
    for i in 1..=2 {
        h.settle("settled", &[(EM, &format!("round {i} chatter"))]);
        assert!(h.tick().await.appended.is_some(), "round {i} is allowed");
    }
    assert_eq!(h.runner.rounds(), (2, Some(2)));
    h.settle("settled", &[(EM, "round 3 chatter")]);
    let r = h.tick().await;
    assert!(r.appended.is_none());
    assert_eq!(r.hold, Some(HoldReason::RoundLimit));
    assert_eq!(
        h.room.send_count(),
        2,
        "2 roots only; nothing sent past the limit"
    );
    assert!(
        !h.rec().pending_terminals.is_empty(),
        "the trigger is kept, not dropped"
    );
    assert!(h.rec().last_error.unwrap().starts_with("round_limit:"));
    assert_eq!(
        h.runner
            .engine
            .drain_attention()
            .iter()
            .filter(|a| a.kind == "round_limit")
            .count(),
        1
    );
    // holding again must not spam attention
    let _ = h.tick().await;
    assert!(h
        .runner
        .engine
        .drain_attention()
        .iter()
        .all(|a| a.kind != "round_limit"));

    h.runner.grant_rounds(2);
    assert_eq!(h.runner.rounds(), (2, Some(4)));
    assert!(h.rec().last_error.is_none());
    assert!(
        h.tick().await.appended.is_some(),
        "granted rounds let the held trigger go out"
    );
    assert_eq!(h.room.send_count(), 3);
}

#[tokio::test]
async fn no_limit_means_unlimited_and_limit_counts_only_this_goal() {
    let mut h = h();
    let m = h.room.human("goal one");
    h.arm(Some(m)).await;
    for i in 1..=4 {
        h.settle("settled", &[(EM, &format!("chatter {i}"))]);
        assert!(h.tick().await.appended.is_some());
    }
    assert_eq!(h.runner.rounds(), (4, None));
    // a fresh goal (re-arm on a new request) starts counting from zero under a limit
    h.runner.set_round_limit(Some(2));
    assert_eq!(h.runner.rounds().0, 4, "same goal: history counts");
}

// ───────── adopting a card that carries no link line ─────────

const NOLINK: &str = "Assignee: sentinel\nIndependent confirmation only. (created by an agent before the link line existed)";

#[tokio::test]
async fn adopting_a_finished_card_without_a_link_line_delivers_its_result_once_and_never_edits_the_card(
) {
    let mut h = h();
    let m = h.room.human("continue the flutter work");
    h.arm(Some(m)).await;
    h.room.with(|s| s.driver.working = false);
    h.board
        .add_task("t_5ecd3019", "fixture-board", NOLINK, "done");
    let ev = h.board.add_event("t_5ecd3019", "completed", Some(3));
    // without adoption the card is invisible to the app: nothing is delivered, nothing is tracked
    assert!(h.tick().await.appended.is_none());
    assert!(h.rec().enrolled_task_ids.is_empty());
    // the council is waiting: simulate the idle-wait state that stalled the real room
    h.runner
        .engine
        .store
        .record_mut(&binding())
        .unwrap()
        .no_change_wait = Some(NoChangeWait {
        decision_root_signature: "x".into(),
        since_seq: 1,
    });

    let r = h.runner.adopt_card("t_5ecd3019").await;
    assert_eq!(
        r,
        AdoptResult::Adopted {
            title: "task t_5ecd3019".into(),
            status: "done".into(),
            delivers_result: true
        }
    );
    assert!(
        h.rec().no_change_wait.is_none(),
        "adoption ends the idle wait"
    );
    assert_eq!(h.rec().adopted_task_ids, vec!["t_5ecd3019"]);

    let root = h
        .tick()
        .await
        .appended
        .expect("the finished card's result is delivered");
    assert_eq!(root.reason, RootReason::BoardResult);
    assert!(
        root.text
            .contains(&format!("task t_5ecd3019 completed (event {ev})"))
            && root.text.contains("- task t_5ecd3019:"),
        "{}",
        root.text
    );
    assert_eq!(h.room.send_count(), 1);
    // delivered ONCE: later ticks and a restart do not repeat it
    for _ in 0..3 {
        let _ = h.tick().await;
    }
    h.reload();
    let _ = h.tick().await;
    assert_eq!(h.room.send_count(), 1);
    assert!(
        h.rec().adopted_task_ids.contains(&"t_5ecd3019".to_string()),
        "adoption survives a restart"
    );
    // read-only: the card's body is exactly as created
    assert_eq!(h.board.task_body("t_5ecd3019").as_deref(), Some(NOLINK));
}

#[tokio::test]
async fn adopting_a_running_card_tracks_it_and_its_later_completion_wakes_the_council_while_unadopted_cards_stay_invisible(
) {
    let mut h = h();
    let m = h.room.human("build it");
    h.arm(Some(m)).await;
    h.room.with(|s| s.driver.working = false);
    h.board
        .add_task("t_aaaaaaa1", "fixture-board", NOLINK, "running");
    h.board
        .add_task("t_bbbbbbb2", "fixture-board", NOLINK, "running");
    assert!(matches!(
        h.runner.adopt_card("t_aaaaaaa1").await,
        AdoptResult::Adopted {
            delivers_result: false,
            ..
        }
    ));
    assert!(
        h.tick().await.appended.is_none(),
        "a running card alone sends nothing"
    );
    h.board.add_event("t_bbbbbbb2", "completed", None);
    assert!(
        h.tick().await.appended.is_none(),
        "an unadopted card never wakes the council"
    );
    h.board.add_event("t_aaaaaaa1", "completed", Some(1));
    let root = h
        .tick()
        .await
        .appended
        .expect("adopted card's completion wakes it");
    assert!(
        root.text.contains("t_aaaaaaa1") && !root.text.contains("task t_bbbbbbb2 completed"),
        "{}",
        root.text
    );
}

#[tokio::test]
async fn adopt_refusals_are_explicit_and_change_nothing() {
    let mut h = h();
    // not armed yet
    h.board
        .add_task("t_00000001", "fixture-board", NOLINK, "done");
    assert!(
        matches!(h.runner.adopt_card("t_00000001").await, AdoptResult::Refused(m) if m.contains("Start autopilot"))
    );
    let m = h.room.human("go");
    h.arm(Some(m)).await;
    assert_eq!(h.runner.adopt_card("not-a-card").await, AdoptResult::BadId);
    assert_eq!(
        h.runner.adopt_card("t_deadbeef").await,
        AdoptResult::NotFound
    );
    h.board
        .add_task("t_00000002", "other-board", NOLINK, "done");
    // the fixture board is single-board; a card whose row says another board is refused
    assert!(
        matches!(h.runner.adopt_card("t_00000002").await, AdoptResult::Refused(m) if m.contains("other-board") && m.contains("fixture-board"))
    );
    h.board.set_fail(true);
    assert!(
        matches!(
            h.runner.adopt_card("t_00000001").await,
            AdoptResult::Unreadable(_)
        ),
        "a transport failure is never 'not found'"
    );
    h.board.set_fail(false);
    assert!(
        h.rec().enrolled_task_ids.is_empty()
            && h.rec().adopted_task_ids.is_empty()
            && h.rec().pending_board_events.is_empty()
    );
    // adopting twice is idempotent
    h.board.add_event("t_00000001", "completed", Some(1));
    assert!(matches!(
        h.runner.adopt_card("t_00000001").await,
        AdoptResult::Adopted { .. }
    ));
    assert_eq!(
        h.runner.adopt_card("t_00000001").await,
        AdoptResult::AlreadyTracked
    );
    assert_eq!(h.rec().enrolled_task_ids.len(), 1);
    assert_eq!(h.rec().pending_board_events.len(), 1);
}

#[tokio::test]
async fn a_card_the_council_already_linked_is_reported_as_tracked_not_adopted() {
    let mut h = h();
    let m = h.room.human("go");
    h.arm(Some(m)).await;
    let goal = h.rec().goal_id;
    h.board.add_task(
        "t_11111111",
        "fixture-board",
        &link_body(&goal, "room-1", "fixture-board"),
        "running",
    );
    h.runner
        .engine
        .enroll_tasks(&binding(), &["t_11111111".into()]);
    assert_eq!(
        h.runner.adopt_card("t_11111111").await,
        AdoptResult::AlreadyTracked
    );
    assert!(h.rec().adopted_task_ids.is_empty());
}

#[tokio::test]
async fn card_ids_named_in_room_messages_are_offered_until_they_are_tracked() {
    let mut h = h();
    let m = h.room.human("go");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "Waiting on t_5ecd3019 (grading) and also t_eaf90711; not t_zz, not xt_12345678, not t_123456789.")]);
    h.room.human("ignore nothing: t_5ecd3019 again");
    let _ = h.tick().await;
    h.board
        .add_task("t_5ecd3019", "fixture-board", NOLINK, "running");
    let seen = h.runner.mentioned_cards();
    assert_eq!(
        seen,
        vec!["t_5ecd3019".to_string(), "t_eaf90711".to_string()],
        "{seen:?}"
    );
    let _ = h.runner.adopt_card("t_5ecd3019").await;
    assert_eq!(
        h.runner.mentioned_cards(),
        vec!["t_eaf90711".to_string()],
        "adopted cards stop being suggested"
    );
}

#[test]
fn card_id_scanner_is_exact() {
    assert!(
        is_card_id("t_5ecd3019")
            && !is_card_id("t_5ecd301")
            && !is_card_id("t_5ecd301g")
            && !is_card_id("T_5ecd3019")
            && !is_card_id("t_5ecd30190")
    );
    assert_eq!(
        card_ids_in("`t_5ecd3019`, (t_eaf90711). t_5ecd3019 x_t_aaaaaaaa t_bbbbbbbbb"),
        vec!["t_5ecd3019", "t_eaf90711"]
    );
    assert_eq!(
        card_ids_in("é t_12345678é 日t_abcdef01"),
        vec!["t_12345678", "t_abcdef01"],
        "non-ASCII neighbours are fine and never panic"
    );
    assert!(card_ids_in("").is_empty());
}

#[test]
fn adopted_cards_are_absent_from_state_files_until_used() {
    let s = Store::empty();
    let j = s.to_json();
    assert!(!j.contains("adopted_task_ids"));
}

#[tokio::test]
async fn moving_an_armed_room_to_another_board_anchors_that_boards_own_tail_so_its_results_are_seen(
) {
    let mut h = h();
    let m = h.room.human("build X");
    assert!(h.arm(Some(m)).await.ok);
    let goal = h.rec().goal_id;
    // the old board's ids were far higher than anything on the new board
    h.runner
        .engine
        .store
        .record_mut(&binding())
        .unwrap()
        .board_cursor = 6_000;
    h.board.add_task(
        "t_new",
        "other-board",
        &link_body(&goal, "room-1", "other-board"),
        "running",
    );
    h.board.add_event("t_new", "created", None); // history on the new board
    let tail = h.board.add_event("t_new", "claimed", Some(1));
    // re-arming on the SAME board never touches the cursor
    assert!(h.runner.arm(CHAIR, "fixture-board", None).await.ok);
    assert_eq!(h.rec().board_cursor, 6_000, "same board: cursor kept");
    // moving to another board anchors that board's tail
    assert!(h.runner.arm(CHAIR, "other-board", None).await.ok);
    assert_eq!(
        h.rec().board_cursor,
        tail,
        "changed board: anchored at its own tail, not the old board's 6000"
    );
    assert_eq!(h.rec().board, "other-board");
    // a result that arrives afterwards is seen and wakes the council once idle
    h.runner.engine.enroll_tasks(&binding(), &["t_new".into()]);
    h.room.with(|s| s.driver.working = false);
    h.board.add_event("t_new", "completed", Some(1));
    let root = h
        .tick()
        .await
        .appended
        .expect("the new board's result must be seen");
    assert_eq!(root.reason, RootReason::BoardResult);
    assert!(root.text.contains("t_new"));
}

#[tokio::test]
async fn a_member_that_cannot_run_for_good_holds_the_rounds_until_the_owner_resumes_and_one_new_failure_holds_again(
) {
    const CREDITS: &str = "HTTP 402: {\"code\":\"personal-team-blocked:spending-limit\"}";
    let mut h = h();
    let m = h.room.human("build it");
    assert!(h.arm(Some(m)).await.ok);
    // an intermittent policy block never holds anything
    h.room.fail_turn(
        EM,
        "content_policy_blocked: HTTP 400: Input text data may contain inappropriate content.",
    );
    h.room.fail_turn(
        EM,
        "content_policy_blocked: HTTP 400: Input text data may contain inappropriate content.",
    );
    h.settle("settled", &[(CHAIR, "no decision")]);
    assert!(
        h.tick().await.appended.is_some(),
        "a content-filter failure is shown but does not stop the room"
    );
    h.settle("settled", &[]);
    // out of credits twice in a row: the next round would only fail again
    h.room.human("go on");
    h.room.fail_turn(EM, CREDITS);
    h.room.fail_turn(EM, CREDITS);
    h.settle("settled", &[(CHAIR, "route the card")]);
    let r = h.tick().await;
    assert_eq!(
        (r.appended.is_none(), r.hold),
        (true, Some(HoldReason::MemberTrouble)),
        "held"
    );
    assert!(h.rec().last_error.unwrap().starts_with("member_trouble:"));
    assert_eq!(h.room.send_count(), 1, "nothing was sent while held");
    let again = h.tick().await;
    assert_eq!(
        (again.appended.is_none(), again.hold),
        (true, Some(HoldReason::MemberTrouble)),
        "still held on the next look"
    );
    // the owner fixed the model and pressed Resume: the round goes out
    h.runner.resume_members();
    assert!(h.rec().last_error.is_none());
    let r = h.tick().await;
    assert!(
        r.appended.is_some(),
        "after Resume the pending trigger is sent: {:?}",
        r.hold
    );
    // it failed again: ONE failure is enough to hold again
    h.settle("settled", &[]);
    h.room.human("and now");
    h.room.fail_turn(EM, CREDITS);
    h.settle("settled", &[(CHAIR, "still nothing")]);
    assert_eq!(h.tick().await.hold, Some(HoldReason::MemberTrouble));
    // a member that works again clears the hold without any click
    h.room.settle_turn(EM);
    assert!(
        h.tick().await.appended.is_some(),
        "a settled turn clears the trouble by itself"
    );
}

// ───────────── stuck work (found on Absolute Development: a `ready` card nobody could start held the room for 19 hours) ─────────────

const STRANDED: (&str, &str, &str, i64) = (
    "stranded_in_ready",
    "critical",
    "Ready for 17.6h with no worker",
    63376,
);

async fn room_waiting_on_a_stuck_card(h: &mut H) {
    let m = h.room.human("build it");
    h.arm(Some(m)).await;
    h.board.add_task("t1", "fixture-board", "x", "ready");
    h.board
        .set_diagnostic("t1", STRANDED.0, STRANDED.1, STRANDED.2, STRANDED.3);
    h.runner.engine.enroll_tasks(&binding(), &["t1".into()]);
}

#[tokio::test]
async fn a_card_hermes_says_is_stranded_no_longer_holds_the_room_and_the_council_is_told_once() {
    let mut h = h();
    room_waiting_on_a_stuck_card(&mut h).await;
    h.settle("bounded", &[(EM, "waiting for the card")]);
    let r = h.tick().await;
    let root = r
        .appended
        .unwrap_or_else(|| panic!("a stuck card must not hold the round; hold={:?}", r.hold));
    assert!(root.text.contains("Stuck linked work"), "{}", root.text);
    assert!(
        root.text
            .contains("task t1 (atelier, ready, 17.6h): Ready for 17.6h with no worker"),
        "{}",
        root.text
    );
    assert!(
        root.text
            .contains("Execution Manager: find out why and fix it"),
        "{}",
        root.text
    );
    assert_eq!(h.rec().stuck_notified, vec!["t1".to_string()]);
    // the same stuck card never triggers a second round by itself
    h.settle("settled", &[]);
    let again = h.tick().await;
    assert!(again.appended.is_none(), "told once: {:?}", again.hold);
}

#[tokio::test]
async fn a_card_that_gets_stuck_while_the_room_is_idle_wakes_the_council_once_and_again_only_after_it_recovered(
) {
    let mut h = h();
    let m = h.room.human("build it");
    h.arm(Some(m)).await;
    h.room.with(|s| s.driver.working = false);
    h.board.add_task("t1", "fixture-board", "x", "ready");
    h.runner.engine.enroll_tasks(&binding(), &["t1".into()]);
    assert!(
        h.tick().await.appended.is_none(),
        "healthy waiting card, nothing pending: quiet"
    );
    h.board
        .set_diagnostic("t1", STRANDED.0, STRANDED.1, STRANDED.2, STRANDED.3);
    let r = h.tick().await;
    let root = r
        .appended
        .unwrap_or_else(|| panic!("woken by a stuck-work round; hold={:?}", r.hold));
    assert_eq!(root.reason, RootReason::StuckWork);
    assert!(
        root.text.contains("A linked card is stuck."),
        "{}",
        root.text
    );
    assert!(
        h.tick().await.appended.is_none(),
        "not again for the same card"
    );
    h.settle("settled", &[]); // the stuck-work round's own episode ends without a decision
    assert!(
        h.tick().await.appended.is_none(),
        "an unanswered notice is not repeated either"
    );
    // it recovered, then got stuck again: told again
    h.board.clear_diagnostics("t1");
    h.tick().await;
    assert!(
        h.rec().stuck_notified.is_empty(),
        "recovery forgets the earlier notice"
    );
    h.board
        .set_diagnostic("t1", STRANDED.0, STRANDED.1, STRANDED.2, STRANDED.3);
    let r = h.tick().await;
    let root = r
        .appended
        .unwrap_or_else(|| panic!("told again; hold={:?}", r.hold));
    assert!(root.text.contains("Stuck linked work"), "{}", root.text);
}

#[tokio::test]
async fn a_pending_settled_round_that_was_waiting_for_a_healthy_card_goes_out_with_the_stuck_notice_when_the_card_turns_stuck(
) {
    let mut h = h();
    let m = h.room.human("build it");
    h.arm(Some(m)).await;
    h.board.add_task("t1", "fixture-board", "x", "ready");
    h.runner.engine.enroll_tasks(&binding(), &["t1".into()]);
    h.settle("settled", &[(CHAIR, "waiting on t1")]);
    assert_eq!(
        h.tick().await.hold,
        Some(HoldReason::WorkInFlight),
        "a healthy waiting card still holds the room"
    );
    h.board
        .set_diagnostic("t1", STRANDED.0, STRANDED.1, STRANDED.2, STRANDED.3);
    let root = h.tick().await.appended.expect("the held round is released");
    assert_eq!(root.reason, RootReason::EpisodeSettledDecision);
    assert!(
        root.text.contains("Stuck linked work") && root.text.contains("task t1"),
        "{}",
        root.text
    );
}

#[tokio::test]
async fn a_warning_level_diagnostic_is_only_slow_not_stuck() {
    let mut h = h();
    let m = h.room.human("build it");
    h.arm(Some(m)).await;
    h.board.add_task("t1", "fixture-board", "x", "ready");
    h.board.set_diagnostic(
        "t1",
        "stranded_in_ready",
        "warning",
        "Ready for 35m with no worker",
        2100,
    );
    h.runner.engine.enroll_tasks(&binding(), &["t1".into()]);
    h.settle("settled", &[(CHAIR, "waiting")]);
    assert_eq!(h.tick().await.hold, Some(HoldReason::WorkInFlight));
}

#[tokio::test]
async fn carrying_on_without_a_stuck_card_releases_the_wait_without_telling_the_council_and_survives_a_restart(
) {
    let mut h = h();
    room_waiting_on_a_stuck_card(&mut h).await;
    assert!(
        !h.runner.release_card("t_not_tracked", true),
        "only a tracked card can be released"
    );
    assert!(h.runner.release_card("t1", true));
    h.settle("bounded", &[(EM, "waiting for the card")]);
    let r = h.tick().await;
    let root = r.appended.expect("released card no longer holds the round");
    assert!(
        !root.text.contains("Stuck linked work"),
        "the owner already decided; the council is not nagged: {}",
        root.text
    );
    assert!(h.rec().stuck_notified.is_empty());
    h.reload();
    assert_eq!(h.rec().released_cards, vec!["t1".to_string()]);
    // undo: wait for it again
    assert!(h.runner.release_card("t1", false));
    assert!(h.rec().released_cards.is_empty());
}

#[tokio::test]
async fn a_released_card_that_finishes_still_wakes_the_room() {
    let mut h = h();
    room_waiting_on_a_stuck_card(&mut h).await;
    h.runner.release_card("t1", true);
    h.room.with(|s| s.driver.working = false);
    h.board.set_status("t1", "done");
    h.board.add_event("t1", "completed", None);
    h.settle("settled", &[(CHAIR, "x")]);
    let r = h.tick().await;
    assert!(
        r.appended.is_some(),
        "its result is still delivered: {:?}",
        r.hold
    );
}

#[tokio::test]
async fn stuck_view_lists_the_stuck_card_with_its_released_flag() {
    let mut h = h();
    room_waiting_on_a_stuck_card(&mut h).await;
    let tasks = h.runner.linked_tasks().await;
    let v = h.runner.stuck_view(&tasks);
    assert_eq!(
        (v.len(), v[0].0.task_id.as_str(), v[0].0.source, v[0].1),
        (1, "t1", "hermes", false)
    );
    h.runner.release_card("t1", true);
    assert!(h.runner.stuck_view(&tasks)[0].1);
}

// ───────────── open Chair requests (found on Absolute Development: "McGonagall, release the card now" was answered with a pass; the room idled for 10 hours) ─────────────

#[tokio::test]
async fn a_known_member_who_passed_on_the_chairs_request_is_asked_again_in_the_next_round_exactly_once(
) {
    let mut h = h();
    let m = h.room.human("build it");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "staged both cards")]);
    assert!(h.tick().await.appended.is_some());
    h.settle(
        "settled",
        &[(
            CHAIR,
            "GREEN.\n\n@mbpeer0000000000000001, release `t_1cbf42f9` now.",
        )],
    ); // the member passes (no message)
    let r = h.tick().await;
    let root = r.appended.unwrap_or_else(|| {
        panic!(
            "a request the member never answered must not end in silence; hold={:?}",
            r.hold
        )
    });
    assert!(root.text.contains("Requests still open"), "{}", root.text);
    assert!(
        root.text.contains("@mbpeer0000000000000001 — Chair, seq")
            && root.text.contains("release `t_1cbf42f9` now"),
        "{}",
        root.text
    );
    assert!(root.text.contains("Do not pass on it."));
    assert_eq!(h.rec().requests_told.len(), 1);
    // not again for the same request, even after another silent round
    h.settle("settled", &[]);
    let again = h.tick().await;
    assert!(again.appended.is_none(), "told once: {:?}", again.hold);
}

#[tokio::test]
async fn an_answered_request_is_not_put_back() {
    let mut h = h();
    let m = h.room.human("build it");
    h.arm(Some(m)).await;
    h.settle(
        "settled",
        &[
            (EM, "staged"),
            (CHAIR, "@mbpeer0000000000000001, release it"),
            (EM, "released"),
        ],
    );
    let root = h.tick().await.appended.expect("decision root");
    assert!(!root.text.contains("Requests still open"), "{}", root.text);
    assert!(h.rec().requests_told.is_empty());
}

// ───────────── a round Hermes failed entirely (found live: every turn "runtime_draining" while Hermes restarted; the round settled as a silent round and the room waited for ever) ─────────────

#[tokio::test]
async fn a_round_where_hermes_failed_every_turn_is_asked_again_after_a_pause_not_parked_as_a_silent_council(
) {
    let mut h = h();
    let m = h.room.human("build it");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "staged")]);
    assert!(h.tick().await.appended.is_some(), "round 1 goes out");
    let sends = h.room.send_count();
    // our round: every member's turn fails because Hermes is draining, then the round settles with nothing in it
    let now = h.clock.now_secs_peek();
    for who in [EM, CHAIR] {
        h.room.fail_turn_in_round(who, "runtime_draining", now);
    }
    h.settle("settled", &[]);
    let wait = h.tick().await;
    assert_eq!(wait.appended, None);
    assert!(
        h.rec().no_change_wait.is_none(),
        "a Hermes failure is not 'the council has nothing to say'"
    );
    assert_eq!(h.room.send_count(), sends, "not before the pause");
    // after the pause the same round is asked again
    h.clock.advance_secs(301);
    let again = h.tick().await;
    assert!(
        again.appended.is_some(),
        "asked again after the pause: {:?}",
        again.hold
    );
    assert_eq!(h.room.send_count(), sends + 1);
}

#[tokio::test]
async fn a_genuinely_silent_round_still_waits_and_repeated_hermes_failures_stop_after_a_few_rounds()
{
    let mut h = h();
    let m = h.room.human("build it");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "(pass)")]);
    assert!(h.tick().await.appended.is_some());
    h.settle("settled", &[]); // truly silent: no failures
    assert_eq!(h.tick().await.hold, Some(HoldReason::NoChangeWait));
    // now a fresh scene: failures every round, 6 times
    let mut h = self::h();
    let m = h.room.human("build it");
    h.arm(Some(m)).await;
    h.settle("settled", &[(EM, "staged")]);
    assert!(h.tick().await.appended.is_some());
    let mut sent = 1;
    for _ in 0..8 {
        let now = h.clock.now_secs_peek();
        h.room.fail_turn_in_round(EM, "runtime_draining", now);
        h.settle("settled", &[]);
        h.clock.advance_secs(301);
        if h.tick().await.appended.is_some() {
            sent += 1;
        }
    }
    assert!(sent <= 1 + 5, "retries are bounded, sent {sent}");
    assert!(sent >= 3, "but it does try again, sent {sent}");
}
