//! Open requests: the Chair asked a member to do something and the member has not spoken since.
//!
//! Found on Absolute Development: the Chair wrote "@wizengamot-mcgonagall, release `t_1cbf42f9` now …" a moment before the round hit its message cap.
//! The next round's continuation reached McGonagall, who answered `(pass)` (nothing *new* to say), so the order was never carried out: the council
//! went silent, every linked card was blocked or waiting, and the room sat idle for hours. Pure functions over the room log; nothing is sent here.

use pp_contracts::RoomEvent;

/// Only requests among the newest events count: an old, long-forgotten mention is not an open request.
pub const RECENT_EVENTS: usize = 40;
/// At most this many requests are put in one round.
pub const MAX_PER_ROUND: usize = 3;
const EXCERPT: usize = 220;

#[derive(Debug, Clone, PartialEq)]
pub struct OpenRequest {
    /// The Chair's message that carried the request.
    pub seq: i64,
    pub event_id: String,
    /// Member id of the one asked (`m-wizengamot-mcgonagall`).
    pub member_id: String,
    pub handle: String,
    pub excerpt: String,
}

impl OpenRequest {
    /// Ledger key: this request, to this member.
    pub fn key(&self) -> String {
        format!("{}:{}", self.event_id, self.member_id)
    }
}

fn text_of(e: &RoomEvent) -> &str {
    e.payload.get("text").and_then(|v| v.as_str()).unwrap_or("")
}

/// `@handle` mentions that are *addressed*: at the start of a line (bold markers allowed) or directly followed by `,` `:` or a dash.
/// "Sentinel stays gated, @wizengamot-fleur mentioned this earlier" is a reference, not a request.
pub fn addressed_handles(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let b: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '@' && i + 1 < b.len() && b[i + 1].is_ascii_alphanumeric() {
            let start = i + 1;
            let mut j = start;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == '-' || b[j] == '_') {
                j += 1;
            }
            let handle: String = b[start..j]
                .iter()
                .collect::<String>()
                .trim_end_matches(['-', '_'])
                .to_string();
            // what is before: line start (after optional * or whitespace)
            let mut k = i;
            while k > 0 && (b[k - 1] == '*' || b[k - 1] == ' ' || b[k - 1] == '\t') {
                k -= 1;
            }
            let at_line_start = k == 0 || b[k - 1] == '\n';
            // what follows (after optional closing bold)
            let mut m = j;
            while m < b.len() && b[m] == '*' {
                m += 1;
            }
            let follows = b.get(m).copied();
            let after_dash = matches!(
                (b.get(m), b.get(m + 1), b.get(m + 2)),
                (Some(' '), Some('—' | '–' | '-'), _)
            );
            let addressed =
                at_line_start || matches!(follows, Some(',' | ':' | '—' | '–')) || after_dash;
            if addressed && !handle.is_empty() && !out.contains(&handle) {
                out.push(handle);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn clip(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        one
    } else {
        let mut o: String = one.chars().take(n.saturating_sub(1)).collect();
        o.push('…');
        o
    }
}

/// Requests the Chair made in the newest events that the asked member has not answered with a message since (a pass is not an answer).
/// Newest first, at most [`MAX_PER_ROUND`]; requests whose key is in `told` are left out.
pub fn open_requests(
    events: &[RoomEvent],
    chair_member_id: &str,
    told: &[String],
) -> Vec<OpenRequest> {
    if chair_member_id.is_empty() {
        return vec![];
    }
    let mut evs: Vec<&RoomEvent> = events.iter().collect();
    evs.sort_by_key(|e| e.seq);
    let skip = evs.len().saturating_sub(RECENT_EVENTS);
    let recent = &evs[skip..];
    let members: Vec<&str> = {
        let mut m: Vec<&str> = events
            .iter()
            .filter(|e| e.kind == "message.member")
            .map(|e| e.actor.id.as_str())
            .collect();
        m.sort();
        m.dedup();
        m
    };
    let mut out: Vec<OpenRequest> = vec![];
    for e in recent.iter().rev() {
        if e.kind != "message.member" || e.actor.id != chair_member_id {
            continue;
        }
        for handle in addressed_handles(text_of(e)) {
            let Some(member_id) = members
                .iter()
                .find(|m| m.strip_prefix("m-").unwrap_or(m) == handle)
                .map(|m| m.to_string())
            else {
                continue;
            };
            if member_id == chair_member_id {
                continue;
            }
            let answered = events
                .iter()
                .any(|x| x.seq > e.seq && x.kind == "message.member" && x.actor.id == member_id);
            // a newer request to the same member supersedes an older one
            if answered || out.iter().any(|o| o.member_id == member_id) {
                continue;
            }
            let r = OpenRequest {
                seq: e.seq,
                event_id: e.event_id.clone(),
                member_id,
                handle: handle.clone(),
                excerpt: clip(text_of(e), EXCERPT),
            };
            if told.contains(&r.key()) {
                continue;
            }
            out.push(r);
        }
    }
    out.truncate(MAX_PER_ROUND);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pp_contracts::RoomActor;
    use serde_json::json;

    fn ev(seq: i64, who: &str, kind: &str, text: &str) -> RoomEvent {
        RoomEvent {
            room_id: "r".into(),
            seq,
            event_id: format!("e{seq}"),
            kind: kind.into(),
            actor: RoomActor {
                kind: "member".into(),
                id: who.into(),
            },
            authority_epoch: None,
            payload: json!({ "text": text }).as_object().unwrap().clone(),
            created_at: 0.0,
        }
    }
    const CHAIR: &str = "m-wizengamot-dumbledore";
    const EM: &str = "m-wizengamot-mcgonagall";

    #[test]
    fn only_addressed_mentions_are_requests_not_references() {
        assert_eq!(
            addressed_handles("**GREEN.**\n\n@wizengamot-mcgonagall, release it now."),
            vec!["wizengamot-mcgonagall"]
        );
        assert_eq!(
            addressed_handles("@wizengamot-fleur — look at this\n@wizengamot-snape: and this"),
            vec!["wizengamot-fleur", "wizengamot-snape"]
        );
        assert_eq!(
            addressed_handles("As @wizengamot-fleur noted earlier, nothing changes."),
            Vec::<String>::new()
        );
        assert_eq!(
            addressed_handles("**@wizengamot-ginny**, record it"),
            vec!["wizengamot-ginny"]
        );
        assert_eq!(addressed_handles("mail a@b.com"), Vec::<String>::new());
    }

    #[test]
    fn a_chair_request_the_member_never_answered_is_open_and_a_later_message_closes_it() {
        let mut evs = vec![
            ev(1, EM, "message.member", "staged the cards"),
            ev(
                2,
                CHAIR,
                "message.member",
                "GREEN.\n\n@wizengamot-mcgonagall, release `t_1` now.",
            ),
            ev(3, "m-wizengamot-hermione", "message.member", "agreed"),
            ev(4, "user", "message.user", "continuation"),
        ];
        let open = open_requests(&evs, CHAIR, &[]);
        assert_eq!(open.len(), 1);
        assert_eq!(
            (
                open[0].seq,
                open[0].member_id.as_str(),
                open[0].handle.as_str()
            ),
            (2, EM, "wizengamot-mcgonagall")
        );
        assert!(open[0].excerpt.contains("release `t_1` now"));
        evs.push(ev(5, EM, "message.member", "released"));
        assert!(open_requests(&evs, CHAIR, &[]).is_empty(), "answered");
    }

    #[test]
    fn told_requests_are_not_repeated_and_only_the_chair_and_real_members_count() {
        let evs = vec![
            ev(1, EM, "message.member", "x"),
            ev(2, CHAIR, "message.member", "@wizengamot-mcgonagall, do it"),
            ev(
                3,
                "m-wizengamot-snape",
                "message.member",
                "@wizengamot-mcgonagall, you do it",
            ),
            ev(
                4,
                CHAIR,
                "message.member",
                "@wizengamot-nobody, hello\n@wizengamot-dumbledore, self",
            ),
        ];
        let open = open_requests(&evs, CHAIR, &[]);
        assert_eq!(
            open.len(),
            1,
            "a peer's mention, an unknown handle and a self-mention are not requests"
        );
        let told = vec![open[0].key()];
        assert!(open_requests(&evs, CHAIR, &told).is_empty());
    }

    #[test]
    fn old_requests_outside_the_recent_window_and_a_newer_one_to_the_same_member_are_handled() {
        let mut evs = vec![
            ev(1, EM, "message.member", "x"),
            ev(
                2,
                CHAIR,
                "message.member",
                "@wizengamot-mcgonagall, old order",
            ),
        ];
        for i in 3..=60 {
            evs.push(ev(i, "m-wizengamot-hermione", "message.member", "chatter"));
        }
        assert!(
            open_requests(&evs, CHAIR, &[]).is_empty(),
            "forgotten orders are not resurrected"
        );
        evs.push(ev(
            61,
            CHAIR,
            "message.member",
            "@wizengamot-mcgonagall, first",
        ));
        evs.push(ev(
            62,
            CHAIR,
            "message.member",
            "@wizengamot-mcgonagall, second",
        ));
        let open = open_requests(&evs, CHAIR, &[]);
        assert_eq!(
            (open.len(), open[0].seq),
            (1, 62),
            "the newest request to a member supersedes the older"
        );
    }
}
