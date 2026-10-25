//! "Remove this room": the confirmation model and the app-side tidy-up. Pure / file-only, unit-tested without Hermes.
//!
//! Hermes' `groups.disband` does the real work (stops queued and running turns, closes routes, leaves a tombstone: the room id stays taken).
//! The app then forgets the room: allowlist entry, saved UI state, and the observer's state file (moved aside, never deleted).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct RemoveForm {
    pub room_id: String,
    pub name: String,
    pub members: usize,
    pub messages: i64,
    pub armed: bool,
    pub cards_running: usize,
    pub sends_on: bool,
    pub typed: String,
    pub busy: bool,
    pub error: Option<String>,
}

impl RemoveForm {
    /// What the owner has to type: the room's name (its id when it has no name).
    pub fn expected(&self) -> String {
        let n = self.name.trim();
        if n.is_empty() { self.room_id.clone() } else { n.to_string() }
    }

    pub fn can_confirm(&self) -> bool {
        !self.busy && self.typed.trim() == self.expected()
    }

    /// Plain-words consequences, shown before the owner confirms.
    pub fn consequences(&self) -> Vec<String> {
        let mut v = vec![
            "Hermes stops any turns that are queued or running in this room and closes it. This cannot be undone: the room id stays taken, so a room with the same id can never be created again.".to_string(),
            "The messages stay in Hermes' database but the room disappears from every list.".to_string(),
            "The app stops watching it, removes it from the send allowlist, and moves its state file to the 'removed' folder in the data directory.".to_string(),
            "Kanban cards and boards are not touched, but cards linked to this room will no longer wake any room.".to_string(),
        ];
        if self.armed {
            v.insert(0, "The app is currently armed on this room and will stop continuing it.".to_string());
        }
        if self.cards_running > 0 {
            v.insert(0, format!("{} linked card{} still running: {} will finish and report to no room.", self.cards_running, if self.cards_running == 1 { " is" } else { "s are" }, if self.cards_running == 1 { "it" } else { "they" }));
        }
        v
    }
}

/// The room's file name inside `state/` (same rule as the observer's persistence).
pub fn state_file(dir: &Path, room_id: &str) -> PathBuf {
    let safe: String = room_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    dir.join("state").join(format!("{safe}.v1.json"))
}

/// Forget the room on disk: take it off the send allowlist and move its state file to `removed/`. Returns one line per thing that
/// went wrong (empty = all tidy). Never deletes the state file, so a mistake can be undone by moving it back.
pub fn tidy(dir: &Path, room_id: &str, stamp: i64) -> Vec<String> {
    let mut problems = vec![];
    let loaded = pp_daemon::config::load(dir);
    if loaded.config.allows_sends(room_id) {
        let mut cfg = loaded.config;
        cfg.deny(room_id, &format!("DENY {room_id}: the room was removed in the app"));
        if let Err(e) = cfg.save(dir) {
            problems.push(format!("the send allowlist could not be updated: {e}"));
        }
    }
    let src = state_file(dir, room_id);
    if src.exists() {
        let dst_dir = dir.join("removed");
        let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let dst = dst_dir.join(format!("{name}.{stamp}"));
        if let Err(e) = std::fs::create_dir_all(&dst_dir).and_then(|_| std::fs::rename(&src, &dst)) {
            problems.push(format!("the state file could not be moved aside: {e}"));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> RemoveForm {
        RemoveForm { room_id: "pp-x-1".into(), name: " Absolue Development ".into(), members: 6, messages: 12, armed: false, cards_running: 0, sends_on: false, typed: String::new(), busy: false, error: None }
    }

    #[test]
    fn the_button_needs_the_exact_room_name_and_never_while_busy() {
        let mut f = form();
        assert_eq!(f.expected(), "Absolue Development");
        assert!(!f.can_confirm());
        f.typed = "absolue development".into();
        assert!(!f.can_confirm(), "case matters");
        f.typed = "  Absolue Development ".into();
        assert!(f.can_confirm(), "surrounding spaces do not");
        f.busy = true;
        assert!(!f.can_confirm());
        let mut nameless = form();
        nameless.name = "  ".into();
        nameless.typed = "pp-x-1".into();
        assert!(nameless.can_confirm(), "a room without a name is confirmed by its id");
    }

    #[test]
    fn consequences_warn_about_armed_rooms_and_running_cards() {
        let calm = form().consequences();
        assert!(calm.iter().any(|c| c.contains("cannot be undone")) && !calm.iter().any(|c| c.contains("armed")));
        let mut f = form();
        f.armed = true;
        f.cards_running = 2;
        let c = f.consequences();
        assert!(c[0].contains("2 linked cards are still running: they will finish"), "{}", c[0]);
        assert!(c.iter().any(|x| x.contains("armed")));
        f.cards_running = 1;
        assert!(f.consequences()[0].contains("1 linked card is still running"));
    }

    #[test]
    fn tidy_takes_the_room_off_the_allowlist_and_moves_the_state_file_aside() {
        let dir = std::env::temp_dir().join(format!("pp-remove-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("state")).unwrap();
        let mut cfg = pp_daemon::config::Config::default();
        cfg.allow("pp-x-1", "test");
        cfg.allow("pp-keep", "test");
        cfg.save(&dir).unwrap();
        std::fs::write(state_file(&dir, "pp-x-1"), "{\"a\":1}").unwrap();
        std::fs::write(state_file(&dir, "pp-keep"), "{\"b\":2}").unwrap();
        assert!(tidy(&dir, "pp-x-1", 77).is_empty());
        let after = pp_daemon::config::load(&dir).config;
        assert!(!after.allows_sends("pp-x-1") && after.allows_sends("pp-keep"), "only this room leaves the allowlist");
        assert!(!state_file(&dir, "pp-x-1").exists() && state_file(&dir, "pp-keep").exists());
        assert_eq!(std::fs::read_to_string(dir.join("removed").join("pp-x-1.v1.json.77")).unwrap(), "{\"a\":1}", "moved, not deleted");
        // nothing to tidy (a room that never had a state file or allowlist entry) is fine, and repeating is harmless
        assert!(tidy(&dir, "pp-x-1", 78).is_empty());
        assert!(tidy(&dir, "pp-never", 79).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
