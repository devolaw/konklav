//! Bridge state model. Field names and JSON shape match the plugin's `state.v1`
//! (`patch-parliament/src/contracts.ts`), so a record written by either side loads in the other.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const NATIVE_MAX_USER_TEXT_BYTES: usize = 64 * 1024;
pub const NATIVE_MAX_EVENT_ID_CHARS: usize = 128;
pub const DONE_TOKEN_PREFIX: &str = "[KONKLAV_DONE:";
/// Before the rename to Konklav. Still accepted so a Chair told the old token in an earlier round can finish the goal.
pub const LEGACY_DONE_TOKEN_PREFIX: &str = "[PATCH_PARLIAMENT_DONE:";
pub const BOARD_WAKE_KINDS: [&str; 8] = [
    "completed",
    "blocked",
    "review_requested",
    "changes_requested",
    "gave_up",
    "crashed",
    "timed_out",
    "block_loop_detected",
];

pub fn is_wake_kind(k: &str) -> bool {
    BOARD_WAKE_KINDS.contains(&k)
}

pub fn format_done_token(goal_id: &str) -> String {
    format!("{DONE_TOKEN_PREFIX}{goal_id}]")
}

/// The binding key scopes everything. v1: hosted route only.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Binding {
    pub connection_id: String,
    pub profile: String,
    pub target_profile: String,
    pub room_id: String,
    #[serde(default = "hosted")]
    pub route: String,
}

fn hosted() -> String {
    "hosted".into()
}

impl Binding {
    pub fn hosted(connection_id: &str, profile: &str, target_profile: &str, room_id: &str) -> Self {
        Self {
            connection_id: connection_id.into(),
            profile: profile.into(),
            target_profile: target_profile.into(),
            room_id: room_id.into(),
            route: "hosted".into(),
        }
    }
    pub fn lineage(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.connection_id, self.profile, self.target_profile, self.route, self.room_id
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisarmReason {
    UserStop,
    UserDisarm,
    ChairDone,
    Initial,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TargetTextRef {
    pub seq: i64,
    pub event_id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TargetRefs {
    pub original_event_id: String,
    pub original_seq: i64,
    /// Deliberately optional: a native payload without text stays MISSING, never "".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_text: Option<String>,
    #[serde(default)]
    pub followup_event_ids: Vec<String>,
    #[serde(default)]
    pub followup_texts: Vec<TargetTextRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EpisodeStatus {
    Settled,
    Bounded,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingTerminal {
    pub seq: i64,
    pub event_id: String,
    pub status: EpisodeStatus,
    #[serde(default)]
    pub discussion_event_id: Option<String>,
    #[serde(default)]
    pub had_substantive_contribution: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingBoardEvent {
    pub id: i64,
    pub task_id: String,
    #[serde(default)]
    pub run_id: Option<i64>,
    pub kind: String,
    #[serde(default)]
    pub created_at: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RootReason {
    EpisodeSettledDecision,
    EpisodeBoundedContinuation,
    BoardResult,
    Combined,
    /// A linked card the room waits on is stuck (Hermes says nobody is making it progress); the council is told so it can unblock or drop it.
    StuckWork,
}

/// `refused` = determined pre-RPC refusal (nothing sent); `unknown` = uncertain RPC reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RootOutcome {
    Pending,
    Accepted,
    Unknown,
    Superseded,
    Refused,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerKey {
    pub binding_lineage: String,
    pub goal_id: String,
    pub reason: RootReason,
    pub source_event_ids: Vec<String>,
    pub target_through_human_seq: i64,
}

impl TriggerKey {
    pub fn signature(&self) -> String {
        let mut ids = self.source_event_ids.clone();
        ids.sort();
        format!(
            "{}|{}|{}|{}|{}",
            self.binding_lineage,
            self.goal_id,
            serde_json::to_value(self.reason).unwrap().as_str().unwrap(),
            ids.join(","),
            self.target_through_human_seq
        )
    }
}

pub fn root_id(goal_id: &str, ordinal: usize) -> String {
    format!("pp-{goal_id}-{ordinal}")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RootIntent {
    pub trigger_key: TriggerKey,
    pub client_event_id: String,
    #[serde(default)]
    pub native_event_id: Option<String>,
    pub thread_id: String,
    #[serde(default)]
    pub root_seq: Option<i64>,
    pub reason: RootReason,
    pub target_through_human_seq: i64,
    pub payload_digest: String,
    pub outcome: RootOutcome,
    pub text: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoChangeWait {
    pub decision_root_signature: String,
    pub since_seq: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Disposition {
    Pending,
    Held,
    Refused,
    IntentLinked,
    Fulfilled,
    Suppressed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaneStatus {
    Complete,
    Partial,
    Error,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ownership {
    Unverified,
    /// Plugin fixtures only.
    FixtureSingle,
    /// This process holds the exclusive owner lock (standalone app).
    ProcessLock,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservationCheckpoint {
    pub observer_version: u32,
    pub key: String,
    #[serde(default)]
    pub attempted_signature: Option<String>,
    pub disposition: Disposition,
    #[serde(default)]
    pub intent_id: Option<String>,
    pub room_status: PlaneStatus,
    pub board_status: PlaneStatus,
    pub ownership: Ownership,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomAuthorityRef {
    pub gateway_id: String,
    pub epoch: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BridgeRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observer: Option<ObservationCheckpoint>,
    pub schema_version: u32,
    pub binding: Binding,
    pub goal_id: String,
    pub board: String,
    pub chair_member_id: String,
    pub armed: bool,
    pub disarm_reason: Option<DisarmReason>,
    pub arming_boundary_seq: i64,
    pub room_cursor: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_authority: Option<RoomAuthorityRef>,
    pub board_cursor: i64,
    pub target: Option<TargetRefs>,
    pub latest_human_seq: i64,
    pub latest_stop_seq: i64,
    #[serde(default)]
    pub issued_native_event_ids: Vec<String>,
    pub outstanding_root: Option<RootIntent>,
    #[serde(default)]
    pub enrolled_task_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enrolled_from: Option<BTreeMap<String, i64>>,
    /// Cards the owner adopted by id although they carry no link line. Absent from the file until used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adopted_task_ids: Vec<String>,
    /// Hermes turns the owner chose to carry on without (a stalled turn only the room's driver process could retry).
    /// Absent from the file until used; the app then no longer holds for these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignored_native_tasks: Vec<String>,
    /// Linked cards the owner chose to carry on without although they are not finished: the room no longer waits for them
    /// (their result still wakes the room if they do finish). Absent from the file until used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released_cards: Vec<String>,
    /// Stuck cards the council has already been told about (one round per stuck card, not one per tick). Absent until used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stuck_notified: Vec<String>,
    /// Chair requests (`event:member` keys) already put to the council as "still open". Absent from the file until used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests_told: Vec<String>,
    #[serde(default)]
    pub pending_terminals: Vec<PendingTerminal>,
    #[serde(default)]
    pub pending_board_events: Vec<PendingBoardEvent>,
    #[serde(default)]
    pub stop_hold: bool,
    pub no_change_wait: Option<NoChangeWait>,
    pub last_error: Option<String>,
    pub updated_at: i64,
    /// Seq at which the owner pressed Resume after a member's turns kept failing: earlier failures no longer hold the automatic rounds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub trouble_ack_seq: i64,
    /// Extra continuation rounds the owner granted past the soft limit (absent unless used; plugin-compatible).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rounds_granted: Option<u32>,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// Why the controller did not (or could not) append. Matches the plugin's `HoldReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldReason {
    Disarmed,
    StopHold,
    OutstandingRoot,
    UnknownRootOutcome,
    NativeStopping,
    NativeBlocked,
    PendingHuman,
    WorkInFlight,
    NoChangeWait,
    BoardGap,
    CatchingUp,
    Overflow,
    D11Disabled,
    InvalidTarget,
    ArmAborted,
    TickAborted,
    RoundLimit,
    MemberTrouble,
}

impl HoldReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Disarmed => "disarmed",
            Self::StopHold => "stop_hold",
            Self::OutstandingRoot => "outstanding_root",
            Self::UnknownRootOutcome => "unknown_root_outcome",
            Self::NativeStopping => "native_stopping",
            Self::NativeBlocked => "native_blocked",
            Self::PendingHuman => "pending_human",
            Self::WorkInFlight => "work_in_flight",
            Self::NoChangeWait => "no_change_wait",
            Self::BoardGap => "board_gap",
            Self::CatchingUp => "catching_up",
            Self::Overflow => "overflow",
            Self::D11Disabled => "d11_disabled",
            Self::InvalidTarget => "invalid_target",
            Self::ArmAborted => "arm_aborted",
            Self::TickAborted => "tick_aborted",
            Self::RoundLimit => "round_limit",
            Self::MemberTrouble => "member_trouble",
        }
    }
}

/// UI/ops attention row (same kinds as the plugin).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attention {
    pub kind: String,
    pub reason: String,
    pub at: i64,
}

pub trait Clock {
    fn now_ms(&self) -> i64;
    fn uuid(&self) -> String;
}

/// FNV-1a 64 over UTF-16 code units — byte-identical to the plugin's `digest()` (charCodeAt).
pub fn digest(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for u in text.encode_utf16() {
        h ^= u as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// Mirror of `gateway/hosted_rooms.py` `user_event_id`: `user:` + sha256(client_event_id).
pub fn predict_native_user_event_id(client_event_id: &str) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let id = client_event_id.trim();
    if id.is_empty() || id.chars().count() > NATIVE_MAX_EVENT_ID_CHARS {
        return Err(format!("invalid client event id: {client_event_id}"));
    }
    Ok(format!(
        "user:{}",
        hex::encode(Sha256::digest(id.as_bytes()))
    ))
}

pub fn observation_key(
    b: &Binding,
    mode: &str,
    authority_gateway: &str,
    authority_epoch: i64,
    board: &str,
    goal: &str,
) -> String {
    serde_json::to_string(&serde_json::json!([
        b.connection_id,
        mode,
        b.profile,
        b.target_profile,
        "hosted",
        b.room_id,
        authority_gateway,
        authority_epoch,
        board,
        goal
    ]))
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predicted_native_id_matches_sha256_vector() {
        // sha256("abc") — the plugin's T04 test pins the same construction.
        assert_eq!(
            predict_native_user_event_id("abc").unwrap(),
            "user:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(predict_native_user_event_id("  ").is_err());
        assert!(predict_native_user_event_id(&"x".repeat(129)).is_err());
    }

    #[test]
    fn digest_is_fnv1a64_over_utf16_units() {
        // FNV-1a 64 offset basis for empty input.
        assert_eq!(digest(""), "cbf29ce484222325");
        // 'a' => known FNV-1a 64 value af63dc4c8601ec8c
        assert_eq!(digest("a"), "af63dc4c8601ec8c");
        // non-BMP char is two UTF-16 units (surrogates), unlike a per-char hash
        assert_ne!(digest("😀"), digest("\u{1F600}x"));
    }

    #[test]
    fn trigger_signature_ignores_source_order() {
        let k = |ids: &[&str]| TriggerKey {
            binding_lineage: "l".into(),
            goal_id: "g".into(),
            reason: RootReason::BoardResult,
            source_event_ids: ids.iter().map(|s| s.to_string()).collect(),
            target_through_human_seq: 3,
        };
        assert_eq!(k(&["b", "a"]).signature(), k(&["a", "b"]).signature());
        assert_eq!(k(&["a"]).signature(), "l|g|board_result|a|3");
    }

    #[test]
    fn lineage_matches_plugin_format() {
        let b = Binding::hosted("c", "p", "t", "r");
        assert_eq!(b.lineage(), "c|p|t|hosted|r");
    }

    #[test]
    fn record_json_uses_plugin_field_names() {
        let j = serde_json::json!({
            "schema_version":1,
            "binding":{"connection_id":"c","profile":"p","target_profile":"t","room_id":"r","route":"hosted"},
            "goal_id":"g","board":"","chair_member_id":"m-chair","armed":false,"disarm_reason":"initial",
            "arming_boundary_seq":0,"room_cursor":0,"board_cursor":0,"target":null,"latest_human_seq":0,
            "latest_stop_seq":0,"issued_native_event_ids":[],"outstanding_root":null,"enrolled_task_ids":[],
            "pending_terminals":[],"pending_board_events":[],"stop_hold":false,"no_change_wait":null,
            "last_error":null,"updated_at":1
        });
        let r: BridgeRecord = serde_json::from_value(j.clone()).unwrap();
        assert_eq!(r.disarm_reason, Some(DisarmReason::Initial));
        assert_eq!(serde_json::to_value(&r).unwrap(), j);
    }
}
