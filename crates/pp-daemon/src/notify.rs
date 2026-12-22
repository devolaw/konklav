//! What deserves the owner's attention, as pure functions over `Status` (testable without a screen).
//! - `transitions(prev, next)`: notifications for changes between two consecutive statuses
//! - `tray_state(statuses)`: the single state shown by the tray icon
use crate::service::Status;
use pp_core::model::DisarmReason;

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    /// Stable id for de-duplication (e.g. "chair_done:<goal>", "card:<task>:<status>", "att:<kind>").
    pub key: String,
    /// Attention kind when this note comes from an attention row (cooldown applies per kind).
    pub kind: Option<String>,
    pub title: String,
    pub body: String,
}

const CARD_STATES: [&str; 3] = ["done", "blocked", "review"];

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// Notifications for what changed from `prev` to `next` (the first status ever seen is a baseline, never notified).
pub fn transitions(room_name: &str, prev: &Status, next: &Status) -> Vec<Note> {
    let mut out = vec![];
    let title = format!("Konklav — {}", clip(room_name, 60));

    // Chair declared the goal fulfilled
    if next.disarm_reason == Some(DisarmReason::ChairDone)
        && !next.armed
        && prev.disarm_reason != Some(DisarmReason::ChairDone)
    {
        out.push(Note {
            key: format!("chair_done:{}", next.goal_id.clone().unwrap_or_default()),
            kind: None,
            title: title.clone(),
            body: "The Chair declared the goal fulfilled. Continuation stopped.".into(),
        });
    }

    // Linked cards that reached done / blocked / review
    for t in &next.tasks {
        let Some(st) = t.status.as_deref().filter(|s| CARD_STATES.contains(s)) else {
            continue;
        };
        let before = prev
            .tasks
            .iter()
            .find(|p| p.id == t.id)
            .and_then(|p| p.status.as_deref());
        if before != Some(st) {
            let name = t
                .title
                .as_deref()
                .map(|s| clip(s, 80))
                .unwrap_or_else(|| t.id.clone());
            out.push(Note {
                key: format!("card:{}:{}", t.id, st),
                kind: None,
                title: title.clone(),
                body: format!("Card {} is {} ({}).", t.id, st, name),
            });
        }
    }

    // Hermes is waiting for the owner before the room can go on (a stalled member turn to retry, an approval…)
    for p in &next.native_pending {
        if !prev.native_pending.contains(p) {
            out.push(Note {
                key: format!("native:{}:{}", p.kind, p.task_id),
                kind: None,
                title: title.clone(),
                body: if p.kind == "retry" {
                    "A member's turn stalled. The discussion cannot go on until you retry it (open the room in Konklav).".into()
                } else {
                    format!("Hermes is waiting for your decision ({}). Open the room in Konklav.", p.kind)
                },
            });
        }
    }

    // New attention rows (holds, errors, limits). The Chair-done row is covered above.
    for a in &next.attention {
        if prev.attention.contains(a) || a.kind == "chair_fulfilled" {
            continue;
        }
        out.push(Note {
            key: format!("att:{}:{}", a.kind, a.at),
            kind: Some(a.kind.clone()),
            title: title.clone(),
            body: clip(&a.reason, 200),
        });
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayState {
    Idle,
    Armed(usize),
    /// Something needs the owner (limit hit, errors, Hermes unreachable, unsaved state).
    Attention(usize),
    /// A council member asked the owner something that is still unanswered (rooms count).
    NeedsYou(usize),
}

/// Holds that are the normal resting state of an armed room, not problems.
const BENIGN_HOLDS: [&str; 3] = ["no_change_wait:", "waiting_native:", "catching_up:"];

pub fn needs_attention(s: &Status) -> bool {
    let real_error = s.armed
        && s.last_error
            .as_deref()
            .is_some_and(|e| !BENIGN_HOLDS.iter().any(|b| e.starts_with(b)));
    s.limit_hit
        || !s.native_pending.is_empty()
        || s.save_uncertain
        || s.consecutive_failures >= 3
        || real_error
}

/// Like [`tray_state`], but a room with an unanswered question for the owner outranks everything else.
pub fn tray_state_with_asks(statuses: &[Status], rooms_with_open_asks: usize) -> TrayState {
    if rooms_with_open_asks > 0 {
        return TrayState::NeedsYou(rooms_with_open_asks);
    }
    tray_state(statuses)
}

pub fn tray_state(statuses: &[Status]) -> TrayState {
    let attn = statuses.iter().filter(|s| needs_attention(s)).count();
    if attn > 0 {
        return TrayState::Attention(attn);
    }
    let armed = statuses.iter().filter(|s| s.armed).count();
    if armed > 0 {
        TrayState::Armed(armed)
    } else {
        TrayState::Idle
    }
}

pub fn tray_tooltip(s: TrayState) -> String {
    match s {
        TrayState::Idle => "Konklav — idle".into(),
        TrayState::Armed(n) => format!(
            "Konklav — watching {n} room{}",
            if n == 1 { "" } else { "s" }
        ),
        TrayState::NeedsYou(n) => format!(
            "Konklav — {n} room{} waiting for your answer",
            if n == 1 { "" } else { "s" }
        ),
        TrayState::Attention(n) => format!(
            "Konklav — {n} room{} need attention",
            if n == 1 { "" } else { "s" }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{Phase, TaskView};
    use pp_core::model::{Attention, Ownership};

    pub fn st() -> Status {
        Status {
            room_id: "r".into(),
            phase: Phase::Idle,
            last_outcome: "quiet".into(),
            consecutive_failures: 0,
            next_delay_ms: 5000,
            observed_at_ms: 1,
            ownership: Ownership::ProcessLock,
            sends_enabled: true,
            has_record: true,
            armed: true,
            disarm_reason: None,
            last_error: None,
            room_cursor: 0,
            pending: 0,
            outstanding: None,
            target: None,
            goal_id: Some("g1".into()),
            chair: None,
            board: None,
            tasks: vec![],
            rounds_used: 0,
            rounds_cap: None,
            limit_hit: false,
            mentioned_cards: vec![],
            native_pending: vec![],
            native_ignored: vec![],
            member_trouble: vec![],
            stuck_work: vec![],
            trouble_held: false,
            save_uncertain: false,
            attention: vec![],
            revision: 0,
        }
    }

    #[test]
    fn nothing_changed_means_no_notifications() {
        assert!(transitions("R", &st(), &st()).is_empty());
    }

    #[test]
    fn chair_done_notifies_once() {
        let prev = st();
        let mut next = st();
        next.armed = false;
        next.disarm_reason = Some(DisarmReason::ChairDone);
        let n = transitions("Room", &prev, &next);
        assert_eq!(n.len(), 1);
        assert!(n[0].body.contains("Chair declared") && n[0].key == "chair_done:g1");
        assert!(transitions("Room", &next, &next).is_empty(), "already seen");
    }

    #[test]
    fn cards_notify_on_first_appearance_in_a_terminal_state_and_on_change_only() {
        let prev = st();
        let mut next = st();
        next.tasks = vec![
            TaskView {
                id: "t1".into(),
                title: Some("Build".into()),
                status: Some("done".into()),
            },
            TaskView {
                id: "t2".into(),
                title: Some("Other".into()),
                status: Some("running".into()),
            },
        ];
        let n = transitions("R", &prev, &next);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].key, "card:t1:done");
        assert!(transitions("R", &next, &next).is_empty());
        let mut later = next.clone();
        later.tasks[1].status = Some("blocked".into());
        let n = transitions("R", &next, &later);
        assert_eq!(
            n.iter().map(|x| x.key.as_str()).collect::<Vec<_>>(),
            vec!["card:t2:blocked"]
        );
    }

    #[test]
    fn new_attention_rows_notify_but_the_chair_row_is_not_doubled_and_old_rows_are_ignored() {
        let old = Attention {
            kind: "source_error".into(),
            reason: "old".into(),
            at: 1,
        };
        let mut prev = st();
        prev.attention = vec![old.clone()];
        let mut next = prev.clone();
        next.attention.push(Attention {
            kind: "round_limit".into(),
            reason: "x".repeat(500),
            at: 2,
        });
        next.attention.push(Attention {
            kind: "chair_fulfilled".into(),
            reason: "done".into(),
            at: 3,
        });
        let n = transitions("R", &prev, &next);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].kind.as_deref(), Some("round_limit"));
        assert!(n[0].body.chars().count() <= 201, "body clipped");
    }

    #[test]
    fn hostile_room_and_card_names_are_just_text_and_clipped() {
        let prev = st();
        let mut next = st();
        next.tasks = vec![TaskView {
            id: "t1".into(),
            title: Some("\"; do shell script \"rm -rf ~\" --".repeat(10)),
            status: Some("done".into()),
        }];
        let n = transitions(&"A".repeat(500), &prev, &next);
        assert!(n[0].title.chars().count() < 100 && n[0].body.chars().count() < 160);
    }

    #[test]
    fn tray_state_prefers_attention_over_armed_over_idle() {
        let mut idle = st();
        idle.armed = false;
        assert_eq!(tray_state(&[idle.clone()]), TrayState::Idle);
        assert_eq!(tray_state(&[idle.clone(), st()]), TrayState::Armed(1));
        let mut hit = st();
        hit.limit_hit = true;
        assert_eq!(
            tray_state(&[idle.clone(), st(), hit.clone()]),
            TrayState::Attention(1)
        );
        let mut flaky = st();
        flaky.consecutive_failures = 3;
        assert_eq!(tray_state(&[flaky]), TrayState::Attention(1));
        let mut err_but_disarmed = idle;
        err_but_disarmed.last_error = Some("x".into());
        assert_eq!(
            tray_state(&[err_but_disarmed]),
            TrayState::Idle,
            "a disarmed room's old error is not an alarm"
        );
        assert_eq!(tray_state(&[]), TrayState::Idle);
        assert!(tray_tooltip(TrayState::Attention(2)).contains("2 rooms need attention"));
    }
}

#[cfg(test)]
mod tray_tests {
    use super::tests::st;
    use super::*;

    #[test]
    fn a_stalled_turn_notifies_once_and_turns_the_tray_to_attention() {
        use pp_core::runner::NativePending;
        let prev = st();
        let mut next = st();
        next.native_pending = vec![NativePending {
            kind: "retry".into(),
            task_id: "dtask:abc".into(),
        }];
        let notes = transitions("Absolute Development", &prev, &next);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].key, "native:retry:dtask:abc");
        assert!(
            notes[0].body.contains("stalled") && notes[0].title.contains("Absolute Development")
        );
        assert!(
            transitions("r", &next, &next).is_empty(),
            "still pending: no repeat"
        );
        assert!(needs_attention(&next) && !needs_attention(&prev));
        assert_eq!(tray_state(&[next]), TrayState::Attention(1));
    }

    #[test]
    fn an_unanswered_question_outranks_every_other_tray_state_and_resting_holds_are_not_problems() {
        let mut quiet = st();
        quiet.armed = true;
        quiet.last_error = Some(
            "no_change_wait: Council idle — no new decision; waiting for input or a linked result."
                .into(),
        );
        assert!(
            !needs_attention(&quiet),
            "an idle council is not an attention state"
        );
        quiet.last_error = Some("waiting_native: the room is still working".into());
        assert!(!needs_attention(&quiet));
        quiet.last_error = Some("source_error: Room catch-up failed".into());
        assert!(needs_attention(&quiet));
        let mut limit = st();
        limit.limit_hit = true;
        assert_eq!(
            tray_state_with_asks(&[limit.clone()], 0),
            TrayState::Attention(1)
        );
        assert_eq!(tray_state_with_asks(&[limit], 2), TrayState::NeedsYou(2));
        assert_eq!(tray_state_with_asks(&[], 0), TrayState::Idle);
        assert!(tray_tooltip(TrayState::NeedsYou(1)).contains("1 room waiting for your answer"));
    }
}
