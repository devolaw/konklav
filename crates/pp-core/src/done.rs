//! Rev5 §5.3 — deterministic fresh Chair done-token acceptance (provenance/freshness only;
//! whether the goal is *fulfilled* is the Chair's call).
use crate::model::{BridgeRecord, RootIntent};
use pp_contracts::RoomEvent;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoneRejection {
    NotCommitted,
    LineageUnknown,
    LineageOtherGoal,
    ProvisionalInitialRoot,
    NotStrictlyLaterThanHuman,
    SupersededByStop,
    NoFreshToken,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DoneVerdict {
    Accepted {
        event: RoomEvent,
    },
    Rejected {
        event: Option<RoomEvent>,
        reason: DoneRejection,
        detail: Option<String>,
    },
}

impl DoneVerdict {
    pub fn is_accepted(&self) -> bool {
        matches!(self, Self::Accepted { .. })
    }
    pub fn reason(&self) -> Option<DoneRejection> {
        match self {
            Self::Rejected { reason, .. } => Some(*reason),
            _ => None,
        }
    }
}

/// Recorded bridge-issued roots by native id AND client id.
pub type IssuedRoots = HashMap<String, RootIntent>;

fn rej(event: Option<&RoomEvent>, reason: DoneRejection, detail: Option<String>) -> DoneVerdict {
    DoneVerdict::Rejected {
        event: event.cloned(),
        reason,
        detail,
    }
}

fn str_field<'a>(e: &'a RoomEvent, k: &str) -> Option<&'a str> {
    e.payload.get(k).and_then(Value::as_str)
}

pub fn evaluate_chair_done(
    record: &BridgeRecord,
    events: &[RoomEvent],
    issued: &IssuedRoots,
) -> DoneVerdict {
    if record.chair_member_id.is_empty() || record.goal_id.is_empty() {
        return rej(
            None,
            DoneRejection::LineageUnknown,
            Some("no bound Chair or goal".into()),
        );
    }
    let latest_human = latest_genuine_human(events, |id| issued.contains_key(id)).0;

    let mut candidates: Vec<&RoomEvent> = events
        .iter()
        .filter(|e| {
            e.kind == "message.member"
                && e.actor.kind == "member"
                && e.actor.id == record.chair_member_id
        })
        .collect();
    candidates.sort_by_key(|a| std::cmp::Reverse(a.seq));

    for ev in candidates {
        let text = ev.text().unwrap_or("");
        if !token_exactly_on_own_line(text, &record.goal_id) {
            continue;
        }
        // (1) Committed: a turn.settled referencing this exact member event.
        let committed = events.iter().any(|e| {
            e.kind == "turn.settled"
                && str_field(e, "message_event_id") == Some(ev.event_id.as_str())
        });
        if !committed {
            return rej(Some(ev), DoneRejection::NotCommitted, None);
        }
        // (2) Lineage: the discussion root resolves in this log.
        let Some(disc) = str_field(ev, "discussion_event_id").filter(|s| !s.is_empty()) else {
            return rej(Some(ev), DoneRejection::LineageUnknown, None);
        };
        let Some(root) = events
            .iter()
            .find(|e| e.kind == "message.user" && e.event_id == disc)
        else {
            return rej(
                Some(ev),
                DoneRejection::LineageUnknown,
                Some(format!("root {disc} not in window")),
            );
        };
        match issued.get(&root.event_id) {
            Some(intent) => {
                if intent.trigger_key.goal_id != record.goal_id {
                    return rej(Some(ev), DoneRejection::LineageOtherGoal, None);
                }
                // (3) strict-later than the latest genuine human boundary.
                if intent.target_through_human_seq < latest_human {
                    return rej(
                        Some(ev),
                        DoneRejection::NotStrictlyLaterThanHuman,
                        Some(format!(
                            "root prepared through seq {} < latest human seq {latest_human}",
                            intent.target_through_human_seq
                        )),
                    );
                }
            }
            None => {
                if root.seq <= latest_human {
                    return rej(
                        Some(ev),
                        DoneRejection::ProvisionalInitialRoot,
                        Some(format!("root seq {} is not strictly later than latest human seq {latest_human}", root.seq)),
                    );
                }
                return rej(
                    Some(ev),
                    DoneRejection::LineageUnknown,
                    Some("root not recognized as bridge-issued".into()),
                );
            }
        }
        // (4) No newer native Stop supersedes it.
        if record.latest_stop_seq >= ev.seq {
            return rej(Some(ev), DoneRejection::SupersededByStop, None);
        }
        if let Some(s) = events
            .iter()
            .find(|e| e.kind == "room.stop_requested" && e.seq > ev.seq)
        {
            return rej(
                Some(ev),
                DoneRejection::SupersededByStop,
                Some(format!("stop at seq {}", s.seq)),
            );
        }
        return DoneVerdict::Accepted { event: ev.clone() };
    }
    rej(None, DoneRejection::NoFreshToken, None)
}

/// Whole-line exact token. Fenced (``` / ~~~) examples never count.
pub fn token_exactly_on_own_line(text: &str, goal_id: &str) -> bool {
    let token = crate::model::format_done_token(goal_id);
    let legacy = format!("{}{goal_id}]", crate::model::LEGACY_DONE_TOKEN_PREFIX);
    let mut in_fence = false;
    for raw in text.split('\n') {
        let line = raw.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if line == token || line == legacy {
            return true;
        }
    }
    false
}

/// The app's own side request to the Chair (e.g. a briefing request). It is posted as a `message.user` because that is the only
/// seam Hermes offers, but it is not the owner's input for the goal: it must never become a target, a follow-up or a trigger.
pub fn is_app_request(e: &RoomEvent) -> bool {
    e.kind == "message.user"
        && e.payload
            .get("text")
            .and_then(|t| t.as_str())
            .is_some_and(crate::root::is_briefing_request_text)
}

/// (latest seq, event id) of genuine human `message.user` events — bridge roots excluded by RECORDED id.
pub fn latest_genuine_human(
    events: &[RoomEvent],
    is_issued: impl Fn(&str) -> bool,
) -> (i64, Option<String>) {
    let mut seq = 0;
    let mut id = None;
    for e in events {
        if e.kind != "message.user" || is_issued(&e.event_id) || is_app_request(e) {
            continue;
        }
        if e.seq > seq {
            seq = e.seq;
            id = Some(e.event_id.clone());
        }
    }
    (seq, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    const G: &str = "goal-1";
    const CHAIR: &str = "m-chair";

    /// human(1) -> bridge root(3, prepared through 1) -> chair token(4) -> settled(5)
    fn base() -> (BridgeRecord, Vec<RoomEvent>, IssuedRoots) {
        let mut rec = record(G, CHAIR);
        rec.issued_native_event_ids.push("user:root1".into());
        let mut issued = IssuedRoots::new();
        issued.insert("user:root1".into(), intent(G, "user:root1", 1));
        let ev = vec![
            user_msg(1, "h1", "do the thing"),
            user_msg(3, "user:root1", "automation root"),
            member_msg(
                4,
                "m4",
                CHAIR,
                "user:root1",
                &format!("done\n[KONKLAV_DONE:{G}]"),
            ),
            settled(5, "m4"),
        ];
        (rec, ev, issued)
    }

    #[test]
    fn accepts_committed_chair_token_from_strict_later_bridge_root() {
        let (rec, ev, issued) = base();
        assert!(evaluate_chair_done(&rec, &ev, &issued).is_accepted());
    }

    #[test]
    fn rejects_wrong_member() {
        let (rec, mut ev, issued) = base();
        ev[2].actor.id = "m-other".into();
        assert_eq!(
            evaluate_chair_done(&rec, &ev, &issued).reason(),
            Some(DoneRejection::NoFreshToken)
        );
    }

    #[test]
    fn rejects_partial_publication_without_turn_settled() {
        let (rec, mut ev, issued) = base();
        ev.pop();
        assert_eq!(
            evaluate_chair_done(&rec, &ev, &issued).reason(),
            Some(DoneRejection::NotCommitted)
        );
    }

    #[test]
    fn rejects_token_on_other_goal_root() {
        let (rec, ev, mut issued) = base();
        issued.get_mut("user:root1").unwrap().trigger_key.goal_id = "old-goal".into();
        assert_eq!(
            evaluate_chair_done(&rec, &ev, &issued).reason(),
            Some(DoneRejection::LineageOtherGoal)
        );
    }

    #[test]
    fn newer_human_input_invalidates_the_root_candidate() {
        let (rec, mut ev, issued) = base();
        ev.push(user_msg(6, "h2", "actually also this"));
        assert_eq!(
            evaluate_chair_done(&rec, &ev, &issued).reason(),
            Some(DoneRejection::NotStrictlyLaterThanHuman)
        );
    }

    #[test]
    fn token_in_initial_human_root_episode_is_provisional() {
        let rec = record(G, CHAIR);
        let ev = vec![
            user_msg(1, "h1", "do it"),
            member_msg(2, "m2", CHAIR, "h1", &format!("[KONKLAV_DONE:{G}]")),
            settled(3, "m2"),
        ];
        assert_eq!(
            evaluate_chair_done(&rec, &ev, &IssuedRoots::new()).reason(),
            Some(DoneRejection::ProvisionalInitialRoot)
        );
    }

    #[test]
    fn later_stop_supersedes_a_fresh_token() {
        let (mut rec, mut ev, issued) = base();
        ev.push(stop(6));
        assert_eq!(
            evaluate_chair_done(&rec, &ev, &issued).reason(),
            Some(DoneRejection::SupersededByStop)
        );
        ev.pop();
        rec.latest_stop_seq = 9;
        assert_eq!(
            evaluate_chair_done(&rec, &ev, &issued).reason(),
            Some(DoneRejection::SupersededByStop)
        );
    }

    #[test]
    fn bridge_roots_are_excluded_from_genuine_human_by_recorded_id_not_actor() {
        let (_, ev, issued) = base();
        let (seq, id) = latest_genuine_human(&ev, |i| issued.contains_key(i));
        assert_eq!((seq, id.as_deref()), (1, Some("h1")));
        // Without the recorded id the root counts as human — that is exactly why ids are recorded.
        assert_eq!(latest_genuine_human(&ev, |_| false).0, 3);
    }

    #[test]
    fn token_must_be_whole_line_and_not_fenced_or_inline() {
        assert!(token_exactly_on_own_line("a\n  [KONKLAV_DONE:g]  \nb", "g"));
        assert!(!token_exactly_on_own_line("say [KONKLAV_DONE:g] now", "g"));
        assert!(!token_exactly_on_own_line("> [KONKLAV_DONE:g]", "g"));
        assert!(!token_exactly_on_own_line(
            "```\n[KONKLAV_DONE:g]\n```",
            "g"
        ));
        assert!(!token_exactly_on_own_line("[KONKLAV_DONE:other]", "g"));
        assert!(
            token_exactly_on_own_line("[PATCH_PARLIAMENT_DONE:g]", "g"),
            "pre-rename token still accepted"
        );
        assert!(!token_exactly_on_own_line(
            "[PATCH_PARLIAMENT_DONE:other]",
            "g"
        ));
        // fence closes: a token after the fence counts
        assert!(token_exactly_on_own_line(
            "~~~\nx\n~~~\n[KONKLAV_DONE:g]",
            "g"
        ));
    }
}
