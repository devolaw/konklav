//! Owner-controlled send policy. Default: NO room may be sent to. A room is added only by an explicit
//! owner action (`pp-app --allow-sends <room_id>`), never by the UI or by the observer itself.
//! A missing file means "no rooms"; an unreadable/corrupt file also means "no rooms" (fail closed).
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub version: u32,
    /// Hosted room ids that may receive sends from this app (compose AND automated roots).
    #[serde(default)]
    pub send_allowlist: Vec<String>,
    /// Free-text record of who allowed what and when.
    #[serde(default)]
    pub notes: Vec<String>,
    /// Optional absolute path of the `hermes` executable (GUI launches have no shell PATH).
    #[serde(default)]
    pub hermes_bin: Option<String>,
    /// Soft cap on continuation rounds per goal; reaching it holds (nothing dropped) until the owner continues.
    /// Missing => 20. Explicit `null` => unlimited.
    #[serde(default = "default_round_limit")]
    pub soft_round_limit: Option<u32>,
    /// macOS notifications for chair-done / attention / finished cards. Missing => on.
    #[serde(default = "default_true")]
    pub notifications: bool,
    /// Rounds ask the council to write owner questions as `Ask-Owner:` lines and not to restate settled points. Missing => on.
    #[serde(default = "default_true")]
    pub ask_convention: bool,
    /// Rounds ask the Chair to write a plain-language `Briefing:` block at milestones. Missing => on.
    #[serde(default = "default_true")]
    pub briefing_convention: bool,
}

fn default_round_limit() -> Option<u32> {
    Some(20)
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub config: Config,
    /// True when a file existed but could not be parsed (treated as an empty allowlist).
    pub corrupt: bool,
}

pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join("config.json")
}

pub fn load(data_dir: &Path) -> Loaded {
    match std::fs::read_to_string(path(data_dir)) {
        Ok(raw) => match serde_json::from_str::<Config>(&raw) {
            Ok(config) => Loaded {
                config,
                corrupt: false,
            },
            Err(_) => Loaded {
                config: Config::default(),
                corrupt: true,
            },
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Loaded {
            config: Config::default(),
            corrupt: false,
        },
        Err(_) => Loaded {
            config: Config::default(),
            corrupt: true,
        },
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 0,
            send_allowlist: vec![],
            notes: vec![],
            hermes_bin: None,
            soft_round_limit: default_round_limit(),
            notifications: true,
            ask_convention: true,
            briefing_convention: true,
        }
    }
}

impl Config {
    pub fn allows_sends(&self, room_id: &str) -> bool {
        self.send_allowlist.iter().any(|r| r == room_id)
    }

    pub fn allow(&mut self, room_id: &str, note: &str) {
        if !self.allows_sends(room_id) {
            self.send_allowlist.push(room_id.to_string());
        }
        self.notes.push(note.to_string());
        self.version = 1;
    }

    pub fn deny(&mut self, room_id: &str, note: &str) {
        self.send_allowlist.retain(|r| r != room_id);
        self.notes.push(note.to_string());
        self.version = 1;
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        let p = path(data_dir);
        let tmp = p.with_extension("json.tmp");
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(serde_json::to_string_pretty(self).unwrap().as_bytes())
            .map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pp-cfg-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn default_allows_nothing() {
        let l = load(&dir("none"));
        assert!(!l.corrupt && !l.config.allows_sends("any"));
    }

    #[test]
    fn allow_then_reload_and_deny() {
        let d = dir("rt");
        let mut c = Config::default();
        c.allow("room-a", "owner approved 2026-10-20");
        c.save(&d).unwrap();
        let l = load(&d);
        assert!(l.config.allows_sends("room-a") && !l.config.allows_sends("room-b"));
        let mut c = l.config;
        c.deny("room-a", "revoked");
        c.save(&d).unwrap();
        assert!(!load(&d).config.allows_sends("room-a"));
        assert_eq!(load(&d).config.notes.len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn corrupt_file_fails_closed() {
        let d = dir("bad");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(path(&d), "{ nope").unwrap();
        let l = load(&d);
        assert!(l.corrupt && !l.config.allows_sends("anything"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn round_limit_defaults_to_20_null_means_unlimited_and_notifications_default_on() {
        let d = dir("lim");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(path(&d), "{}").unwrap();
        let c = load(&d).config;
        assert_eq!((c.soft_round_limit, c.notifications), (Some(20), true));
        std::fs::write(
            path(&d),
            r#"{"soft_round_limit":null,"notifications":false}"#,
        )
        .unwrap();
        let c = load(&d).config;
        assert_eq!((c.soft_round_limit, c.notifications), (None, false));
        std::fs::write(path(&d), r#"{"soft_round_limit":5}"#).unwrap();
        assert_eq!(load(&d).config.soft_round_limit, Some(5));
        assert_eq!(load(&dir("absent")).config.soft_round_limit, Some(20));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn allow_is_idempotent() {
        let mut c = Config::default();
        c.allow("r", "a");
        c.allow("r", "b");
        assert_eq!(c.send_allowlist, vec!["r"]);
    }
}
