//! Typed, READ-ONLY wrappers over the Hermes groups/profile RPCs.
use crate::rpc::{RpcClient, RpcError};
use pp_contracts::*;
use serde_json::{json, Value};
use std::time::Duration;

const T: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
pub struct RoomMemberSpec {
    pub member_id: String,
    pub profile: String,
    pub handle: String,
    pub display_name: String,
}

/// A local Hermes profile that can be a room member.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileInfo {
    pub name: String,
    pub display_name: String,
    pub model: String,
}

#[derive(Debug, thiserror::Error)]
pub enum GroupsError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("unexpected response shape: {0}")]
    Shape(String),
}

fn shape<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, GroupsError> {
    serde_json::from_value(v).map_err(|e| GroupsError::Shape(e.to_string()))
}

impl RpcClient {
    /// All hosted rooms, following `next_offset` to the end (bounded to avoid a runaway server).
    pub async fn groups_list(&self) -> Result<Vec<Room>, GroupsError> {
        let mut out = Vec::new();
        let mut offset = 0i64;
        for _ in 0..50 {
            let v = self
                .call("groups.list", json!({"limit": 100, "offset": offset}), T)
                .await?;
            let page: RoomList = shape(v)?;
            out.extend(page.rooms);
            match page.next_offset {
                Some(n) if n > offset => offset = n,
                _ => return Ok(out),
            }
        }
        Ok(out)
    }

    /// One log page after `since_seq` (caller loops while `has_more`).
    pub async fn groups_log(
        &self,
        room_id: &str,
        since_seq: i64,
        limit: u32,
    ) -> Result<LogPage, GroupsError> {
        let v = self
            .call(
                "groups.log",
                json!({"room_id": room_id, "since_seq": since_seq, "limit": limit}),
                T,
            )
            .await?;
        shape(v)
    }

    /// WRITE: create a hosted room (idempotent on `room_id`). Owner-approved callers only.
    pub async fn groups_create(
        &self,
        room_id: &str,
        name: &str,
        members: &[RoomMemberSpec],
    ) -> Result<Room, GroupsError> {
        let members: Vec<Value> = members
            .iter()
            .map(|m| {
                json!({"member_id": m.member_id, "profile": m.profile, "handle": m.handle, "display_name": m.display_name})
            })
            .collect();
        let v = self
            .call(
                "groups.create",
                json!({"room_id": room_id, "name": name, "members": members}),
                T,
            )
            .await?;
        let room = v
            .get("room")
            .cloned()
            .ok_or_else(|| GroupsError::Shape("missing room".into()))?;
        shape(room)
    }

    /// WRITE, PERMANENT: tombstone a hosted room. Used only to remove rooms the UI self-test created itself.
    pub async fn groups_disband(&self, room_id: &str) -> Result<(), GroupsError> {
        self.call("groups.disband", json!({"room_id": room_id}), T)
            .await?;
        Ok(())
    }

    /// Local profiles (READ-ONLY): the only valid `profile` values for room members.
    pub async fn profiles_list(&self) -> Result<Vec<ProfileInfo>, GroupsError> {
        let v = self
            .call("profiles.list", json!({"include_sessions": false}), T)
            .await?;
        let arr = v
            .get("profiles")
            .and_then(Value::as_array)
            .ok_or_else(|| GroupsError::Shape("profiles.list without profiles".into()))?;
        let s = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        Ok(arr
            .iter()
            .filter_map(|p| {
                let name = s(p, "name");
                (!name.is_empty()).then(|| ProfileInfo {
                    display_name: s(p, "display_name"),
                    model: s(p, "model"),
                    name,
                })
            })
            .collect())
    }

    /// Read the Desktop's bot-group mirror from the default profile's ui_meta. Absent => empty.
    pub async fn bot_group_mirror(&self) -> Result<BotGroupMirror, GroupsError> {
        let v = self
            .call("profiles.list", json!({"include_sessions": false}), T)
            .await?;
        let snap = v
            .get("profiles")
            .and_then(Value::as_array)
            .and_then(|a| a.iter().find(|p| p.get("name") == Some(&json!("default"))))
            .and_then(|p| p.get("ui_meta"))
            .and_then(|m| m.get(BOT_GROUP_MIRROR_KEY))
            .cloned();
        match snap {
            Some(s) if s.is_object() => shape(s),
            _ => Ok(BotGroupMirror::default()),
        }
    }
}

/// Normalize either source to transcript lines.
pub fn lines_from_events(events: &[RoomEvent]) -> Vec<Line> {
    events
        .iter()
        .filter_map(|e| {
            let text = e.text()?; // events without text (system/driver) are not transcript lines
            Some(Line {
                id: format!("{}:{}", e.room_id, e.seq),
                author: if e.actor.kind == "user" {
                    "You".to_string()
                } else {
                    e.actor.id.clone()
                },
                is_user: e.actor.kind == "user",
                text: text.to_string(),
                at: e.created_at,
            })
        })
        .collect()
}

pub fn lines_from_mirror(room: &MirrorRoom) -> Vec<Line> {
    room.log
        .iter()
        .enumerate()
        .map(|(i, m)| Line {
            id: m.id.clone().unwrap_or_else(|| format!("m{i}")),
            author: m.from.name.clone(),
            is_user: m.from.kind == "user",
            text: m.text.clone(),
            at: m.at / 1000.0,
        })
        .collect()
}

pub fn summaries(hosted: &[Room], mirror: &BotGroupMirror) -> Vec<GroupSummary> {
    let mut v: Vec<GroupSummary> = hosted
        .iter()
        .filter(|r| r.disbanded_at.is_none())
        .map(|r| GroupSummary {
            key: format!("hosted:{}", r.room_id),
            name: r.name.clone(),
            source: GroupSource::Hosted,
            members: r.members.len(),
            omitted: None,
        })
        .collect();
    v.extend(mirror.rooms.iter().map(|(k, r)| GroupSummary {
        key: format!("mirror:{k}"),
        name: r.name.clone().unwrap_or_else(|| k.clone()),
        source: GroupSource::DesktopMirror,
        members: r.members.len(),
        omitted: r.omitted,
    }));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_without_text_are_not_lines() {
        let e: RoomEvent = serde_json::from_value(json!({"room_id":"r","seq":1,"kind":"driver.x",
            "actor":{"kind":"system","id":"s"},"payload":{}}))
        .unwrap();
        assert!(lines_from_events(&[e]).is_empty());
    }

    #[test]
    fn user_events_are_labelled_you() {
        let e: RoomEvent =
            serde_json::from_value(json!({"room_id":"r","seq":2,"kind":"message.user",
            "actor":{"kind":"user","id":"desktop"},"payload":{"text":"hello"},"created_at":3.0}))
            .unwrap();
        let l = lines_from_events(&[e]);
        assert_eq!(l[0].author, "You");
        assert!(l[0].is_user);
    }

    #[test]
    fn summaries_mark_sources_and_skip_disbanded() {
        let hosted: Vec<Room> = serde_json::from_value(json!([
            {"room_id":"a","name":"A"},
            {"room_id":"b","name":"B","disbanded_at":1.0}]))
        .unwrap();
        let mirror: BotGroupMirror =
            serde_json::from_value(json!({"version":3,"rooms":{"id:z":{"name":"Z","omitted":4}}}))
                .unwrap();
        let s = summaries(&hosted, &mirror);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].source, GroupSource::Hosted);
        assert_eq!(s[1].source, GroupSource::DesktopMirror);
        assert_eq!(s[1].omitted, Some(4));
    }
}
