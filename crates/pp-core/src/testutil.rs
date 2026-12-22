//! Fixture builders shared by unit tests (and the in-crate scenario simulator).
use crate::model::*;
use pp_contracts::{RoomActor, RoomEvent};
use serde_json::{json, Map, Value};

pub fn binding() -> Binding {
    Binding::hosted("conn", "default", "default", "room-1")
}

pub fn record(goal: &str, chair: &str) -> BridgeRecord {
    BridgeRecord {
        observer: None,
        schema_version: 1,
        binding: binding(),
        goal_id: goal.into(),
        board: String::new(),
        chair_member_id: chair.into(),
        armed: false,
        disarm_reason: Some(DisarmReason::Initial),
        arming_boundary_seq: 0,
        room_cursor: 0,
        room_authority: None,
        board_cursor: 0,
        target: None,
        latest_human_seq: 0,
        latest_stop_seq: 0,
        issued_native_event_ids: vec![],
        outstanding_root: None,
        enrolled_task_ids: vec![],
        enrolled_from: None,
        adopted_task_ids: vec![],
        ignored_native_tasks: vec![],
        released_cards: vec![],
        stuck_notified: vec![],
        requests_told: vec![],
        pending_terminals: vec![],
        pending_board_events: vec![],
        stop_hold: false,
        no_change_wait: None,
        last_error: None,
        updated_at: 0,
        rounds_granted: None,
        trouble_ack_seq: 0,
    }
}

pub fn intent(goal: &str, native_id: &str, through: i64) -> RootIntent {
    RootIntent {
        trigger_key: TriggerKey {
            binding_lineage: binding().lineage(),
            goal_id: goal.into(),
            reason: RootReason::EpisodeSettledDecision,
            source_event_ids: vec![],
            target_through_human_seq: through,
        },
        client_event_id: format!("pp-{goal}-1"),
        native_event_id: Some(native_id.into()),
        thread_id: format!("pp-{goal}-1"),
        root_seq: None,
        reason: RootReason::EpisodeSettledDecision,
        target_through_human_seq: through,
        payload_digest: String::new(),
        outcome: RootOutcome::Accepted,
        text: String::new(),
        created_at: 0,
    }
}

pub fn ev(
    seq: i64,
    id: &str,
    kind: &str,
    actor_kind: &str,
    actor_id: &str,
    payload: Value,
) -> RoomEvent {
    RoomEvent {
        room_id: "room-1".into(),
        seq,
        event_id: id.into(),
        kind: kind.into(),
        actor: RoomActor {
            kind: actor_kind.into(),
            id: actor_id.into(),
        },
        authority_epoch: Some(1),
        payload: payload.as_object().cloned().unwrap_or_else(Map::new),
        created_at: seq as f64,
    }
}

pub fn user_msg(seq: i64, id: &str, text: &str) -> RoomEvent {
    ev(
        seq,
        id,
        "message.user",
        "user",
        "desktop",
        json!({ "text": text }),
    )
}

pub fn member_msg(seq: i64, id: &str, member: &str, discussion: &str, text: &str) -> RoomEvent {
    ev(
        seq,
        id,
        "message.member",
        "member",
        member,
        json!({ "text": text, "discussion_event_id": discussion, "member_id": member }),
    )
}

pub fn settled(seq: i64, message_event_id: &str) -> RoomEvent {
    ev(
        seq,
        &format!("ts{seq}"),
        "turn.settled",
        "system",
        "driver",
        json!({ "message_event_id": message_event_id }),
    )
}

pub fn stop(seq: i64) -> RoomEvent {
    ev(
        seq,
        &format!("stop{seq}"),
        "room.stop_requested",
        "user",
        "desktop",
        json!({}),
    )
}

#[allow(dead_code)]
pub fn activity(seq: i64, status: &str, discussion: &str) -> RoomEvent {
    ev(
        seq,
        &format!("act{seq}"),
        "room.activity",
        "system",
        "driver",
        json!({ "status": status, "discussion_event_id": discussion }),
    )
}
