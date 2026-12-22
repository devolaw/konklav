//! Member health: which council members' turns keep failing, and why. Pure functions over the room log.
//!
//! Hermes writes a `turn.failed` event (with an `error` text) when a member's model call fails and a `turn.settled` event when it works.
//! A member whose NEWEST turns failed is "in trouble". Some causes are persistent (out of credits, bad key): another round would only repeat the
//! failure, so the engine stops spending rounds until the owner has fixed it. Others are intermittent (a provider's content filter, a timeout):
//! they are shown but never stop the room.

use pp_contracts::RoomEvent;
use std::collections::BTreeMap;

/// Consecutive failed turns of one member (newest first) before a PERSISTENT cause holds the automatic rounds.
pub const TROUBLE_AFTER: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    /// Credits, spending limit or quota exhausted.
    Credits,
    /// Rejected key / not authorised.
    Auth,
    /// The provider's content filter refused the input (intermittent).
    Policy,
    /// The turn ran too long or timed out.
    Timeout,
    /// Hermes itself was busy, restarting or not ready (`runtime_draining`, `control_timeout`, ...): the turn never ran. Retrying later works.
    Transient,
    Other,
}

impl ErrorClass {
    /// Another round cannot succeed until the owner changes something.
    pub fn persistent(self) -> bool {
        matches!(self, Self::Credits | Self::Auth)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Credits => "out of credits",
            Self::Auth => "its key was refused",
            Self::Policy => "blocked by a content filter",
            Self::Timeout => "its turn took too long",
            Self::Transient => "Hermes was busy",
            Self::Other => "its turn failed",
        }
    }

    /// What the owner can do about it (shown under the member).
    pub fn advice(self) -> &'static str {
        match self {
            Self::Credits => "Add credit, or give this member another model in Hermes.",
            Self::Auth => "Check this member's key, or give it another model in Hermes.",
            Self::Policy => "Some inputs get refused. The council goes on without this member.",
            Self::Transient => "Hermes was busy. We will try again.",
            Self::Timeout => "This often passes. If it repeats, use a faster model.",
            Self::Other => "See the room in Hermes for details.",
        }
    }
}

/// Classify a provider/Hermes error text.
pub fn classify(error: &str) -> ErrorClass {
    let e = error.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| e.contains(n));
    if has(&[
        "runtime_draining",
        "control_timeout",
        "not ready yet",
        "storage_unavailable",
        "runtime_unavailable",
    ]) {
        ErrorClass::Transient
    } else if has(&[
        "http 402",
        "spending-limit",
        "spending limit",
        "out of credits",
        "run out of credits",
        "insufficient",
        "quota",
        "billing",
        "payment required",
        "credits",
    ]) {
        ErrorClass::Credits
    } else if has(&[
        "http 401",
        "http 403",
        "invalid api key",
        "invalid_api_key",
        "unauthorized",
        "authentication",
    ]) {
        ErrorClass::Auth
    } else if has(&["content_policy", "content policy", "inappropriate content"]) {
        ErrorClass::Policy
    } else if has(&["exceeded its config", "timed out", "timeout"]) {
        ErrorClass::Timeout
    } else {
        ErrorClass::Other
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemberHealth {
    pub member_id: String,
    pub class: ErrorClass,
    /// Failed turns in a row, newest first (the member has not settled a turn since).
    pub failures: u32,
    /// The newest error text, trimmed.
    pub last_error: String,
    pub first_seq: i64,
    pub first_at: f64,
    pub last_seq: i64,
}

fn clip(s: &str, n: usize) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n {
        s
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// Members whose newest turns failed. Only events after `after_seq` count as failures (the owner's "resume" mark); a `turn.settled`
/// always clears the member. Result is ordered by member id.
pub fn member_health(events: &[RoomEvent], after_seq: i64) -> Vec<MemberHealth> {
    let mut by: BTreeMap<String, MemberHealth> = BTreeMap::new();
    let mut sorted: Vec<&RoomEvent> = events
        .iter()
        .filter(|e| e.kind == "turn.failed" || e.kind == "turn.settled")
        .collect();
    sorted.sort_by_key(|e| e.seq);
    for e in sorted {
        let Some(m) = e.payload.get("member_id").and_then(|v| v.as_str()) else {
            continue;
        };
        if e.kind == "turn.settled" {
            by.remove(m);
            continue;
        }
        if e.seq <= after_seq {
            continue;
        }
        let err = e
            .payload
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let class = classify(err);
        let h = by.entry(m.to_string()).or_insert_with(|| MemberHealth {
            member_id: m.to_string(),
            class,
            failures: 0,
            last_error: String::new(),
            first_seq: e.seq,
            first_at: e.created_at,
            last_seq: e.seq,
        });
        h.failures += 1;
        h.class = class;
        h.last_error = clip(err, 160);
        h.last_seq = e.seq;
    }
    by.into_values().collect()
}

/// The member (if any) whose failures should hold the automatic rounds: a persistent cause, at least `TROUBLE_AFTER` failures in a row — or just one
/// once the owner has pressed Resume (`after_seq > 0`), so a fix that did not work is noticed after a single wasted round.
pub fn blocking(health: &[MemberHealth], after_seq: i64) -> Option<&MemberHealth> {
    let need = if after_seq > 0 { 1 } else { TROUBLE_AFTER };
    health
        .iter()
        .find(|h| h.class.persistent() && h.failures >= need)
}

/// Wait before the app re-asks a round in which every turn failed on a transient Hermes error, and how many such rounds in a row it will try.
pub const TRANSIENT_RETRY_SECS: f64 = 300.0;
pub const TRANSIENT_MAX_ROUNDS: usize = 4;

/// A round (`discussion_event_id`) that produced nothing because Hermes failed its turns: at least one transient `turn.failed`, no failed turn of another
/// class, and no member message or settled turn. Returns (time of the last failure, how many such rounds in a row ended the log).
/// Without this a "silent round" caused by a restarting Hermes is read as "the council has nothing to say" and the room waits forever.
pub fn transient_failed_round(events: &[RoomEvent], discussion: &str) -> Option<(f64, usize)> {
    let of = |e: &RoomEvent, d: &str| {
        e.payload
            .get("discussion_event_id")
            .and_then(|v| v.as_str())
            == Some(d)
    };
    let mut last = None;
    for e in events.iter().filter(|e| of(e, discussion)) {
        match e.kind.as_str() {
            "message.member" | "turn.settled" => return None,
            "turn.failed" => {
                if classify(
                    e.payload
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or(""),
                ) != ErrorClass::Transient
                {
                    return None;
                }
                last = Some(last.map_or(e.created_at, |l: f64| l.max(e.created_at)));
            }
            _ => {}
        }
    }
    let last = last?;
    // rounds in a row: distinct discussions with transient failures after the newest member message
    let mut sorted: Vec<&RoomEvent> = events.iter().collect();
    sorted.sort_by_key(|e| e.seq);
    let from = sorted
        .iter()
        .rposition(|e| e.kind == "message.member")
        .map_or(0, |i| i + 1);
    let mut ds: Vec<&str> = vec![];
    for e in &sorted[from..] {
        if e.kind == "turn.failed" {
            if let Some(d) = e
                .payload
                .get("discussion_event_id")
                .and_then(|v| v.as_str())
            {
                if !ds.contains(&d) {
                    ds.push(d);
                }
            }
        }
    }
    Some((last, ds.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pp_contracts::RoomActor;
    use serde_json::{json, Map, Value};

    fn ev(seq: i64, kind: &str, member: &str, error: Option<&str>) -> RoomEvent {
        let mut p = Map::new();
        p.insert("member_id".into(), Value::String(member.into()));
        if let Some(e) = error {
            p.insert("error".into(), json!(e));
        }
        RoomEvent {
            room_id: "r".into(),
            seq,
            event_id: format!("e{seq}"),
            kind: kind.into(),
            actor: RoomActor {
                kind: "member".into(),
                id: String::new(),
            },
            authority_epoch: None,
            payload: p,
            created_at: seq as f64 * 10.0,
        }
    }

    const CREDITS: &str = "HTTP 402: {\"code\":\"personal-team-blocked:spending-limit\",\"error\":\"You have run out of credits\"}";
    const POLICY: &str =
        "content_policy_blocked: HTTP 400: Input text data may contain inappropriate content.";

    #[test]
    fn errors_are_classified_from_the_texts_seen_in_the_real_room() {
        assert_eq!(classify(CREDITS), ErrorClass::Credits);
        assert_eq!(classify("provider_quota_limit"), ErrorClass::Credits);
        assert_eq!(classify(POLICY), ErrorClass::Policy);
        assert_eq!(
            classify("This Group Chat turn exceeded its configured time"),
            ErrorClass::Timeout
        );
        assert_eq!(classify("HTTP 401: invalid api key"), ErrorClass::Auth);
        assert_eq!(classify("weird"), ErrorClass::Other);
        assert!(ErrorClass::Credits.persistent() && ErrorClass::Auth.persistent());
        assert!(
            !ErrorClass::Policy.persistent()
                && !ErrorClass::Timeout.persistent()
                && !ErrorClass::Other.persistent()
        );
    }

    #[test]
    fn a_settled_turn_clears_a_member_and_failures_count_in_a_row() {
        let evs = vec![
            ev(1, "turn.failed", "m-a", Some(CREDITS)),
            ev(2, "turn.failed", "m-a", Some(CREDITS)),
            ev(3, "turn.failed", "m-b", Some(POLICY)),
            ev(4, "turn.settled", "m-b", None),
            ev(5, "turn.settled", "m-c", None),
        ];
        let h = member_health(&evs, 0);
        assert_eq!(h.len(), 1);
        assert_eq!(
            (
                h[0].member_id.as_str(),
                h[0].failures,
                h[0].class,
                h[0].first_seq,
                h[0].last_seq
            ),
            ("m-a", 2, ErrorClass::Credits, 1, 2)
        );
        // it works again: cleared
        let mut more = evs.clone();
        more.push(ev(6, "turn.settled", "m-a", None));
        assert!(member_health(&more, 0).is_empty());
    }

    #[test]
    fn only_a_persistent_cause_blocks_and_only_after_two_failures_or_one_after_resume() {
        let one = member_health(&[ev(1, "turn.failed", "m-a", Some(CREDITS))], 0);
        assert!(blocking(&one, 0).is_none(), "one failure could be a blip");
        let two = member_health(
            &[
                ev(1, "turn.failed", "m-a", Some(CREDITS)),
                ev(2, "turn.failed", "m-a", Some(CREDITS)),
            ],
            0,
        );
        assert_eq!(blocking(&two, 0).map(|h| h.member_id.as_str()), Some("m-a"));
        // the owner pressed Resume at seq 2: the old failures no longer count ...
        let after = member_health(
            &[
                ev(1, "turn.failed", "m-a", Some(CREDITS)),
                ev(2, "turn.failed", "m-a", Some(CREDITS)),
            ],
            2,
        );
        assert!(after.is_empty() && blocking(&after, 2).is_none());
        // ... and a single failure afterwards holds again
        let again = member_health(
            &[
                ev(1, "turn.failed", "m-a", Some(CREDITS)),
                ev(2, "turn.failed", "m-a", Some(CREDITS)),
                ev(5, "turn.failed", "m-a", Some(CREDITS)),
            ],
            2,
        );
        assert_eq!(blocking(&again, 2).map(|h| h.failures), Some(1));
        // an intermittent cause never blocks, however often it repeats
        let pol: Vec<_> = (1..=6)
            .map(|s| ev(s, "turn.failed", "m-g", Some(POLICY)))
            .collect();
        assert!(blocking(&member_health(&pol, 0), 0).is_none());
    }

    #[test]
    fn error_text_is_clipped_and_events_may_arrive_out_of_order() {
        let long = format!("HTTP 402 {}", "x ".repeat(300));
        let h = member_health(
            &[
                ev(9, "turn.failed", "m-a", Some(&long)),
                ev(8, "turn.failed", "m-a", Some(&long)),
            ],
            0,
        );
        assert!(
            h[0].last_error.chars().count() <= 161 && h[0].first_seq == 8 && h[0].last_seq == 9
        );
    }

    fn dev(seq: i64, kind: &str, member: &str, disc: &str, error: Option<&str>) -> RoomEvent {
        let mut e = ev(seq, kind, member, error);
        e.payload.insert("discussion_event_id".into(), json!(disc));
        e
    }

    #[test]
    fn a_round_where_hermes_failed_every_turn_is_a_transient_failed_round_and_anything_else_is_not()
    {
        assert_eq!(classify("runtime_draining"), ErrorClass::Transient);
        assert_eq!(
            classify("rpc error 5124: The Hermes gateway is not ready yet (control_timeout)."),
            ErrorClass::Transient
        );
        let all = vec![
            dev(1, "turn.failed", "m-a", "d1", Some("runtime_draining")),
            dev(2, "turn.failed", "m-b", "d1", Some("runtime_draining")),
        ];
        assert_eq!(transient_failed_round(&all, "d1"), Some((20.0, 1)));
        let mut spoke = all.clone();
        spoke.push(dev(3, "message.member", "m-c", "d1", None));
        assert_eq!(transient_failed_round(&spoke, "d1"), None);
        let mut passed = all.clone();
        passed.push(dev(3, "turn.settled", "m-c", "d1", None));
        assert_eq!(transient_failed_round(&passed, "d1"), None);
        let mut mixed = all.clone();
        mixed.push(dev(3, "turn.failed", "m-c", "d1", Some(CREDITS)));
        assert_eq!(transient_failed_round(&mixed, "d1"), None);
        let mut two = all.clone();
        two.push(dev(4, "turn.failed", "m-a", "d2", Some("runtime_draining")));
        assert_eq!(transient_failed_round(&two, "d2"), Some((40.0, 2)));
    }
}
