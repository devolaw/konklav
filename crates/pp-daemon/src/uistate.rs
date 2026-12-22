//! Small owner-side reading state kept next to config.json: where you last looked in each room and which
//! questions you dismissed. Local convenience only — losing or corrupting it just shows a few extra items,
//! so a bad file is ignored (never blocks the app) and writes are atomic.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_DISMISSED: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RoomUi {
    #[serde(default)]
    pub last_seen_seq: i64,
    /// `seq` of asks the owner dismissed.
    #[serde(default)]
    pub dismissed: Vec<i64>,
    /// The Kanban board chosen for this room when it was created (pre-selected when arming).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_board: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UiState {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub rooms: BTreeMap<String, RoomUi>,
}

pub fn path(dir: &Path) -> PathBuf {
    dir.join("ui-state.json")
}

pub fn load(dir: &Path) -> UiState {
    std::fs::read_to_string(path(dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

impl UiState {
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let p = path(dir);
        let tmp = p.with_extension("json.tmp");
        {
            let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
            f.write_all(
                serde_json::to_string_pretty(self)
                    .map_err(|e| e.to_string())?
                    .as_bytes(),
            )
            .map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }

    /// Drop everything remembered about a room (it was removed).
    pub fn forget(&mut self, room: &str) -> bool {
        self.rooms.remove(room).is_some()
    }

    pub fn default_board(&self, room: &str) -> String {
        self.rooms
            .get(room)
            .map(|r| r.default_board.clone())
            .unwrap_or_default()
    }

    pub fn set_default_board(&mut self, room: &str, board: &str) -> bool {
        let r = self.rooms.entry(room.to_string()).or_default();
        if r.default_board == board {
            return false;
        }
        r.default_board = board.to_string();
        true
    }

    pub fn last_seen(&self, room: &str) -> i64 {
        self.rooms.get(room).map_or(0, |r| r.last_seen_seq)
    }

    /// Only ever moves forward.
    pub fn mark_seen(&mut self, room: &str, seq: i64) -> bool {
        let r = self.rooms.entry(room.to_string()).or_default();
        if seq > r.last_seen_seq {
            r.last_seen_seq = seq;
            true
        } else {
            false
        }
    }

    pub fn dismiss(&mut self, room: &str, ask_seq: i64) -> bool {
        let r = self.rooms.entry(room.to_string()).or_default();
        if r.dismissed.contains(&ask_seq) {
            return false;
        }
        r.dismissed.push(ask_seq);
        if r.dismissed.len() > MAX_DISMISSED {
            let drop = r.dismissed.len() - MAX_DISMISSED;
            r.dismissed.drain(0..drop);
        }
        true
    }

    pub fn is_dismissed(&self, room: &str, ask_seq: i64) -> bool {
        self.rooms
            .get(room)
            .is_some_and(|r| r.dismissed.contains(&ask_seq))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "pp-uistate-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn seen_only_moves_forward_and_dismissals_are_per_room_and_bounded() {
        let mut s = UiState::default();
        assert!(
            s.mark_seen("r1", 10)
                && !s.mark_seen("r1", 5)
                && s.last_seen("r1") == 10
                && s.last_seen("r2") == 0
        );
        assert!(s.dismiss("r1", 56) && !s.dismiss("r1", 56));
        assert!(s.is_dismissed("r1", 56) && !s.is_dismissed("r2", 56) && !s.is_dismissed("r1", 57));
        for i in 0..300 {
            s.dismiss("r1", 1000 + i);
        }
        assert_eq!(s.rooms["r1"].dismissed.len(), MAX_DISMISSED);
        assert!(
            s.is_dismissed("r1", 1299) && !s.is_dismissed("r1", 56),
            "oldest are dropped first"
        );
    }

    #[test]
    fn round_trips_atomically_and_a_bad_file_is_ignored_not_fatal() {
        let d = tmp();
        let mut s = UiState::default();
        s.mark_seen("r", 7);
        s.dismiss("r", 3);
        s.save(&d).unwrap();
        assert!(!d.join("ui-state.json.tmp").exists());
        assert_eq!(load(&d), s);
        std::fs::write(path(&d), "{ not json").unwrap();
        assert_eq!(load(&d), UiState::default());
        assert_eq!(load(&tmp()), UiState::default());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_rooms_default_board_is_remembered_and_old_files_still_load() {
        let mut s = UiState::default();
        assert_eq!(s.default_board("hosted:r"), "");
        assert!(s.set_default_board("hosted:r", "parliament-x"));
        assert!(!s.set_default_board("hosted:r", "parliament-x"));
        assert_eq!(s.default_board("hosted:r"), "parliament-x");
        let back: UiState = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.default_board("hosted:r"), "parliament-x");
        let old: UiState = serde_json::from_str(
            r#"{"version":1,"rooms":{"hosted:a":{"last_seen_seq":4,"dismissed":[1]}}}"#,
        )
        .unwrap();
        assert_eq!(
            (
                old.last_seen("hosted:a"),
                old.default_board("hosted:a").as_str()
            ),
            (4, "")
        );
    }

    #[test]
    fn forgetting_a_room_drops_only_that_room() {
        let mut s = UiState::default();
        s.mark_seen("hosted:a", 5);
        s.set_default_board("hosted:b", "x");
        assert!(s.forget("hosted:a") && !s.forget("hosted:a"));
        assert_eq!(
            (
                s.last_seen("hosted:a"),
                s.default_board("hosted:b").as_str()
            ),
            (0, "x")
        );
    }
}
