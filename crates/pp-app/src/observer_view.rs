//! Human-readable projection of the observation service status. Pure: unit-tested without Hermes.
use pp_core::model::{DisarmReason, Ownership, RootOutcome};
use pp_daemon::service::{MemberTroubleStatus, Phase, Status};

/// Why the observer is not armed (drives Paused / Stopped / Fulfilled wording).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Disarm {
    #[default]
    None,
    User,
    Stop,
    ChairDone,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct ObserverView {
    pub headline: String,
    pub owner_note: String,
    pub sends_note: String,
    pub activity: String,
    pub hold: Option<String>,
    pub target: Option<String>,
    pub outstanding: Option<String>,
    pub facts: Vec<(String, String)>,
    pub attention: Vec<String>,
    pub can_arm: bool,
    pub can_pause: bool,
    /// This room may receive sends from the app (owner allowlist). Gates compose + native Stop.
    pub sends_on: bool,
    pub board: Option<String>,
    /// Machine line a card body must contain to be linked to this goal (copy/paste for the Chair/EM).
    pub link_marker: Option<String>,
    pub tasks: Vec<String>,
    /// The soft round limit is holding the next root: show the Continue button.
    pub limit_hit: bool,
    /// Continuation rounds the app has sent for this goal, and the allowance including your grants (None = unlimited).
    pub rounds_used: usize,
    pub rounds_cap: Option<u32>,
    /// How many more rounds the Continue button grants (the configured limit).
    pub continue_by: u32,
    /// Armed with a board: the owner can adopt cards by id.
    pub adopt_ok: bool,
    pub armed: bool,
    /// What Hermes is waiting on before the room can go on: (kind, task_id).
    pub native_pending: Vec<(String, String)>,
    /// Stalled turns the owner chose to carry on without.
    pub native_ignored: Vec<String>,
    /// Members whose newest turns failed, and whether that holds the automatic rounds.
    pub member_trouble: Vec<MemberTroubleStatus>,
    pub trouble_held: bool,
    /// Linked cards the room waits on that are going nowhere (Hermes diagnostic / long silence), with the owner's release flag.
    pub stuck_work: Vec<pp_daemon::service::StuckWorkStatus>,
    /// Linked cards that are not finished (todo/ready/running/…) and how many are linked at all.
    pub cards_running: usize,
    pub cards_total: usize,
    /// Chair bound when the goal was armed (member id).
    pub chair: Option<String>,
    /// Card ids named in the room that are not tracked yet (one-click adopt).
    pub mentioned: Vec<String>,
    /// A goal has been armed in this room at least once (so "Arm again" rather than "Arm observer").
    pub has_record: bool,
    pub disarm: Disarm,
    /// Another process may own decisions: this app only reads.
    pub ownership_unverified: bool,
    /// Something in the Details drawer deserves a look (unverified ownership, failed save, read failures, a hold reason, attention, an unconfirmed send).
    pub needs_look: bool,
}

/// The sentence shown after the owner adopts a card.
pub fn adopt_message(id: &str, r: &pp_core::runner::AdoptResult) -> String {
    use pp_core::runner::AdoptResult::*;
    match r {
        Adopted { title, status, delivers_result } => format!(
            "Now tracking {id} “{}” ({status}).{}",
            clip(title, 80),
            if *delivers_result { " Its result goes to the council in the next continuation round." } else { " Its result will be delivered when it finishes." }
        ),
        AlreadyTracked => format!("{id} is already tracked."),
        BadId => format!("“{}” is not a card id (they look like t_5ecd3019).", clip(id, 40)),
        NotFound => format!("{id} was not found on this goal's board."),
        Unreadable(e) => format!("Could not read {id} right now ({}). Nothing was changed; try again.", clip(e, 120)),
        Refused(m) => m.clone(),
    }
}

/// Rounds granted by one click on Continue.
pub const CONTINUE_BY: u32 = 10;

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

pub fn from_status(s: &Status) -> ObserverView {
    let headline = if s.armed && s.trouble_held {
        match s.member_trouble.iter().find(|m| m.persistent) {
            Some(m) => format!("Paused — {} cannot run ({}); fix it in Hermes, then press Resume", m.member, m.cause),
            None => "Paused — a member cannot run; fix it in Hermes, then press Resume".to_string(),
        }
    } else if s.armed && s.limit_hit {
        format!("Paused at the round limit ({} of {} rounds used)", s.rounds_used, s.rounds_cap.unwrap_or(0))
    } else if s.armed {
        "Armed — watching for the next settled discussion".to_string()
    } else if !s.has_record {
        "Not armed".to_string()
    } else {
        match s.disarm_reason {
            Some(DisarmReason::UserDisarm) => "Paused — continuation disarmed by you".into(),
            Some(DisarmReason::UserStop) => "Stopped — native Stop disarmed continuation".into(),
            Some(DisarmReason::ChairDone) => "Fulfilled — the Chair declared the target done".into(),
            _ => "Not armed".into(),
        }
    };
    let owner_note = match s.ownership {
        Ownership::ProcessLock => "This app is the decision owner for this data directory.".to_string(),
        Ownership::Unverified => "Another Patch Parliament process may own decisions — this app only reads.".into(),
        Ownership::FixtureSingle => "Fixture ownership (test mode).".into(),
    };
    let sends_note = if s.sends_enabled {
        "Sends are ON for this room (owner-allowlisted): your messages and automatic continuation roots are posted here.".to_string()
    } else {
        "Automated sends are OFF — the app only reads and prepares; nothing is posted to the room.".to_string()
    };
    let activity = match s.phase {
        Phase::Starting => "starting".to_string(),
        Phase::Observing => "observing…".into(),
        Phase::Stopped => "stopped".into(),
        Phase::Idle => match s.last_outcome.as_str() {
            "quiet" => "last check: nothing new to decide".into(),
            "unchanged" => "last check: same facts as the last decision".into(),
            "waiting_native" => "last check: native work running — waiting for an idle boundary".into(),
            "held_ownership" => "last check: decisions held (ownership unverified)".into(),
            "held_board" => "last check: decisions held (board unavailable)".into(),
            "incomplete" => "last check: could not reconcile the room log — retrying with backoff".into(),
            "decided" => "last check: a decision cycle ran".into(),
            other => format!("last check: {other}"),
        },
    };
    let hold = s.last_error.as_ref().filter(|_| s.has_record).map(|e| clip(e, 220));
    let target = s.target.as_ref().map(|t| {
        let text = t.text.as_deref().map(|x| format!("“{}”", clip(x, 140))).unwrap_or_else(|| "(original text unavailable)".into());
        if t.followups > 0 {
            format!("{text} + {} later message(s)", t.followups)
        } else {
            text
        }
    });
    let outstanding = s.outstanding.as_ref().map(|(id, o)| match o {
        RootOutcome::Refused => format!("Continuation root {id} is prepared but NOT sent (sends are off)."),
        RootOutcome::Accepted => format!("Continuation root {id} was sent; its episode is the one being waited on."),
        RootOutcome::Unknown => format!("Continuation root {id}: send unconfirmed — appends are held."),
        RootOutcome::Pending => format!("Continuation root {id}: sending…"),
        RootOutcome::Superseded => format!("Continuation root {id} was superseded."),
    });
    let mut facts = vec![
        ("Room position".to_string(), format!("seq {}", s.room_cursor)),
        ("Pending triggers".to_string(), s.pending.to_string()),
    ];
    if s.consecutive_failures > 0 {
        facts.push(("Read failures".into(), format!("{} (next try in {} s)", s.consecutive_failures, s.next_delay_ms / 1000)));
    }
    if s.has_record {
        facts.push((
            "Rounds".into(),
            match s.rounds_cap {
                Some(c) => format!("{} of {} continuation rounds used", s.rounds_used, c),
                None => format!("{} continuation rounds sent (no limit)", s.rounds_used),
            },
        ));
    }
    if s.save_uncertain {
        facts.push(("State file".into(), "last save failed — decisions held until it succeeds".into()));
    }
    let attention = s.attention.iter().rev().take(4).map(|a| clip(&a.reason, 200)).collect();
    let ownership_unverified = matches!(s.ownership, Ownership::Unverified);
    let needs_look = ownership_unverified
        || s.save_uncertain
        || s.consecutive_failures > 0
        || (s.has_record && s.last_error.is_some())
        || !s.attention.is_empty()
        || matches!(s.outstanding, Some((_, RootOutcome::Unknown)));
    ObserverView {
        has_record: s.has_record,
        disarm: match s.disarm_reason {
            Some(DisarmReason::UserDisarm) => Disarm::User,
            Some(DisarmReason::UserStop) => Disarm::Stop,
            Some(DisarmReason::ChairDone) => Disarm::ChairDone,
            _ => Disarm::None,
        },
        ownership_unverified,
        needs_look,
        headline,
        owner_note,
        sends_note,
        activity,
        hold,
        target,
        outstanding,
        facts,
        attention,
        can_arm: !s.armed,
        can_pause: s.armed,
        sends_on: s.sends_enabled,
        board: s.board.clone(),
        link_marker: match (&s.goal_id, &s.board, s.has_record) {
            (Some(g), Some(b), true) => Some(pp_core::root::link_line(g, &s.room_id, b)),
            _ => None,
        },
        limit_hit: s.limit_hit,
        rounds_used: s.rounds_used,
        rounds_cap: s.rounds_cap,
        continue_by: CONTINUE_BY,
        adopt_ok: s.armed && s.board.is_some(),
        armed: s.armed,
        native_pending: s.native_pending.iter().map(|p| (p.kind.clone(), p.task_id.clone())).collect(),
        native_ignored: s.native_ignored.clone(),
        member_trouble: s.member_trouble.clone(),
        trouble_held: s.trouble_held,
        stuck_work: s.stuck_work.clone(),
        cards_running: s.tasks.iter().filter(|t| t.status.as_deref().is_some_and(|st| !matches!(st, "done" | "blocked" | "archived"))).count(),
        cards_total: s.tasks.len(),
        chair: s.chair.clone(),
        mentioned: s.mentioned_cards.clone(),
        tasks: s
            .tasks
            .iter()
            .map(|t| match (&t.title, &t.status) {
                (Some(title), Some(st)) => format!("{} — {} — {}", t.id, st, clip(title, 80)),
                _ => format!("{} — unreadable right now", t.id),
            })
            .collect(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use pp_core::model::Attention;
    use pp_daemon::service::TargetView;

    pub(crate) fn base() -> Status {
        Status {
            room_id: "r".into(),
            phase: Phase::Idle,
            last_outcome: "quiet".into(),
            consecutive_failures: 0,
            next_delay_ms: 5000,
            observed_at_ms: 1,
            ownership: Ownership::ProcessLock,
            sends_enabled: false,
            has_record: false,
            armed: false,
            disarm_reason: None,
            last_error: None,
            room_cursor: 0,
            pending: 0,
            outstanding: None,
            target: None,
            goal_id: None,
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
            trouble_held: false,
            stuck_work: vec![],
            save_uncertain: false,
            attention: vec![],
            revision: 1,
        }
    }

    #[test]
    fn adopt_messages_say_what_happens_and_never_claim_more() {
        use pp_core::runner::AdoptResult::*;
        let m = adopt_message("t_5ecd3019", &Adopted { title: "Verify <b>x</b>".into(), status: "done".into(), delivers_result: true });
        assert!(m.contains("Now tracking t_5ecd3019") && m.contains("next continuation round"), "{m}");
        let m = adopt_message("t_5ecd3019", &Adopted { title: "T".into(), status: "running".into(), delivers_result: false });
        assert!(m.contains("when it finishes"));
        assert!(adopt_message("zz", &BadId).contains("t_5ecd3019"));
        assert!(adopt_message("t_1", &NotFound).contains("not found"));
        assert!(adopt_message("t_1", &Unreadable("boom".into())).contains("Nothing was changed"));
        assert_eq!(adopt_message("t_1", &Refused("Arm this room first.".into())), "Arm this room first.");
    }

    #[test]
    fn adopt_is_offered_only_when_armed_with_a_board_and_lists_mentioned_cards() {
        let mut s = base();
        assert!(!from_status(&s).adopt_ok);
        s.armed = true;
        s.has_record = true;
        s.board = Some("default".into());
        s.mentioned_cards = vec!["t_5ecd3019".into()];
        let v = from_status(&s);
        assert!(v.adopt_ok && v.mentioned == vec!["t_5ecd3019".to_string()]);
        s.board = None;
        assert!(!from_status(&s).adopt_ok);
    }

    #[test]
    fn a_held_member_is_named_in_the_headline_and_the_trouble_list_is_carried_through() {
        let mut s = base();
        s.has_record = true;
        s.armed = true;
        s.member_trouble = vec![pp_daemon::service::MemberTroubleStatus { member: "wizengamot-mcgonagall".into(), cause: "out of credits or quota".into(), advice: "a".into(), persistent: true, failures: 3, since_at: 1.0, last_error: "HTTP 402".into() }];
        let v = from_status(&s);
        assert!(!v.trouble_held && v.headline.starts_with("Armed"), "a failing member alone does not pause anything");
        s.trouble_held = true;
        let v = from_status(&s);
        assert!(v.trouble_held && v.headline.contains("wizengamot-mcgonagall") && v.headline.contains("out of credits") && v.headline.contains("Resume"), "{}", v.headline);
        assert_eq!(v.member_trouble.len(), 1);
    }

    #[test]
    fn rounds_are_shown_and_the_limit_hold_is_explained() {
        let mut s = base();
        s.has_record = true;
        s.rounds_used = 7;
        s.rounds_cap = Some(20);
        let v = from_status(&s);
        assert!(v.facts.iter().any(|(k, val)| k == "Rounds" && val == "7 of 20 continuation rounds used"));
        assert!(!v.limit_hit);
        s.rounds_used = 20;
        s.armed = true;
        s.limit_hit = true;
        let v = from_status(&s);
        assert!(v.headline.contains("round limit") && v.headline.contains("20 of 20") && v.limit_hit);
        s.rounds_cap = None;
        s.limit_hit = false;
        assert!(from_status(&s).facts.iter().any(|(_, val)| val.contains("no limit")));
    }

    #[test]
    fn board_link_marker_and_cards_are_shown() {
        use pp_daemon::service::TaskView;
        let mut s = base();
        s.has_record = true;
        s.goal_id = Some("g-1".into());
        s.board = Some("default".into());
        s.tasks = vec![
            TaskView { id: "t1".into(), title: Some("Build it".into()), status: Some("running".into()) },
            TaskView { id: "t2".into(), title: None, status: None },
        ];
        let v = from_status(&s);
        assert_eq!(v.link_marker.unwrap(), "Patch-Parliament-Link: {\"v\":1,\"goal_id\":\"g-1\",\"room_id\":\"r\",\"board\":\"default\"}");
        assert_eq!(v.tasks, vec!["t1 — running — Build it", "t2 — unreadable right now"]);
        let mut no_board = s.clone();
        no_board.board = None;
        assert!(from_status(&no_board).link_marker.is_none(), "no marker without a board");
    }

    #[test]
    fn unarmed_room_offers_arm_and_says_sends_are_off() {
        let v = from_status(&base());
        assert_eq!(v.headline, "Not armed");
        assert!(v.can_arm && !v.can_pause);
        assert!(v.sends_note.contains("OFF") && v.sends_note.contains("nothing is posted"));
    }

    #[test]
    fn sends_on_is_stated_plainly_and_enables_the_send_controls() {
        let mut s = base();
        s.sends_enabled = true;
        let v = from_status(&s);
        assert!(v.sends_on && v.sends_note.contains("ON") && v.sends_note.contains("allowlisted"));
        assert!(!from_status(&base()).sends_on);
    }

    #[test]
    fn armed_with_refused_root_says_not_sent() {
        let mut s = base();
        s.has_record = true;
        s.armed = true;
        s.outstanding = Some(("pp-g-1".into(), RootOutcome::Refused));
        s.target = Some(TargetView { event_id: "h1".into(), text: Some("ship it".into()), followups: 2 });
        let v = from_status(&s);
        assert!(v.can_pause && !v.can_arm);
        assert!(v.outstanding.unwrap().contains("NOT sent"));
        assert_eq!(v.target.unwrap(), "“ship it” + 2 later message(s)");
    }

    #[test]
    fn unverified_owner_and_failures_and_save_trouble_are_visible() {
        let mut s = base();
        s.ownership = Ownership::Unverified;
        s.consecutive_failures = 3;
        s.next_delay_ms = 20_000;
        s.save_uncertain = true;
        s.last_outcome = "incomplete".into();
        let v = from_status(&s);
        assert!(v.owner_note.contains("only reads"));
        assert!(v.facts.iter().any(|(k, val)| k == "Read failures" && val.contains("20 s")));
        assert!(v.facts.iter().any(|(k, _)| k == "State file"));
        assert!(v.activity.contains("backoff"));
    }

    #[test]
    fn disarm_reasons_have_distinct_headlines_and_missing_text_is_disclosed() {
        let mut s = base();
        s.has_record = true;
        for (r, want) in [
            (DisarmReason::UserDisarm, "Paused"),
            (DisarmReason::UserStop, "Stopped"),
            (DisarmReason::ChairDone, "Fulfilled"),
        ] {
            s.disarm_reason = Some(r);
            assert!(from_status(&s).headline.starts_with(want));
        }
        s.target = Some(TargetView { event_id: "h".into(), text: None, followups: 0 });
        assert_eq!(from_status(&s).target.unwrap(), "(original text unavailable)");
    }

    #[test]
    fn attention_is_newest_first_and_capped() {
        let mut s = base();
        s.attention = (0..10).map(|i| Attention { kind: "k".into(), reason: format!("r{i}"), at: i }).collect();
        let v = from_status(&s);
        assert_eq!(v.attention, vec!["r9", "r8", "r7", "r6"]);
    }
}
