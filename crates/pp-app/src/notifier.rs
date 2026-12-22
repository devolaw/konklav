//! macOS notifications via `osascript`, with text passed as ARGUMENTS (never spliced into script source), so
//! hostile room/card text cannot inject AppleScript.
use pp_daemon::notify::{transitions, Note};
use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::time::{Duration, Instant};

/// The exact argv for `osascript`.
pub fn osascript_args(title: &str, body: &str) -> Vec<String> {
    let clean = |s: &str| {
        s.replace(['\r', '\n'], " ")
            .chars()
            .take(240)
            .collect::<String>()
    };
    vec![
        "-e".into(),
        "on run argv".into(),
        "-e".into(),
        "display notification (item 1 of argv) with title (item 2 of argv)".into(),
        "-e".into(),
        "end run".into(),
        "--".into(),
        clean(body),
        clean(title),
    ]
}

pub fn show(title: &str, body: &str) -> Result<(), String> {
    let o = Command::new("osascript")
        .args(osascript_args(title, body))
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

/// Decides whether a `Note` is sent now: each key once; attention kinds at most once per cooldown.
pub struct Gate {
    seen: HashSet<String>,
    last_by_kind: HashMap<String, Instant>,
    cooldown: Duration,
}

impl Gate {
    pub fn new(cooldown: Duration) -> Self {
        Self {
            seen: HashSet::new(),
            last_by_kind: HashMap::new(),
            cooldown,
        }
    }

    pub fn allow(&mut self, n: &Note, now: Instant) -> bool {
        if !self.seen.insert(n.key.clone()) {
            return false;
        }
        if let Some(kind) = &n.kind {
            if let Some(last) = self.last_by_kind.get(kind) {
                if now.duration_since(*last) < self.cooldown {
                    return false;
                }
            }
            self.last_by_kind.insert(kind.clone(), now);
        }
        true
    }
}

/// Watches one room's status stream and notifies on transitions. The first status is a baseline.
pub fn spawn_watcher(
    room_name: String,
    mut rx: tokio::sync::watch::Receiver<pp_daemon::service::Status>,
    enabled: bool,
) {
    if !enabled {
        return;
    }
    tokio::spawn(async move {
        let mut prev = rx.borrow_and_update().clone();
        let mut gate = Gate::new(Duration::from_secs(600));
        while rx.changed().await.is_ok() {
            let next = rx.borrow_and_update().clone();
            for n in transitions(&room_name, &prev, &next) {
                if gate.allow(&n, Instant::now()) {
                    let (t, b) = (n.title.clone(), n.body.clone());
                    let _ = tokio::task::spawn_blocking(move || show(&t, &b)).await;
                }
            }
            prev = next;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_text_stays_an_argument_and_never_enters_the_script() {
        let evil = "\" & (do shell script \"touch /tmp/pwned\") & \"";
        let a = osascript_args(evil, evil);
        let script: Vec<&String> = a.iter().take(6).collect();
        assert!(
            script.iter().all(|s| !s.contains("pwned")),
            "script lines are constant: {script:?}"
        );
        assert_eq!(a[6], "--");
        assert!(
            a[7].contains("pwned") && a[8].contains("pwned"),
            "text travels only as the trailing argv items"
        );
    }

    #[test]
    fn newlines_are_flattened_and_length_is_bounded() {
        let a = osascript_args("t\nu", &"x".repeat(1000));
        assert!(!a[8].contains('\n') && a[7].chars().count() == 240);
    }

    #[test]
    fn gate_sends_each_key_once_and_throttles_attention_kinds() {
        let mut g = Gate::new(Duration::from_secs(600));
        let t0 = Instant::now();
        let card = Note {
            key: "card:t1:done".into(),
            kind: None,
            title: "t".into(),
            body: "b".into(),
        };
        assert!(g.allow(&card, t0) && !g.allow(&card, t0));
        let a1 = Note {
            key: "att:source_error:1".into(),
            kind: Some("source_error".into()),
            title: "t".into(),
            body: "b".into(),
        };
        let a2 = Note {
            key: "att:source_error:2".into(),
            kind: Some("source_error".into()),
            title: "t".into(),
            body: "b".into(),
        };
        let a3 = Note {
            key: "att:source_error:3".into(),
            kind: Some("source_error".into()),
            title: "t".into(),
            body: "b".into(),
        };
        let other = Note {
            key: "att:round_limit:4".into(),
            kind: Some("round_limit".into()),
            title: "t".into(),
            body: "b".into(),
        };
        assert!(g.allow(&a1, t0));
        assert!(
            !g.allow(&a2, t0 + Duration::from_secs(60)),
            "same kind within 10 min is throttled"
        );
        assert!(
            g.allow(&other, t0 + Duration::from_secs(60)),
            "other kinds are independent"
        );
        assert!(
            g.allow(&a3, t0 + Duration::from_secs(700)),
            "after the cooldown it may notify again"
        );
    }
}
