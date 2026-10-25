//! Wire/domain types shared by the daemon and the UI.
//! Hosted-room shapes follow `tui_gateway/contracts/groups_bot_relay.py` (pinned: see docs/COMPATIBILITY.md).
//! Unknown fields are tolerated (`#[serde(default)]`, extras captured) so a newer Hermes never hard-fails a read.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

// ───────────── hosted rooms (gateway-driven; groups.*) ─────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RoomMember {
    #[serde(default)]
    pub member_id: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub target: Option<Value>,
}

impl RoomMember {
    pub fn label(&self) -> String {
        self.display_name
            .clone()
            .or_else(|| self.handle.clone())
            .or_else(|| self.profile.clone())
            .or_else(|| self.member_id.clone())
            .unwrap_or_else(|| "member".into())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Room {
    pub room_id: String,
    pub name: String,
    #[serde(default)]
    pub members: Vec<RoomMember>,
    #[serde(default)]
    pub authority_gateway_id: String,
    #[serde(default)]
    pub authority_epoch: i64,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub created_at: f64,
    #[serde(default)]
    pub updated_at: f64,
    #[serde(default)]
    pub disbanded_at: Option<f64>,
    #[serde(default)]
    pub latest_seq: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomActor {
    pub kind: String,
    #[serde(default)]
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomEvent {
    pub room_id: String,
    pub seq: i64,
    #[serde(default)]
    pub event_id: String,
    pub kind: String,
    pub actor: RoomActor,
    #[serde(default)]
    pub authority_epoch: Option<i64>,
    #[serde(default)]
    pub payload: Map<String, Value>,
    #[serde(default)]
    pub created_at: f64,
}

impl RoomEvent {
    /// Human text of a message event, if the payload carries one.
    pub fn text(&self) -> Option<&str> {
        self.payload.get("text").and_then(Value::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomAuthority {
    pub gateway_id: String,
    pub epoch: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogPage {
    #[serde(default)]
    pub events: Vec<RoomEvent>,
    #[serde(default)]
    pub cursor: i64,
    #[serde(default)]
    pub latest_seq: i64,
    #[serde(default)]
    pub has_more: bool,
    #[serde(default)]
    pub authority: Option<RoomAuthority>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomList {
    #[serde(default)]
    pub rooms: Vec<Room>,
    #[serde(default)]
    pub next_offset: Option<i64>,
}

// ───────────── groups.state / board shapes used by the continuation core ─────────────

/// `tui_gateway/hosted_room_service.py` driver status (only the fields the core reads).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DriverStatus {
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub working: bool,
    #[serde(default)]
    pub blocked: bool,
    #[serde(default)]
    pub pending_actions: Vec<Value>,
}

/// `groups.state` result, reduced to what the core needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomStatus {
    pub room: Room,
    #[serde(default)]
    pub driver_status: Option<DriverStatus>,
}

/// `task_events` row (kanban_db.py).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardEventRow {
    pub id: i64,
    pub task_id: String,
    #[serde(default)]
    pub run_id: Option<i64>,
    pub kind: String,
    #[serde(default)]
    pub payload: Option<Value>,
    #[serde(default)]
    pub created_at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardTaskRow {
    pub id: String,
    #[serde(default)]
    pub board: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub created_at: f64,
    /// Hermes' own distress signals for this card (`task.diagnostics`), e.g. "Ready for 17.6h with no worker". Read-only facts.
    #[serde(default)]
    pub diagnostics: Vec<TaskDiagnostic>,
    /// Time (epoch seconds) of the newest board event on the card; 0 when unknown.
    #[serde(default)]
    pub last_activity_at: f64,
}

/// One entry of Hermes' per-card diagnostics (kanban_diagnostics.Diagnostic), reduced to what the app shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TaskDiagnostic {
    pub kind: String,
    /// `warning` | `error` | `critical`.
    pub severity: String,
    pub title: String,
    #[serde(default)]
    pub age_seconds: i64,
}

// ───────────── Desktop bot groups (read-only ui_meta mirror) ─────────────

/// Key under the default profile's `ui_meta` holding the Desktop's bounded group mirror.
pub const BOT_GROUP_MIRROR_KEY: &str = "hermes-bots-groups";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MirrorAuthor {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MirrorMessage {
    /// milliseconds
    #[serde(default)]
    pub at: f64,
    pub from: MirrorAuthor,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct MirrorMember {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub handle: Option<String>,
    /// "local" for members run by this device; anything else is a remote/peer member.
    #[serde(default, rename = "connectionKind")]
    pub connection_kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MirrorRoom {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, rename = "roomId")]
    pub room_id: Option<String>,
    #[serde(default)]
    pub members: Vec<MirrorMember>,
    #[serde(default)]
    pub log: Vec<MirrorMessage>,
    /// at least this many earlier entries exist that the mirror does not carry
    #[serde(default)]
    pub omitted: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BotGroupMirror {
    #[serde(default)]
    pub version: u32,
    #[serde(default, rename = "updatedAt")]
    pub updated_at: Option<f64>,
    #[serde(default)]
    pub rooms: std::collections::BTreeMap<String, MirrorRoom>,
}

// ───────────── what the UI lists ─────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupSource {
    /// Gateway-hosted room: app can read AND drive (groups.send).
    Hosted,
    /// Desktop bot group seen through the ui_meta mirror: READ-ONLY, may lag the Desktop.
    DesktopMirror,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupSummary {
    pub key: String,
    pub name: String,
    pub source: GroupSource,
    pub members: usize,
    /// Present for mirrors whose log is head-trimmed.
    pub omitted: Option<u64>,
}

/// One normalized line of a room transcript, whatever the source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub id: String,
    pub author: String,
    pub is_user: bool,
    pub text: String,
    /// seconds since epoch
    pub at: f64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn room_list_tolerates_unknown_fields_and_nulls() {
        let v = json!({"rooms":[{"room_id":"r1","name":"N","members":[{"handle":"a","extra":1}],
            "authority_gateway_id":"g","authority_epoch":1,"revision":2,"created_at":1.0,"updated_at":2.0,
            "latest_seq":9,"idempotent":false,"future_field":{"x":1}}],"next_offset":null});
        let l: RoomList = serde_json::from_value(v).unwrap();
        assert_eq!(l.rooms[0].latest_seq, Some(9));
        assert_eq!(l.rooms[0].members[0].label(), "a");
        assert!(l.next_offset.is_none());
    }

    #[test]
    fn log_page_parses_event_text() {
        let v = json!({"events":[{"room_id":"r","seq":3,"event_id":"e","kind":"message.user",
            "actor":{"kind":"user","id":"desktop"},"payload":{"text":"hi"},"created_at":5.0}],
            "cursor":3,"latest_seq":3,"has_more":false,"authority":{"gateway_id":"g","epoch":1}});
        let p: LogPage = serde_json::from_value(v).unwrap();
        assert_eq!(p.events[0].text(), Some("hi"));
        assert!(!p.has_more);
    }

    #[test]
    fn mirror_parses_v3_envelope() {
        let v = json!({"version":3,"updatedAt":1.7e12,"rooms":{"id:abc":{"name":"R","roomId":"abc",
            "members":[{"name":"x"}],"log":[{"at":1.0,"from":{"kind":"user","name":"You"},"text":"yo"}],"omitted":5}}});
        let m: BotGroupMirror = serde_json::from_value(v).unwrap();
        let r = &m.rooms["id:abc"];
        assert_eq!(r.omitted, Some(5));
        assert_eq!(r.log[0].text, "yo");
        assert!(!r.log[0].truncated);
    }

    #[test]
    fn missing_text_stays_missing() {
        let v = json!({"room_id":"r","seq":1,"kind":"x","actor":{"kind":"member","id":"m"},"payload":{}});
        let e: RoomEvent = serde_json::from_value(v).unwrap();
        assert_eq!(e.text(), None);
    }
}
