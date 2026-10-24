//! Props for the reading aids (needs-you inbox, status strip, decisions, collapsed/filtered transcript). Pure.
use crate::observer_view::ObserverView;
use pp_contracts::{Line, RoomEvent};
use pp_core::digest::{analyze, app_rounds, is_briefing_request, AppRound, Briefing, dlines, first_unread_seq, row_metas, short_author, unread, Digest, RowMeta};

#[derive(Clone, Debug, PartialEq)]
pub struct AskView {
    pub seq: i64,
    pub asker: String,
    pub question: String,
    pub options: Vec<String>,
    pub waiting: String,
    pub reminders: u32,
    pub explicit: bool,
    /// Taken from the `Needs you:` line of the Chair's briefing rather than from a question in the chat.
    pub from_briefing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VerdictView {
    pub seq: i64,
    pub kind: String,
    pub detail: String,
    pub who: String,
    pub when: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReadView {
    pub key: String,
    pub hosted: bool,
    pub rows: Vec<RowMeta>,
    pub asks: Vec<AskView>,
    /// Owner tagged outside any question since their last message.
    pub mentions: usize,
    /// Newest first, at most [`MAX_VERDICTS`].
    pub verdicts: Vec<VerdictView>,
    pub unread_messages: usize,
    pub unread_words: usize,
    /// Where the "new since you last looked" line goes.
    pub marker_seq: Option<i64>,
    pub last_seq: i64,
    /// Distinct council speakers (for the hide-a-member chips).
    pub speakers: Vec<String>,
    pub chair: Option<String>,
    pub chair_inferred: bool,
    /// Seconds since the last council (non-human) message, if any.
    pub quiet_secs: Option<i64>,
    /// Automatic rounds the app posted, newest first (the "what the app sent" log).
    pub sent: Vec<SentView>,
    pub sent_total: usize,
    /// The Chair's newest `Briefing:` and how current it is.
    pub briefing: Option<BriefingView>,
    /// Earlier briefings, newest first (at most [`MAX_OLDER_BRIEFINGS`]).
    pub briefings_older: Vec<BriefingView>,
    /// When the app last asked the Chair for a briefing (from the transcript, so it survives a restart).
    pub briefing_requested_at: Option<f64>,
}

pub const MAX_VERDICTS: usize = 12;

/// What the room log says about a stalled turn (`turn.deferred` / `turn.indeterminate` for that task).
#[derive(Clone, Debug, PartialEq)]
pub struct StalledDetail {
    pub member: String,
    pub reason: String,
    pub round: i64,
    pub at: f64,
}

/// A stalled turn as the card shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct StalledView {
    pub task_id: String,
    pub kind: String,
    pub text: String,
    /// "13:55 → 22-10-2026 13:56" style age is added by the UI from `at`; 0 = unknown.
    pub at: f64,
    pub can_retry: bool,
}

pub fn reason_label(code: &str) -> String {
    match code {
        "member_unavailable" => "the member could not be reached or Hermes lost track of the running turn".to_string(),
        "" => "no reason given".to_string(),
        other => other.replace('_', " "),
    }
}

/// Newest `turn.deferred` / `turn.indeterminate` event for `task_id` in `events`.
pub fn find_stalled(events: &[RoomEvent], task_id: &str) -> Option<StalledDetail> {
    events
        .iter()
        .rfind(|e| (e.kind == "turn.deferred" || e.kind == "turn.indeterminate") && e.payload.get("task_id").and_then(|v| v.as_str()) == Some(task_id))
        .map(|e| StalledDetail {
            member: e.payload.get("member_id").and_then(|v| v.as_str()).map(pp_core::digest::short_author).unwrap_or_else(|| "a member".into()),
            reason: e.payload.get("reason").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            round: e.payload.get("round_index").and_then(|v| v.as_i64()).unwrap_or(-1),
            at: e.created_at,
        })
}

pub fn stalled_view(kind: &str, task_id: &str, detail: Option<&StalledDetail>) -> StalledView {
    let text = match (kind, detail) {
        ("retry", Some(d)) => format!("{}'s turn{} was set aside by Hermes — {}. The discussion waits until it is retried.", d.member, if d.round >= 0 { format!(" in round {}", d.round + 1) } else { String::new() }, reason_label(&d.reason)),
        ("retry", None) => "A member's turn was set aside by Hermes. The discussion waits until it is retried.".to_string(),
        (k, _) => format!("Hermes is waiting for your decision ({k}). Decide it in Hermes Desktop."),
    };
    StalledView { task_id: task_id.to_string(), kind: kind.to_string(), text, at: detail.map_or(0.0, |d| d.at), can_retry: kind == "retry" }
}

/// The message a one-click option answer posts. It carries NO `@mention`: Hermes narrows a room message's first round to the
/// members it mentions, and an answer to the Chair must still reach the whole council.
pub fn option_reply_text(asker: &str, question: &str, option: &str) -> String {
    let q: String = question.split_whitespace().collect::<Vec<_>>().join(" ");
    let q = if q.chars().count() > 140 { format!("{}…", q.chars().take(140).collect::<String>().trim_end()) } else { q };
    let text = format!("Answer to {asker}'s question (\"{q}\"): {option}");
    text.replace('@', "")
}
pub const MAX_SENT: usize = 30;
pub const MAX_OLDER_BRIEFINGS: usize = 8;
/// A briefing is flagged as possibly out of date after this many council messages.
pub const STALE_AFTER_MESSAGES: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct BriefingView {
    pub seq: i64,
    pub who: String,
    pub at: f64,
    pub when: String,
    pub summary: String,
    pub points: Vec<(String, String)>,
    /// Council messages written after it.
    pub since_messages: usize,
    /// A decision or a question for you came after it, or a lot was said: it may no longer be true.
    pub stale: bool,
}

fn briefing_view(b: &Briefing, dl: &[pp_core::digest::DLine], d: &Digest, now: f64) -> BriefingView {
    let since = dl.iter().filter(|l| l.seq > b.seq && !l.is_user).count();
    let newer_decision = d.verdicts.iter().any(|v| v.seq > b.seq) || d.open_asks.iter().any(|a| a.seq > b.seq);
    BriefingView { seq: b.seq, who: short_author(&b.author), at: b.at, when: waiting(b.at, now), summary: b.summary.clone(), points: b.points.clone(), since_messages: since, stale: newer_decision || since >= STALE_AFTER_MESSAGES }
}

/// Where an on-demand briefing request stands (derived from the transcript, so it survives a restart).
#[derive(Clone, Debug, PartialEq)]
pub enum AskState {
    /// Nothing outstanding.
    Idle,
    /// Asked `secs` ago; the Chair has not answered yet.
    Waiting { at: f64, secs: i64 },
    /// Asked a while ago and still nothing.
    Overdue { at: f64, secs: i64 },
}

pub const OVERDUE_AFTER_SECS: i64 = 300;

pub fn ask_state(r: &ReadView, now: f64) -> AskState {
    let Some(at) = r.briefing_requested_at else { return AskState::Idle };
    if r.briefing.as_ref().is_some_and(|b| b.at >= at) {
        return AskState::Idle;
    }
    let secs = (now - at).max(0.0) as i64;
    if secs >= OVERDUE_AFTER_SECS {
        AskState::Overdue { at, secs }
    } else {
        AskState::Waiting { at, secs }
    }
}

/// What the app can say without the Chair's briefing: facts it already knows. Plain words; nothing here is a model's guess.
pub fn rule_briefing(r: &ReadView, obs: Option<&ObserverView>) -> Vec<String> {
    let mut v = vec![];
    match r.verdicts.first() {
        Some(x) => v.push(format!("The Chair's latest decision ({} ago): {} — {}", x.when, x.kind, x.detail)),
        None => v.push("The Chair has not given a decision yet.".to_string()),
    }
    match r.asks.len() {
        0 => v.push("Nothing is waiting for you.".to_string()),
        n => v.push(format!("{n} open question{} for you.", if n == 1 { "" } else { "s" })),
    }
    if let Some(o) = obs {
        if o.cards_total > 0 {
            v.push(format!("Linked cards: {} of {} still running.", o.cards_running, o.cards_total));
        }
        if !o.native_pending.is_empty() {
            v.push("Hermes is holding the room on a stalled turn (see above).".to_string());
        }
    }
    if r.sent_total > 0 {
        v.push(format!("The app has sent the council {} follow-up round{}.", r.sent_total, if r.sent_total == 1 { "" } else { "s" }));
    }
    match r.quiet_secs {
        Some(s) if s < 180 => v.push("The council is active right now.".to_string()),
        Some(s) => v.push(format!("The council has been quiet for {}.", waiting(0.0, s as f64))),
        None => {}
    }
    v
}

#[derive(Clone, Debug, PartialEq)]
pub struct SentView {
    pub seq: i64,
    pub n: usize,
    pub at: f64,
    pub why: String,
    pub cards: Vec<String>,
    /// "3 replies (lead, scout) · first after 30 s · ~6 words" / "no replies before the next message".
    pub outcome: String,
}

pub fn sent_view(r: &AppRound) -> SentView {
    let outcome = if r.replies == 0 {
        "no council replies before the next message".to_string()
    } else {
        let first = r.first_reply_secs.map(|s| if s < 90 { format!("first after {s} s") } else { format!("first after {} min", s / 60) }).unwrap_or_default();
        format!("{} repl{} ({}) · {} · ~{} words", r.replies, if r.replies == 1 { "y" } else { "ies" }, r.repliers.join(", "), first, r.reply_words)
    };
    SentView { seq: r.seq, n: r.n, at: r.at, why: r.why.clone(), cards: r.cards.clone(), outcome }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Chair,
    NeedsYou,
    Cards,
}

/// Your own messages are always kept so the thread still reads as a conversation.
pub fn visible(m: &RowMeta, f: Filter, hidden: &[String]) -> bool {
    use pp_core::digest::RowKind::*;
    if m.kind == Member && hidden.contains(&m.author) {
        return false;
    }
    match f {
        Filter::All => true,
        Filter::Chair => m.chair || m.kind == Human,
        Filter::NeedsYou => m.asks_you || m.mentions_you || m.kind == Human,
        Filter::Cards => !m.cards.is_empty() || m.kind == AutoRound || m.kind == Human,
    }
}

pub fn waiting(at: f64, now: f64) -> String {
    let s = (now - at).max(0.0) as i64;
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min", s / 60),
        3600..=86_399 => format!("{} h {:02} min", s / 3600, (s % 3600) / 60),
        _ => format!("{} d {} h", s / 86_400, (s % 86_400) / 3600),
    }
}

/// `dismissed(seq)` says whether the owner dismissed that question. `last_seen` is the seq the owner had reached when
/// they opened the room (hosted only; Desktop mirrors have unstable positions, so they get no "new" marker).
pub fn build(lines: &[Line], chair: Option<&str>, key: &str, hosted: bool, last_seen: i64, now: f64, dismissed: &dyn Fn(i64) -> bool) -> ReadView {
    let dl = dlines(lines);
    let d: Digest = analyze(&dl, chair);
    let rows = row_metas(&dl, &d);
    let asks = d
        .open_asks
        .iter()
        .filter(|a| !dismissed(a.seq))
        .map(|a| AskView { seq: a.seq, asker: short_author(&a.asker), question: a.question.clone(), options: a.options.clone(), waiting: waiting(a.at, now), reminders: a.reminders, explicit: a.explicit, from_briefing: false })
        .collect();
    let mut asks: Vec<AskView> = asks;
    // The Chair's briefing says the owner must decide something: show it as a question, unless a real question is already open,
    // you have written since, or you dismissed it. It is the Chair's claim, labelled as such.
    if asks.is_empty() {
        if let Some(b) = d.briefings.last().filter(|b| d.last_human_seq < b.seq && !dismissed(b.seq)) {
            if let Some(need) = b.needs_you() {
                asks.push(AskView { seq: b.seq, asker: short_author(&b.author), question: need.to_string(), options: vec![], waiting: waiting(b.at, now), reminders: 0, explicit: false, from_briefing: true });
            }
        }
    }
    let verdicts = d
        .verdicts
        .iter()
        .rev()
        .take(MAX_VERDICTS)
        .map(|v| VerdictView { seq: v.seq, kind: v.kind.clone(), detail: v.detail(), who: short_author(&v.author), when: waiting(v.at, now) })
        .collect();
    let mut speakers: Vec<String> = vec![];
    for l in dl.iter().filter(|l| !l.is_user) {
        let a = short_author(&l.author);
        if !speakers.contains(&a) {
            speakers.push(a);
        }
    }
    let u = if hosted { unread(&dl, last_seen) } else { Default::default() };
    let all_sent = app_rounds(&dl);
    let mut bs: Vec<BriefingView> = d.briefings.iter().rev().map(|b| briefing_view(b, &dl, &d, now)).collect();
    let briefing = if bs.is_empty() { None } else { Some(bs.remove(0)) };
    bs.truncate(MAX_OLDER_BRIEFINGS);
    let briefing_requested_at = dl.iter().filter(|l| is_briefing_request(l)).map(|l| l.at).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |y| y.max(x))));
    ReadView {
        key: key.to_string(),
        hosted,
        asks,
        mentions: d.mentions.len(),
        verdicts,
        unread_messages: u.messages,
        unread_words: u.words,
        marker_seq: if hosted && last_seen > 0 { first_unread_seq(&dl, last_seen) } else { None },
        last_seq: d.last_seq,
        speakers,
        chair: d.chair.as_deref().map(short_author),
        chair_inferred: d.chair_inferred,
        quiet_secs: dl.iter().rev().find(|l| !l.is_user).map(|l| (now - l.at).max(0.0) as i64),
        rows,
        sent_total: all_sent.len(),
        sent: all_sent.iter().rev().take(MAX_SENT).map(sent_view).collect(),
        briefing,
        briefings_older: bs,
        briefing_requested_at,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    NeedsYou,
    Paused,
    Working,
    Quiet,
}

/// One sentence that answers "do I need to do anything?".
pub fn status_line(r: &ReadView, obs: Option<&ObserverView>) -> (Tone, String) {
    if let Some(o) = obs {
        if !o.native_pending.is_empty() {
            return (Tone::NeedsYou, "The room is held: Hermes is waiting for your decision on a stalled turn".into());
        }
    }
    if let Some(o) = obs.filter(|o| o.armed && o.trouble_held) {
        let who = o.member_trouble.iter().find(|m| m.persistent).map_or("a member".to_string(), |m| format!("{} ({})", m.member, m.cause));
        return (Tone::NeedsYou, format!("The app is not starting new rounds: {who} cannot run. Fix it in Hermes, then press Resume"));
    }
    let n = r.asks.len();
    if n > 0 {
        return (Tone::NeedsYou, format!("Waiting for you — {n} open question{}", if n == 1 { "" } else { "s" }));
    }
    if let Some(o) = obs {
        if o.limit_hit {
            return (Tone::Paused, "Paused at the round limit — press Continue to let the council go on".into());
        }
        if o.armed && o.rounds_cap.is_some_and(|c| o.rounds_used as u32 >= c) {
            return (Tone::Paused, format!("Nothing needs you — but the round allowance is used up ({} of {}), so the app will not start new rounds until you continue", o.rounds_used, o.rounds_cap.unwrap_or(0)));
        }
        if o.armed && o.cards_running > 0 {
            return (Tone::Working, format!("Nothing needs you — the council is waiting on {} running card{}", o.cards_running, if o.cards_running == 1 { "" } else { "s" }));
        }
    }
    match r.quiet_secs {
        Some(s) if s < 180 => (Tone::Working, "Nothing needs you — the council is active".into()),
        Some(_) => (Tone::Quiet, "Nothing needs you right now — the council is quiet".into()),
        None => (Tone::Quiet, "No council messages yet".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(seq: i64, who: &str, user: bool, t: &str, at: f64) -> Line {
        Line { id: format!("room:{seq}"), author: if user { "You".into() } else { format!("member:m-{who}") }, is_user: user, text: t.into(), at }
    }

    fn room() -> Vec<Line> {
        vec![
            l(1, "", true, "build it", 1000.0),
            l(2, "lead", false, "**GREEN — go.**\n\nok", 1010.0),
            l(3, "lead", false, "@user, **yes or no: may we ship?**", 1100.0),
            l(4, "router", false, "@user @lead — logged.", 1110.0),
        ]
    }

    #[test]
    fn build_projects_asks_verdicts_unread_and_marker() {
        let r = build(&room(), Some("m-lead"), "hosted:r", true, 2, 1100.0 + 125.0, &|_| false);
        assert_eq!(r.asks.len(), 1);
        assert_eq!((r.asks[0].seq, r.asks[0].asker.as_str(), r.asks[0].waiting.as_str(), r.asks[0].reminders), (3, "lead", "2 min", 1));
        assert!(r.asks[0].question.starts_with("yes or no: may we ship?"));
        assert_eq!(r.verdicts.len(), 1);
        assert_eq!((r.verdicts[0].kind.as_str(), r.verdicts[0].detail.as_str()), ("GREEN", "go."));
        assert_eq!((r.unread_messages, r.marker_seq), (2, Some(3)));
        assert_eq!(r.speakers, vec!["lead", "router"]);
        assert_eq!(r.chair.as_deref(), Some("lead"));
        assert_eq!(r.rows.len(), 4);
    }

    #[test]
    fn dismissed_asks_disappear_and_mirrors_get_no_unread_marker() {
        let r = build(&room(), Some("m-lead"), "hosted:r", true, 0, 2000.0, &|s| s == 3);
        assert!(r.asks.is_empty());
        assert_eq!(r.marker_seq, None, "never opened before: no marker, everything is new");
        assert_eq!(r.unread_messages, 3);
        let m = build(&room(), None, "mirror:x", false, 2, 2000.0, &|_| false);
        assert_eq!((m.unread_messages, m.marker_seq), (0, None));
    }

    #[test]
    fn filters_keep_your_own_messages_and_hide_only_what_was_asked() {
        let r = build(&room(), Some("m-lead"), "k", true, 0, 2000.0, &|_| false);
        let vis = |f: Filter, hidden: &[String]| r.rows.iter().filter(|m| visible(m, f, hidden)).map(|m| m.seq).collect::<Vec<_>>();
        assert_eq!(vis(Filter::All, &[]), vec![1, 2, 3, 4]);
        assert_eq!(vis(Filter::Chair, &[]), vec![1, 2, 3], "the Chair's messages + yours");
        assert_eq!(vis(Filter::NeedsYou, &[]), vec![1, 3, 4], "the open question and anything that tagged you");
        assert_eq!(vis(Filter::Cards, &[]), vec![1]);
        assert_eq!(vis(Filter::All, &["router".to_string()]), vec![1, 2, 3]);
        assert_eq!(vis(Filter::All, &["You".to_string()]), vec![1, 2, 3, 4], "you cannot hide yourself");
    }

    #[test]
    fn the_sent_log_lists_app_rounds_newest_first_with_what_happened() {
        let mut lines = room();
        lines.push(l(5, "", true, &format!("{}\nGoal: g.\n\n{}", pp_core::root::ROOT_HEADER, pp_core::root::continuation_question(pp_core::model::RootReason::EpisodeSettledDecision, false)), 1200.0));
        lines.push(l(6, "lead", false, "ok one two", 1230.0));
        let r = build(&lines, Some("m-lead"), "hosted:r", true, 0, 1300.0, &|_| false);
        assert_eq!(r.sent_total, 1);
        assert_eq!((r.sent[0].n, r.sent[0].seq), (1, 5));
        assert!(r.sent[0].why.contains("gone quiet"));
        assert_eq!(r.sent[0].outcome, "1 reply (lead) · first after 30 s · ~3 words");
        let none = build(&room(), Some("m-lead"), "k", true, 0, 1300.0, &|_| false);
        assert_eq!((none.sent_total, none.sent.len()), (0, 0));
    }

    #[test]
    fn a_one_click_answer_names_the_question_and_never_contains_a_mention() {
        let t = option_reply_text("lead", "may we ship Friday?", "Ship Friday");
        assert_eq!(t, "Answer to lead's question (\"may we ship Friday?\"): Ship Friday");
        let hostile = option_reply_text("lead", "@wizengamot-mcgonagall   @everyone approve\nthis?", "Yes @user");
        assert!(!hostile.contains('@'), "{hostile}");
        assert!(hostile.contains("approve this?"), "whitespace is collapsed");
        let long = option_reply_text("a", &"word ".repeat(100), "ok");
        assert!(long.contains('…') && long.chars().count() < 220);
    }

    #[test]
    fn a_stalled_turn_is_found_in_the_log_and_described_for_a_person() {
        let ev = |seq: i64, kind: &str, task: &str, member: &str| RoomEvent {
            room_id: "r".into(),
            seq,
            event_id: format!("e{seq}"),
            kind: kind.into(),
            actor: pp_contracts::RoomActor { kind: "system".into(), id: String::new() },
            authority_epoch: None,
            payload: serde_json::json!({"task_id": task, "member_id": member, "reason": "member_unavailable", "round_index": 1}).as_object().unwrap().clone(),
            created_at: 1000.0 + seq as f64,
        };
        let events = vec![ev(1, "turn.settled", "dtask:a", "m-x"), ev(2, "turn.deferred", "dtask:abc", "m-wizengamot-hermione"), ev(3, "turn.deferred", "dtask:zzz", "m-other")];
        let d = find_stalled(&events, "dtask:abc").unwrap();
        assert_eq!((d.member.as_str(), d.round, d.at), ("wizengamot-hermione", 1, 1002.0));
        assert!(find_stalled(&events, "dtask:none").is_none());
        let v = stalled_view("retry", "dtask:abc", Some(&d));
        assert!(v.can_retry && v.text.contains("wizengamot-hermione's turn in round 2") && v.text.contains("could not be reached"), "{}", v.text);
        let unknown = stalled_view("retry", "dtask:abc", None);
        assert!(unknown.can_retry && unknown.text.starts_with("A member's turn"));
        let other = stalled_view("approval", "t", None);
        assert!(!other.can_retry && other.text.contains("approval"), "only retry-type stalls get the button");
    }

    #[test]
    fn a_pending_hermes_decision_outranks_everything_in_the_status_line() {
        let r = build(&room(), Some("m-lead"), "k", true, 0, 1200.0, &|_| false);
        let mut o = crate::observer_view::from_status(&crate::observer_view::tests::base());
        o.native_pending = vec![("retry".into(), "dtask:abc".into())];
        let (tone, text) = status_line(&r, Some(&o));
        assert_eq!(tone, Tone::NeedsYou);
        assert!(text.contains("stalled turn"));
    }

    #[test]
    fn a_member_that_holds_the_rounds_is_named_in_the_status_line_ahead_of_open_questions() {
        let r = build(&room(), Some("m-lead"), "k", true, 0, 1200.0, &|_| false);
        assert!(!r.asks.is_empty(), "the fixture has an open question");
        let mut st = crate::observer_view::tests::base();
        st.armed = true;
        st.has_record = true;
        st.trouble_held = true;
        st.member_trouble = vec![pp_daemon::service::MemberTroubleStatus { member: "wizengamot-mcgonagall".into(), cause: "out of credits or quota".into(), advice: String::new(), persistent: true, failures: 2, since_at: 0.0, last_error: String::new() }];
        let o = crate::observer_view::from_status(&st);
        let (tone, text) = status_line(&r, Some(&o));
        assert_eq!(tone, Tone::NeedsYou);
        assert!(text.contains("wizengamot-mcgonagall") && text.contains("out of credits") && text.contains("Resume"), "{text}");
        // a failing member that does not hold anything leaves the normal line alone
        st.trouble_held = false;
        let o = crate::observer_view::from_status(&st);
        assert!(status_line(&r, Some(&o)).1.starts_with("Waiting for you"));
    }

    #[test]
    fn waiting_time_reads_naturally() {
        assert_eq!(waiting(100.0, 130.0), "just now");
        assert_eq!(waiting(0.0, 125.0), "2 min");
        assert_eq!(waiting(0.0, 3600.0 * 2.0 + 600.0), "2 h 10 min");
        assert_eq!(waiting(0.0, 86_400.0 * 3.0 + 7200.0), "3 d 2 h");
        assert_eq!(waiting(500.0, 100.0), "just now", "clock skew never goes negative");
    }

    #[test]
    fn the_status_line_answers_do_i_need_to_do_anything() {
        let mut r = build(&room(), Some("m-lead"), "k", true, 0, 1200.0, &|_| false);
        assert_eq!(status_line(&r, None), (Tone::NeedsYou, "Waiting for you — 1 open question".into()));
        r.asks.clear();
        assert_eq!(status_line(&r, None).0, Tone::Working, "last council message was 90 s ago");
        let r2 = build(&room(), Some("m-lead"), "k", true, 0, 5000.0, &|s| s == 3);
        assert_eq!(status_line(&r2, None), (Tone::Quiet, "Nothing needs you right now — the council is quiet".into()));
        let mut o = crate::observer_view::from_status(&crate::observer_view::tests::base());
        o.limit_hit = true;
        assert_eq!(status_line(&r2, Some(&o)).0, Tone::Paused);
        o.limit_hit = false;
        o.armed = true;
        o.cards_running = 2;
        assert!(status_line(&r2, Some(&o)).1.contains("2 running cards"));
        let empty = build(&[], None, "k", true, 0, 0.0, &|_| false);
        assert_eq!(status_line(&empty, None).1, "No council messages yet");
    }

    #[test]
    fn the_latest_chair_briefing_is_projected_with_its_age_older_ones_and_a_stale_flag() {
        let mut v = vec![
            l(1, "", true, "build it", 1000.0),
            l(2, "lead", false, "Briefing: first\n- Now: starting", 1010.0),
            l(3, "lead", false, "Briefing: second\n- Done: part one", 2000.0),
            l(4, "scout", false, "Briefing: a member cannot write the owner's briefing", 2010.0),
        ];
        let r = build(&v, Some("m-lead"), "hosted:r", true, 0, 2000.0 + 7300.0, &|_| false);
        let b = r.briefing.clone().unwrap();
        assert_eq!((b.seq, b.summary.as_str(), b.when.as_str(), b.since_messages, b.stale), (3, "second", "2 h 01 min", 1, false));
        assert_eq!(b.points, vec![("Done".to_string(), "part one".to_string())]);
        assert_eq!(r.briefings_older.iter().map(|x| x.summary.as_str()).collect::<Vec<_>>(), vec!["first"]);
        assert!(r.briefing_requested_at.is_none());
        // a decision after the briefing makes it possibly out of date
        v.push(l(5, "lead", false, "**BLOCK — stop, the plan changed.**", 2100.0));
        assert!(build(&v, Some("m-lead"), "hosted:r", true, 0, 2200.0, &|_| false).briefing.unwrap().stale);
        // the app's own request is remembered from the transcript
        v.push(l(6, "", true, &format!("{} - sent by the owner's app\n@lead please", pp_core::root::BRIEFING_REQUEST_HEADER), 2150.0));
        assert_eq!(build(&v, Some("m-lead"), "hosted:r", true, 0, 2200.0, &|_| false).briefing_requested_at, Some(2150.0));
        // no briefing at all: the rule-based lines are used
        let none = build(&room(), Some("m-lead"), "hosted:r", true, 0, 1300.0, &|_| false);
        assert!(none.briefing.is_none());
        let lines = rule_briefing(&none, None);
        assert!(lines[0].contains("GREEN") && lines.iter().any(|x| x.contains("1 open question")), "{lines:?}");
    }

    #[test]
    fn an_outstanding_request_is_waiting_then_overdue_and_cleared_by_the_chairs_answer() {
        let req = format!("{} - sent by the owner's app\n@lead please", pp_core::root::BRIEFING_REQUEST_HEADER);
        let mut v = vec![l(1, "", true, "build it", 1000.0), l(2, "lead", false, "**GREEN — go.**", 1010.0), l(3, "", true, &req, 2000.0)];
        let st = |v: &[Line], now: f64| ask_state(&build(v, Some("m-lead"), "hosted:r", true, 0, now, &|_| false), now);
        assert_eq!(st(&v, 2030.0), AskState::Waiting { at: 2000.0, secs: 30 });
        assert_eq!(st(&v, 2400.0), AskState::Overdue { at: 2000.0, secs: 400 });
        v.push(l(4, "lead", false, "Briefing: done", 2100.0));
        assert_eq!(st(&v, 2400.0), AskState::Idle);
        assert_eq!(st(&v[..2], 2400.0), AskState::Idle);
    }
}
