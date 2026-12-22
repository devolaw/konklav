//! Stuck work: a linked Kanban card the room is waiting on that is not going anywhere.
//!
//! The engine holds a continuation round while linked work is "in flight" (any card that is not done / blocked / archived), because
//! an empty round would only produce chat. That rule assumes the card will eventually finish or block. A card that is `ready` with no
//! worker (the dispatcher keeps skipping it, the assignee is rate-limited, its profile is gone) or `running` with a dead worker never
//! will, so the room waited forever. Pure functions over what Hermes already says about the card; nothing here writes to the board.

use pp_contracts::BoardTaskRow;

/// Hermes diagnostic kinds that mean "nobody is making this card progress" (see `kanban_diagnostics.py`).
pub const STUCK_KINDS: &[&str] = &[
    "stranded_in_ready",
    "stale_running",
    "repeated_crashes",
    "repeated_failures",
    "review_dependency_deadlock",
    "block_unblock_cycling",
];

/// Without a Hermes diagnostic, a `ready`/`running` card with no board activity for this long (seconds) counts as stuck.
pub const QUIET_FALLBACK_SECS: i64 = 3 * 3600;

#[derive(Debug, Clone, PartialEq)]
pub struct StuckCard {
    pub task_id: String,
    pub title: String,
    pub assignee: String,
    pub status: String,
    /// Seconds the card has been going nowhere (0 = unknown).
    pub age_secs: i64,
    /// One plain sentence: Hermes' own words when it has a diagnostic, else the app's quiet-time finding.
    pub reason: String,
    /// `hermes` (Hermes' diagnostic) or `app` (quiet-time fallback).
    pub source: &'static str,
}

fn terminal(status: &str) -> bool {
    matches!(status, "done" | "blocked" | "archived")
}

/// Is this card stuck right now? `now` is epoch seconds.
pub fn assess(task: &BoardTaskRow, now: f64) -> Option<StuckCard> {
    if terminal(&task.status) {
        return None;
    }
    let who = task.assignee.clone().unwrap_or_else(|| "nobody".into());
    // Hermes' own verdict first: error/critical only (a warning is "maybe slow", not "stuck").
    let worst = task
        .diagnostics
        .iter()
        .filter(|d| {
            STUCK_KINDS.contains(&d.kind.as_str())
                && matches!(d.severity.as_str(), "error" | "critical")
        })
        .max_by_key(|d| d.age_seconds);
    if let Some(d) = worst {
        return Some(StuckCard {
            task_id: task.id.clone(),
            title: task.title.clone(),
            assignee: who,
            status: task.status.clone(),
            age_secs: d.age_seconds,
            reason: if d.title.is_empty() {
                d.kind.replace('_', " ")
            } else {
                d.title.clone()
            },
            source: "hermes",
        });
    }
    if matches!(task.status.as_str(), "ready" | "running") && task.last_activity_at > 0.0 {
        let quiet = (now - task.last_activity_at) as i64;
        if quiet >= QUIET_FALLBACK_SECS {
            return Some(StuckCard {
                task_id: task.id.clone(),
                title: task.title.clone(),
                assignee: who,
                status: task.status.clone(),
                age_secs: quiet,
                reason: format!("No board activity for {}", human_age(quiet)),
                source: "app",
            });
        }
    }
    None
}

/// `17.6h` / `45m`.
pub fn human_age(secs: i64) -> String {
    if secs >= 3600 {
        format!("{:.1}h", secs as f64 / 3600.0)
    } else {
        format!("{}m", (secs / 60).max(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pp_contracts::TaskDiagnostic;

    fn card(status: &str) -> BoardTaskRow {
        BoardTaskRow {
            id: "t1".into(),
            board: "b".into(),
            title: "Produce the packet".into(),
            body: String::new(),
            status: status.into(),
            assignee: Some("atelier".into()),
            result: None,
            created_at: 1.0,
            diagnostics: vec![],
            last_activity_at: 0.0,
        }
    }
    fn diag(kind: &str, sev: &str, age: i64) -> TaskDiagnostic {
        TaskDiagnostic {
            kind: kind.into(),
            severity: sev.into(),
            title: format!("{kind} {age}"),
            age_seconds: age,
        }
    }

    #[test]
    fn hermes_error_or_critical_diagnostic_of_a_stuck_kind_makes_the_card_stuck_with_hermes_words()
    {
        let mut c = card("ready");
        c.diagnostics = vec![diag("stranded_in_ready", "critical", 63376)];
        let s = assess(&c, 100.0).unwrap();
        assert_eq!(
            (s.source, s.age_secs, s.reason.as_str(), s.assignee.as_str()),
            ("hermes", 63376, "stranded_in_ready 63376", "atelier")
        );
    }

    #[test]
    fn a_warning_or_an_unrelated_kind_is_not_stuck() {
        let mut c = card("ready");
        c.diagnostics = vec![
            diag("stranded_in_ready", "warning", 1900),
            diag("comment", "critical", 9999),
        ];
        assert_eq!(assess(&c, 100.0), None);
    }

    #[test]
    fn finished_cards_are_never_stuck_even_with_a_diagnostic() {
        for s in ["done", "blocked", "archived"] {
            let mut c = card(s);
            c.diagnostics = vec![diag("stranded_in_ready", "critical", 99999)];
            assert_eq!(assess(&c, 100.0), None, "{s}");
        }
    }

    #[test]
    fn quiet_fallback_needs_ready_or_running_and_three_hours_of_silence() {
        let mut c = card("running");
        c.last_activity_at = 1000.0;
        assert_eq!(assess(&c, 1000.0 + 3.0 * 3600.0 - 1.0), None);
        let s = assess(&c, 1000.0 + 3.0 * 3600.0).unwrap();
        assert_eq!(
            (s.source, s.reason.as_str()),
            ("app", "No board activity for 3.0h")
        );
        let mut todo = card("todo");
        todo.last_activity_at = 1.0;
        assert_eq!(
            assess(&todo, 1e9),
            None,
            "a todo card waits for its parents by design"
        );
        assert_eq!(
            assess(&card("ready"), 1e9),
            None,
            "unknown activity time is never guessed"
        );
    }

    #[test]
    fn human_age_reads_naturally() {
        assert_eq!(
            (human_age(45 * 60).as_str(), human_age(63376).as_str()),
            ("45m", "17.6h")
        );
    }
}
