use crate::markdown;
use crate::observer_view::ObserverView;
use crate::readview::{ask_state, option_reply_text, rule_briefing, AskState, StalledView, status_line, visible, Filter, ReadView, Tone};
use std::collections::HashMap;
use crate::roomremove::RemoveForm;
use crate::roomform::{FormEvent, RoomForm, Source};
use dioxus::prelude::*;
use pp_contracts::{GroupSource, GroupSummary, Line};

pub const CSS: &str = include_str!("../assets/app.css");

pub fn source_label(s: GroupSource) -> &'static str {
    match s {
        GroupSource::Hosted => "Hosted · live",
        GroupSource::DesktopMirror => "Desktop · read-only",
    }
}

/// `DD-MM-YYYY HH:MM` in the DEVICE's time zone (daylight saving applied for that date).
pub fn fmt_time(secs: f64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_opt(secs as i64, 0).single() {
        Some(t) => t.format("%d-%m-%Y %H:%M").to_string(),
        None => "—".into(),
    }
}

/// Same instant with the UTC offset, for a hover tooltip.
pub fn fmt_time_full(secs: f64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_opt(secs as i64, 0).single().map(|t| t.format("%d-%m-%Y %H:%M:%S %:z").to_string()).unwrap_or_default()
}

/// What the transcript pane shows. Pure data so it can be rendered (and tested) without Hermes.
#[derive(Clone, PartialEq)]
pub enum Pane {
    Idle,
    Loading,
    Failed(String),
    Ready { lines: Vec<Line>, omitted: Option<u64> },
}

#[derive(Clone, PartialEq)]
pub enum Rail {
    Starting,
    Failed(String),
    Ready(Vec<GroupSummary>),
}

#[derive(Props, Clone, PartialEq)]
pub struct ViewProps {
    pub rail: Rail,
    pub selected: Option<String>,
    pub pane: Pane,
    pub observer: Option<ObserverView>,
    /// (member_id, label) of the selected hosted room, for choosing the Chair.
    pub members: Vec<(String, String)>,
    pub draft: String,
    pub notice: Option<String>,
    /// Set while the Hermes engine is down / reconnecting / restarting.
    pub engine: Option<String>,
    pub on_draft: EventHandler<String>,
    pub on_send: EventHandler<String>,
    pub on_stop: EventHandler<()>,
    pub on_select: EventHandler<String>,
    pub boards: Vec<String>,
    pub on_arm: EventHandler<(String, String)>,
    /// Open "Remove this room" confirmation (hosted rooms only).
    pub remove: Option<RemoveForm>,
    pub on_remove_open: EventHandler<()>,
    pub on_remove_typed: EventHandler<String>,
    pub on_remove_cancel: EventHandler<()>,
    pub on_remove_confirm: EventHandler<()>,
    pub on_continue: EventHandler<()>,
    pub on_resume_members: EventHandler<()>,
    pub on_adopt: EventHandler<String>,
    pub on_pause: EventHandler<()>,
    pub on_refresh: EventHandler<()>,
    /// Open form (new room / import); replaces the transcript pane while open.
    pub form: Option<RoomForm>,
    pub on_new_room: EventHandler<()>,
    pub on_import: EventHandler<()>,
    pub on_form: EventHandler<FormEvent>,
    pub on_form_submit: EventHandler<()>,
    pub on_form_cancel: EventHandler<()>,
    /// Reading aids for the selected room (None until the transcript is loaded).
    pub read: Option<ReadView>,
    /// Group key -> open questions waiting for the owner (rail badges).
    pub badges: HashMap<String, usize>,
    /// Prefill the compose box (question reply / option click).
    pub on_reply: EventHandler<String>,
    pub on_dismiss: EventHandler<i64>,
    pub on_mark_read: EventHandler<()>,
    /// Turns Hermes is holding that need the owner (with the room-log explanation).
    pub stalled: Vec<StalledView>,
    pub on_retry_task: EventHandler<String>,
    pub on_ignore_task: EventHandler<(String, bool)>,
    /// Carry on without a stuck linked card (`true`) or wait for it again (`false`).
    pub on_release_card: EventHandler<(String, bool)>,
    /// Result of the last release/wait choice, shown inside the card.
    pub release_msg: Option<String>,
    /// Result of the last retry attempt, shown inside the card.
    pub stalled_msg: Option<String>,
    /// Ask the Chair (given by name) for a plain-language briefing now.
    pub on_request_briefing: EventHandler<String>,
    /// Result of the last briefing request, shown inside the briefing card.
    pub briefing_msg: Option<String>,
    /// Start with the full transcript open instead of the summary page (tests and deep links).
    #[props(default)]
    pub open_transcript: bool,
    /// The Kanban board created with this room (pre-selected in the Arm picker).
    #[props(default)]
    pub default_board: String,
}

#[component]
fn RemoveRoom(remove: Option<RemoveForm>, on_open: EventHandler<()>, on_typed: EventHandler<String>, on_cancel: EventHandler<()>, on_confirm: EventHandler<()>) -> Element {
    rsx! {
        div { class: "removeroom",
            match remove {
                None => rsx! { button { class: "linkbtn", id: "remove-room", title: "Disband this room in Hermes and forget it here", onclick: move |_| on_open.call(()), "Remove this room…" } },
                Some(f) => rsx! {
                    div { class: "confirm danger", id: "remove-box",
                        h3 { "Remove “{f.expected()}”?" }
                        div { class: "muted", "{f.members} members · {f.messages} messages · {f.room_id}" }
                        ul { id: "remove-consequences",
                            for c in f.consequences() { li { key: "{c}", "{c}" } }
                        }
                        div { class: "obs-row",
                            span { class: "k", "Type the room's name to confirm" }
                            input { id: "remove-typed", value: "{f.typed}", placeholder: "{f.expected()}", disabled: f.busy, oninput: move |e| on_typed.call(e.value()) }
                        }
                        if let Some(e) = f.error.clone() { div { class: "err", id: "remove-error", "{e}" } }
                        div { class: "askbtns",
                            button { class: "danger", id: "remove-confirm", disabled: !f.can_confirm(), onclick: move |_| on_confirm.call(()), if f.busy { "Removing…" } else { "Remove this room for good" } }
                            button { id: "remove-cancel", disabled: f.busy, onclick: move |_| on_cancel.call(()), "Cancel" }
                        }
                    }
                },
            }
        }
    }
}

#[component]
fn MemberTroubleCard(trouble: Vec<pp_daemon::service::MemberTroubleStatus>, held: bool, on_resume: EventHandler<()>) -> Element {
    rsx! {
        if !trouble.is_empty() {
            section { class: "trouble", id: "member-trouble",
                h3 { "Members having trouble" }
                if held {
                    div { class: "obs-note", id: "trouble-held", "The app has stopped starting new rounds, because another round would only fail again for the same reason. Discussion in the room is not affected." }
                }
                for m in trouble.clone() {
                    div { class: "ask", key: "{m.member}", id: "trouble-{m.member}",
                        div { class: "askhead",
                            strong { "{m.member}" }
                            span { class: "muted", " — {m.cause} · {m.failures} turn{plural(m.failures)} failed in a row" }
                            if m.since_at > 0.0 { span { class: "muted", " · since {fmt_time_full(m.since_at)}" } }
                        }
                        div { class: "muted", "{m.advice}" }
                        if !m.last_error.is_empty() { div { class: "muted small", title: "As reported by Hermes", "“{m.last_error}”" } }
                    }
                }
                if held {
                    div { class: "askbtns",
                        button { class: "reply", id: "trouble-resume", title: "Sends nothing by itself: the next round goes out when something is due, and one more failure holds it again", onclick: move |_| on_resume.call(()), "Resume rounds — I have fixed it" }
                    }
                }
            }
        }
    }
}

#[component]
fn StuckWorkCard(stuck: Vec<pp_daemon::service::StuckWorkStatus>, msg: Option<String>, on_release: EventHandler<(String, bool)>) -> Element {
    rsx! {
        if !stuck.is_empty() {
            section { class: "trouble", id: "stuck-work",
                h3 { "Work the room is waiting on is stuck" }
                div { class: "obs-note", "Nobody is making these cards progress, so waiting for them would hold the room indefinitely. The app has told the council once so the Execution Manager can unblock them. You can also carry on without a card; nothing is changed on the board." }
                for s in stuck.clone() {
                    div { class: "ask", key: "{s.task_id}", id: "stuck-{s.task_id}",
                        div { class: "askhead",
                            strong { "{s.task_id}" }
                            span { class: "muted", " — {s.title} · {s.assignee} · {s.status} · {s.age}" }
                        }
                        div { class: "muted", title: if s.source == "hermes" { "Hermes' own board diagnostic" } else { "The app's own finding: no board activity for a long time" }, "{s.reason}" }
                        div { class: "askbtns",
                            if s.released {
                                span { class: "muted", id: "stuck-released-{s.task_id}", "Carrying on without it. " }
                                button { id: "stuck-wait-{s.task_id}", onclick: { let t = s.task_id.clone(); move |_| on_release.call((t.clone(), false)) }, "Wait for it again" }
                            } else {
                                button { class: "reply", id: "stuck-release-{s.task_id}", title: "The room stops waiting for this card. The card is not touched; if it ever finishes, its result still reaches the council.", onclick: { let t = s.task_id.clone(); move |_| on_release.call((t.clone(), true)) }, "Carry on without it" }
                            }
                        }
                    }
                }
                if let Some(m) = msg { div { class: "muted", id: "stuck-msg", "{m}" } }
            }
        }
    }
}

fn plural(n: u32) -> &'static str {
    if n == 1 { "" } else { "s" }
}

#[component]
fn StalledCard(stalled: Vec<StalledView>, ignored: Vec<String>, sends_on: bool, msg: Option<String>, on_retry: EventHandler<String>, on_ignore: EventHandler<(String, bool)>) -> Element {
    let mut confirm = use_signal(|| None::<String>);
    rsx! {
        if !stalled.is_empty() || !ignored.is_empty() {
            section { class: "stalled", id: "stalled",
                if !stalled.is_empty() { h3 { "Hermes is holding this room" } }
                for s in stalled.clone() {
                    div { class: "ask", key: "{s.task_id}", id: "stalled-{s.task_id}",
                        div { class: "askq", "{s.text}" }
                        if s.at > 0.0 { div { class: "muted", "since {fmt_time(s.at)}" } }
                        if s.can_retry {
                            div { class: "askbtns",
                                button { class: "reply", id: "ignore", title: "The app stops waiting for this turn and goes on with the council. Nothing changes in Hermes.", onclick: { let t = s.task_id.clone(); move |_| on_ignore.call((t.clone(), true)) }, "Carry on without it" }
                            }
                            div { class: "muted", "The app stops waiting for this turn and sends the council its next round. Nothing is changed in Hermes; the turn stays listed there and you can hold for it again." }
                            if sends_on {
                                if confirm.read().as_deref() == Some(s.task_id.as_str()) {
                                    div { class: "confirm", id: "retry-confirm",
                                        div { class: "muted", "Hermes will run that turn again from its original prompt, so the member answers what was said back then. Hermes only lets the process that runs this room's turns do that, so it may be refused. Continue?" }
                                        div { class: "askbtns",
                                            button { id: "retry-yes", onclick: { let t = s.task_id.clone(); move |_| { confirm.set(None); on_retry.call(t.clone()); } }, "Ask Hermes to retry" }
                                            button { id: "retry-no", onclick: move |_| confirm.set(None), "Cancel" }
                                        }
                                    }
                                } else {
                                    div { class: "askbtns",
                                        button { id: "retry", onclick: { let t = s.task_id.clone(); move |_| confirm.set(Some(t.clone())) }, "Or ask Hermes to retry it…" }
                                    }
                                }
                            }
                        } else {
                            div { class: "muted", "Decide it in Hermes Desktop; the app keeps waiting for it." }
                        }
                    }
                }
                if let Some(m) = msg.clone() { div { class: "obs-note", id: "stalled-msg", "{m}" } }
                if !ignored.is_empty() {
                    div { class: "muted", id: "ignored-note",
                        "Carrying on without {ignored.len()} stalled turn(s) that Hermes still lists. "
                        button { class: "linkbtn", id: "unignore", onclick: { let t = ignored[0].clone(); move |_| on_ignore.call((t.clone(), false)) }, "Hold for it again" }
                    }
                }
            }
        }
    }
}

pub fn new_label(n: usize) -> String {
    format!("↑ New since you last looked ({n} message{})", if n == 1 { "" } else { "s" })
}

fn toggle(v: &mut Vec<i64>, s: i64) {
    if let Some(p) = v.iter().position(|x| *x == s) {
        v.remove(p);
    } else {
        v.push(s);
    }
}

/// Seconds since the epoch, for ages shown next to the briefing.
fn now_secs() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn mins(secs: i64) -> String {
    if secs < 90 { format!("{secs} s") } else { format!("{} min", secs / 60) }
}

#[component]
fn BriefingPanel(read: ReadView, observer: Option<ObserverView>, held: bool, msg: Option<String>, on_ask: EventHandler<String>, on_jump: EventHandler<i64>, on_continue: EventHandler<()>) -> Element {
    let mut confirm = use_signal(|| false);
    let now = now_secs();
    let state = ask_state(&read, now);
    let sends_on = observer.as_ref().is_some_and(|o| o.sends_on);
    let chair = read.chair.clone();
    let can_ask = read.hosted && sends_on && chair.is_some() && !held && state == AskState::Idle;
    let why_not = if !read.hosted {
        Some("This is a read-only view of a Desktop group, so the app cannot ask its Chair.".to_string())
    } else if !sends_on {
        Some("Sending is not allowed for this room, so the app cannot ask the Chair for an update.".to_string())
    } else if chair.is_none() {
        Some("No Chair is known for this room yet (arm the room with a Chair first).".to_string())
    } else if held {
        Some("Hermes is holding this room on a stalled turn; the Chair cannot answer until that is dealt with.".to_string())
    } else {
        None
    };
    let rules = if read.briefing.is_none() { rule_briefing(&read, observer.as_ref()) } else { vec![] };
    rsx! {
        section { class: "briefing", id: "briefing",
            h3 { "Where things stand" }
            if let Some(b) = read.briefing.clone() {
                if !b.summary.is_empty() { div { class: "btext", id: "briefing-summary", "{b.summary}" } }
                if !b.points.is_empty() {
                    ul { class: "bpoints", id: "briefing-points",
                        for (i, (label, text)) in b.points.clone().into_iter().enumerate() {
                            li { key: "{i}",
                                if !label.is_empty() { span { class: "k", "{label}" } }
                                span { "{text}" }
                            }
                        }
                    }
                }
                div { class: "muted", id: "briefing-meta",
                    "The Chair's summary, written {b.when} ago ({fmt_time(b.at)}) · {b.since_messages} council message(s) since. "
                    if b.stale { span { class: "chip warn", id: "briefing-stale", "may be out of date" } }
                    button { class: "linkbtn", onclick: { let s = b.seq; move |_| on_jump.call(s) }, "show message" }
                }
                if !read.briefings_older.is_empty() {
                    details { class: "decisions", id: "briefing-older",
                        summary { "Earlier summaries ({read.briefings_older.len()})" }
                        for o in read.briefings_older.clone() {
                            div { class: "dec", key: "{o.seq}",
                                div { class: "muted", "{fmt_time(o.at)} · {o.when} ago" }
                                if !o.summary.is_empty() { div { "{o.summary}" } }
                                for (label, text) in o.points.clone() { div { class: "muted", if !label.is_empty() { "{label}: " } "{text}" } }
                            }
                        }
                    }
                }
            } else {
                div { class: "muted", id: "briefing-none", "The Chair has not written a summary yet. What the app can tell you from what it sees:" }
                ul { class: "bpoints", id: "briefing-rules",
                    for (i, t) in rules.into_iter().enumerate() { li { key: "{i}", span { "{t}" } } }
                }
            }
            match state {
                AskState::Waiting { at, secs } => rsx! { div { class: "obs-note", id: "briefing-waiting", "Asked the Chair at {fmt_time(at)} ({mins(secs)} ago) — waiting for the answer…" } },
                AskState::Overdue { at, secs } => rsx! { div { class: "obs-note", id: "briefing-overdue", "Asked the Chair at {fmt_time(at)}; still no answer after {mins(secs)}. The Chair may be busy, or Hermes may be holding the room." } },
                AskState::Idle => rsx! {},
            }
            if can_ask {
                if *confirm.read() {
                    div { class: "confirm", id: "briefing-confirm",
                        div { class: "muted", "This posts one short message in the room, addressed to the Chair only. It does not count as a round and does not restart the council." }
                        div { class: "askbtns",
                            button { id: "briefing-yes", onclick: { let c = chair.clone().unwrap_or_default(); move |_| { confirm.set(false); on_ask.call(c.clone()); } }, "Send the request" }
                            button { id: "briefing-no", onclick: move |_| confirm.set(false), "Cancel" }
                        }
                    }
                } else {
                    div { class: "askbtns", button { id: "briefing-ask", onclick: move |_| confirm.set(true), "Ask the Chair for an update…" } }
                }
            } else if state == AskState::Idle {
                if let Some(w) = why_not { div { class: "muted", id: "briefing-why", "{w}" } }
            }
            if let Some(m) = msg { div { class: "obs-note", id: "briefing-msg", "{m}" } }
            if let Some(o) = observer.clone().filter(|o| o.armed) {
                div { class: if o.rounds_cap.is_some_and(|c| o.rounds_used as u32 >= c) { "rounds full" } else { "rounds muted" }, id: "rounds-line",
                    match o.rounds_cap {
                        Some(c) => rsx! { span { "Follow-up rounds the app may send: {o.rounds_used} of {c} used" } },
                        None => rsx! { span { "Follow-up rounds sent by the app: {o.rounds_used} (no limit)" } },
                    }
                    if o.rounds_cap.is_some_and(|c| o.rounds_used as u32 >= c) && o.sends_on {
                        button { class: "linkbtn", id: "rounds-continue", title: "Allow more follow-up rounds; nothing is sent by pressing this", onclick: move |_| on_continue.call(()), "Allow +{o.continue_by} more" }
                    }
                }
            }
        }
    }
}

#[component]
fn NeedsYou(read: ReadView, can_reply: bool, on_reply: EventHandler<String>, on_send: EventHandler<String>, on_dismiss: EventHandler<i64>, on_jump: EventHandler<i64>) -> Element {
    // (ask seq, the exact text that would be posted) — nothing is sent until the owner confirms
    let mut confirm = use_signal(|| None::<(i64, String)>);
    rsx! {
        if !read.asks.is_empty() || read.mentions > 0 {
            section { class: "needsyou", id: "needs-you",
                if !read.asks.is_empty() {
                    h3 { "Needs you ({read.asks.len()})" }
                }
                for a in read.asks.clone() {
                    div { class: "ask", key: "{a.seq}", id: "ask-{a.seq}",
                        div { class: "askhead",
                            strong { "{a.asker}" }
                            span { class: "muted", " asked · waiting {a.waiting}" }
                            if a.reminders > 0 { span { class: "chip", "reminded {a.reminders}×" } }
                            if a.explicit { span { class: "chip", "marked as a question" } }
                            if a.from_briefing { span { class: "chip", id: "from-briefing", title: "The Chair's summary says only you can decide this. It is the Chair's claim; answering in the room or Dismiss clears it.", "from the Chair's summary" } }
                        }
                        div { class: "askq", "{a.question}" }
                        if !a.options.is_empty() && can_reply {
                            div { class: "opts",
                                for o in a.options.clone() {
                                    button { class: "opt", key: "{o}", onclick: { let (o, who, q, seq) = (o.clone(), a.asker.clone(), a.question.clone(), a.seq); move |_| confirm.set(Some((seq, option_reply_text(&who, &q, &o)))) }, "{o}" }
                                }
                            }
                        }
                        if let Some((cs, text)) = confirm.read().clone().filter(|(s, _)| *s == a.seq) {
                            div { class: "confirm", id: "confirm-box",
                                div { class: "muted", "This will be posted to the room as you:" }
                                div { class: "askq", id: "confirm-text", "{text}" }
                                div { class: "askbtns",
                                    button { class: "reply", id: "confirm-send", onclick: { let t = text.clone(); move |_| { confirm.set(None); on_send.call(t.clone()); } }, "Send" }
                                    button { id: "confirm-edit", onclick: { let t = text.clone(); move |_| { confirm.set(None); on_reply.call(t.clone()); } }, "Edit first" }
                                    button { id: "confirm-cancel", onclick: move |_| { let _ = cs; confirm.set(None) }, "Cancel" }
                                }
                            }
                        }
                        div { class: "askbtns",
                            if can_reply { button { class: "reply", onclick: { let who = a.asker.clone(); move |_| on_reply.call(format!("Re {who}: ")) }, "Reply" } }
                            button { class: "jump", onclick: { let s = a.seq; move |_| on_jump.call(s) }, "Show message" }
                            button { class: "dismiss", onclick: { let s = a.seq; move |_| on_dismiss.call(s) }, "Dismiss" }
                        }
                    }
                }
                if !read.asks.is_empty() && !can_reply {
                    div { class: "obs-note", "Answering from here needs sending to be allowed for this room (pp-app --allow-sends <room_id>), or answer in the Desktop app." }
                }
                if read.mentions > 0 {
                    div { class: "muted", id: "tagged", "Also tagged you {read.mentions}× without a question." }
                }
            }
        }
    }
}

#[component]
fn StatusStrip(read: ReadView, observer: Option<ObserverView>, on_mark_read: EventHandler<()>, on_jump: EventHandler<i64>) -> Element {
    let (tone, text) = status_line(&read, observer.as_ref());
    let tone_class = match tone {
        Tone::NeedsYou => "needs",
        Tone::Paused => "paused",
        Tone::Working => "working",
        Tone::Quiet => "quiet",
    };
    let latest = read.verdicts.first().cloned();
    let sent_word = if read.sent_total == 1 { "round" } else { "rounds" };
    rsx! {
        section { class: "statusbar {tone_class}", id: "statusbar",
            div { class: "stat", id: "stat-line", "{text}" }
            if let Some(v) = latest {
                div { class: "stat-row",
                    span { class: "k", "Chair's latest verdict" }
                    span { class: "chip v-{v.kind.to_lowercase()}", "{v.kind}" }
                    span { "{v.detail}" }
                    span { class: "muted", " · {v.when} ago" }
                    button { class: "linkbtn", onclick: { let s = v.seq; move |_| on_jump.call(s) }, "show" }
                }
            }
            if let Some(c) = read.chair.clone() {
                div { class: "stat-row muted", id: "chair-line", if read.chair_inferred { "Chair: {c} (guessed from who issues GREEN/BLOCK verdicts)" } else { "Chair: {c}" } }
            }
            if read.unread_messages > 0 && read.hosted {
                div { class: "stat-row",
                    span { class: "chip", id: "unread", "{read.unread_messages} new" }
                    span { class: "muted", " ≈{read.unread_words} words from the council since you last looked" }
                    button { class: "linkbtn", id: "mark-read", onclick: move |_| on_mark_read.call(()), "Mark all read" }
                }
            }
            if read.sent_total > 0 {
                details { class: "decisions", id: "sent-log",
                    summary { "What the app sent ({read.sent_total} {sent_word})" }
                    for s in read.sent.clone() {
                        div { class: "dec sentrow", key: "{s.seq}",
                            span { class: "chip", "#{s.n}" }
                            span { class: "muted", "{fmt_time(s.at)}" }
                            span { "{s.why}" }
                            span { class: "muted", " · {s.outcome}" }
                            button { class: "linkbtn", onclick: { let q = s.seq; move |_| on_jump.call(q) }, "show" }
                        }
                    }
                    if read.sent_total > read.sent.len() { div { class: "muted", "…and {read.sent_total - read.sent.len()} older" } }
                }
            }
            if read.verdicts.len() > 1 {
                details { class: "decisions", id: "decisions",
                    summary { "Chair's decisions ({read.verdicts.len()})" }
                    for v in read.verdicts.clone() {
                        div { class: "dec", key: "{v.seq}",
                            span { class: "chip v-{v.kind.to_lowercase()}", "{v.kind}" }
                            span { "{v.detail}" }
                            span { class: "muted", " · {v.when} ago" }
                            button { class: "linkbtn", onclick: { let s = v.seq; move |_| on_jump.call(s) }, "show" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RoomFormView(form: RoomForm, on_form: EventHandler<FormEvent>, on_submit: EventHandler<()>, on_cancel: EventHandler<()>) -> Element {
    let title = match &form.source {
        Source::New => "New hosted room".to_string(),
        Source::Import(n) => format!("Import “{n}” as a hosted room"),
    };
    rsx! {
        section { class: "roomform", id: "roomform",
            h2 { "{title}" }
            for n in form.notes.clone() { div { class: "obs-note", "{n}" } }
            div { class: "obs-row",
                span { class: "k", "Room name" }
                input { id: "rf-name", value: "{form.name}", oninput: move |e| on_form.call(FormEvent::Name(e.value())) }
            }
            div { class: "obs-row", span { class: "k", "Members" } span { class: "muted", "a profile, a short handle (used for @mentions) and an optional display name" } }
            for (i, m) in form.members.clone().into_iter().enumerate() {
                div { class: "rf-member", key: "{i}",
                    select { class: "rf-profile", value: "{m.profile}", onchange: move |e| on_form.call(FormEvent::Profile(i, e.value())),
                        option { value: "", selected: m.profile.is_empty(), "(choose a profile)" }
                        for p in form.profiles.clone() {
                            option { value: "{p.name}", selected: m.profile == p.name, "{p.name} — {p.model}" }
                        }
                    }
                    input { class: "rf-handle", placeholder: "handle", value: "{m.handle}", oninput: move |e| on_form.call(FormEvent::Handle(i, e.value())) }
                    input { class: "rf-display", placeholder: "display name", value: "{m.display}", oninput: move |e| on_form.call(FormEvent::Display(i, e.value())) }
                    button { class: "rf-remove", onclick: move |_| on_form.call(FormEvent::Remove(i)), "Remove" }
                }
            }
            div { class: "obs-actions", button { id: "rf-add", onclick: move |_| on_form.call(FormEvent::Add), "Add member" } }
            label { class: "rf-board",
                input { id: "rf-makeboard", r#type: "checkbox", checked: form.make_board, onchange: move |e| on_form.call(FormEvent::MakeBoard(e.checked())) }
                " Create a Kanban board for this room, so its cards stay apart from your other work. Ticked by default; untick to use an existing board (choose it when arming)."
            }
            if form.make_board {
                div { class: "obs-row",
                    span { class: "k", "Board name" }
                    input { id: "rf-boardslug", value: "{form.board_slug}", oninput: move |e| on_form.call(FormEvent::BoardSlug(e.value())) }
                }
                if let Some(p) = form.board_problem() { div { class: "err", id: "rf-board-problem", "{p}" } }
            }
            label { class: "rf-allow",
                input { id: "rf-allow", r#type: "checkbox", checked: form.allow_sends, onchange: move |e| on_form.call(FormEvent::Allow(e.checked())) }
                " Allow this app to post in this room (your messages and automatic continuation rounds). Off by default; you can also allow it later with pp-app --allow-sends."
            }
            if let Some(err) = form.error.clone() { div { class: "err", id: "rf-error", "{err}" } }
            div { class: "obs-actions",
                button { id: "rf-create", disabled: form.busy, onclick: move |_| on_submit.call(()), if form.busy { "Creating…" } else { "Create room" } }
                button { id: "rf-cancel", onclick: move |_| on_cancel.call(()), "Cancel" }
            }
        }
    }
}

/// First member whose label says "chair" (explicit pick always wins; empty = no Chair).
pub fn default_chair(members: &[(String, String)]) -> String {
    members.iter().find(|(_, l)| l.to_lowercase().contains("chair")).map(|(id, _)| id.clone()).unwrap_or_default()
}

#[component]
pub fn View(props: ViewProps) -> Element {
    // The owner's pick, tied to the room it was made in; otherwise the room's own board (if it was created with one).
    let mut board_pick = use_signal(|| None::<(String, String)>);
    // The user's explicit pick (None = never touched). The default is derived from the CURRENT members on every
    // render: the first render happens before a room is selected, so a value computed once would stay empty.
    let mut chair_pick = use_signal(|| None::<String>);
    let mut adopt_text = use_signal(String::new);
    let mut expanded = use_signal(Vec::<i64>::new);
    let mut filter = use_signal(|| Filter::All);
    let mut hidden = use_signal(Vec::<String>::new);
    // The full chat is a separate page: the room whose transcript is open (None = the briefing page).
    let mut transcript_of = use_signal(|| if props.open_transcript { props.selected.clone() } else { None });
    let selected_key = props.selected.clone();
    let on_jump = use_callback(move |seq: i64| {
        transcript_of.set(selected_key.clone());
        expanded.with_mut(|v| {
            if !v.contains(&seq) {
                v.push(seq)
            }
        });
        spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let _ = document::eval(&format!("document.getElementById('m-{seq}')?.scrollIntoView({{block:'center'}});"));
        });
    });
    let chair = chair_pick().unwrap_or_else(|| default_chair(&props.members));
    let board: String = match board_pick() {
        Some((k, b)) if Some(&k) == props.selected.as_ref() => b,
        _ => props.default_board.clone(),
    };
    let is_mirror = props.selected.as_deref().is_some_and(|k| k.starts_with("mirror:"));
    // The briefing page is the default; the full chat opens on request (and is shown directly while the reading aids are not loaded).
    let transcript_open = props.selected.is_some() && transcript_of.read().as_deref() == props.selected.as_deref();
    rsx! {
        style { "{CSS}" }
        div { class: "shell",
            nav { class: "rail",
                h1 { "Patch Parliament" }
                if let Some(b) = props.engine.clone() { div { class: "engine-banner", id: "engine-banner", "{b}" } }
                button { id: "new-room", class: "newroom", onclick: move |_| props.on_new_room.call(()), "+ New room" }
                match &props.rail {
                    Rail::Starting => rsx! { p { class: "muted", id: "status", "Starting Hermes…" } },
                    Rail::Failed(e) => rsx! { p { class: "err", id: "status", "Cannot reach Hermes: {e}" } },
                    Rail::Ready(groups) => rsx! {
                        p { class: "muted", id: "status", "{groups.len()} groups" }
                        ul {
                            for g in groups.clone() {
                                li {
                                    key: "{g.key}",
                                    class: if props.selected.as_deref() == Some(g.key.as_str()) { "item sel" } else { "item" },
                                    onclick: {
                                        let k = g.key.clone();
                                        move |_| props.on_select.call(k.clone())
                                    },
                                    div { class: "name", "{g.name}"
                                        if let Some(n) = props.badges.get(&g.key).copied().filter(|n| *n > 0) { span { class: "badge", title: "{n} question(s) waiting for you", "{n}" } }
                                    }
                                    div { class: "meta", "{source_label(g.source)} · {g.members} members" }
                                }
                            }
                        }
                    },
                }
            }
            main { class: "pane",
                if let Some(f) = props.form.clone() {
                    RoomFormView { form: f, on_form: props.on_form, on_submit: props.on_form_submit, on_cancel: props.on_form_cancel }
                } else {
                match &props.pane {
                    Pane::Idle => rsx! {
                        p { class: "muted", "Select a group." }
                        if let Some(n) = props.notice.clone() { div { class: "obs-note", id: "notice", "{n}" } }
                    },
                    Pane::Loading => rsx! { p { class: "muted", "Loading…" } },
                    Pane::Failed(e) => rsx! { p { class: "err", "{e}" } },
                    Pane::Ready { lines, omitted } => rsx! {
                        if props.read.is_some() {
                            div { class: "pagebar",
                                if transcript_open {
                                    button { id: "back-briefing", onclick: move |_| transcript_of.set(None), "← Back to the summary" }
                                } else {
                                    button { id: "open-transcript", title: "Every message the council wrote, newest first", onclick: { let k = props.selected.clone(); move |_| transcript_of.set(k.clone()) }, "Full transcript ({lines.len()} messages)" }
                                }
                            }
                        }
                        if !transcript_open || props.read.is_none() {
                        MemberTroubleCard { trouble: props.observer.as_ref().map(|o| o.member_trouble.clone()).unwrap_or_default(), held: props.observer.as_ref().is_some_and(|o| o.trouble_held), on_resume: props.on_resume_members }
                        StuckWorkCard { stuck: props.observer.as_ref().map(|o| o.stuck_work.clone()).unwrap_or_default(), msg: props.release_msg.clone(), on_release: props.on_release_card }
                        StalledCard { stalled: props.stalled.clone(), ignored: props.observer.as_ref().map(|o| o.native_ignored.clone()).unwrap_or_default(), sends_on: props.observer.as_ref().is_some_and(|o| o.sends_on), msg: props.stalled_msg.clone(), on_retry: props.on_retry_task, on_ignore: props.on_ignore_task }
                        if let Some(r) = props.read.clone() {
                            NeedsYou { read: r.clone(), can_reply: props.observer.as_ref().is_some_and(|o| o.sends_on), on_reply: props.on_reply, on_send: props.on_send, on_dismiss: props.on_dismiss, on_jump }
                            BriefingPanel { read: r.clone(), observer: props.observer.clone(), held: !props.stalled.is_empty() || props.observer.as_ref().is_some_and(|o| !o.native_pending.is_empty()), msg: props.briefing_msg.clone(), on_ask: props.on_request_briefing, on_jump, on_continue: props.on_continue }
                            StatusStrip { read: r, observer: props.observer.clone(), on_mark_read: props.on_mark_read, on_jump }
                        }
                        if let Some(o) = props.observer.clone() {
                            section { class: "observer", id: "observer",
                                div { class: "obs-head",
                                    span { class: "obs-title", "Continuation observer" }
                                    span { class: "obs-state", "{o.headline}" }
                                }
                                div { class: "obs-note off", "{o.sends_note}" }
                                div { class: "obs-note", "{o.owner_note}" }
                                div { class: "obs-note", "{o.activity}" }
                                if let Some(t) = o.target.clone() { div { class: "obs-row", span { class: "k", "Bound request" } span { "{t}" } } }
                                if let Some(x) = o.outstanding.clone() { div { class: "obs-row", span { class: "k", "Root" } span { "{x}" } } }
                                if let Some(h) = o.hold.clone() { div { class: "obs-row", span { class: "k", "Hold" } span { "{h}" } } }
                                for (k, v) in o.facts.clone() { div { class: "obs-row", span { class: "k", "{k}" } span { "{v}" } } }
                                for a in o.attention.clone() { div { class: "obs-att", "{a}" } }
                                if o.can_arm {
                                    div { class: "obs-row",
                                        span { class: "k", "Chair" }
                                        select { id: "chair", value: "{chair}", onchange: move |e| chair_pick.set(Some(e.value())),
                                            option { value: "", "(no Chair — fulfilment tokens will not be accepted)" }
                                            for (id, label) in props.members.clone() {
                                                option { value: "{id}", selected: chair == id, "{label}" }
                                            }
                                        }
                                    }
                                    div { class: "obs-row",
                                        span { class: "k", "Board" }
                                        select { id: "board", value: "{board}", onchange: { let k = props.selected.clone().unwrap_or_default(); move |e| board_pick.set(Some((k.clone(), e.value()))) },
                                            option { value: "", "(no board — cards are not tracked)" }
                                            for b in props.boards.clone() {
                                                option { value: "{b}", selected: board == b, "{b}" }
                                            }
                                        }
                                    }
                                }
                                if let Some(m) = o.link_marker.clone() {
                                    div { class: "obs-row", span { class: "k", "Link line" } code { id: "link-marker", "{m}" } }
                                    div { class: "obs-note", "Put this line in a Kanban card's body to link the card to this goal; the card then appears below and, when it finishes or blocks, can trigger a continuation. Read-only: the app never edits the board." }
                                }
                                if o.adopt_ok {
                                    div { class: "obs-row adopt",
                                        span { class: "k", "Adopt a card" }
                                        input { id: "adopt-id", placeholder: "t_5ecd3019", value: "{adopt_text}", oninput: move |e| adopt_text.set(e.value()) }
                                        button { id: "adopt", disabled: adopt_text.read().trim().is_empty(), onclick: move |_| { props.on_adopt.call(adopt_text.read().clone()); adopt_text.set(String::new()); }, "Track this card" }
                                    }
                                    div { class: "obs-note", "Cards without the link line (made before arming, or by an agent that ignored it) are invisible to the app. Adopting one starts tracking it and, if it already finished, delivers its result to the council. The card itself is never edited." }
                                    for id in o.mentioned.clone() {
                                        div { class: "obs-row", key: "{id}",
                                            span { class: "k", "Named in the room" }
                                            code { "{id}" }
                                            button { class: "adopt-chip", onclick: { let id = id.clone(); move |_| props.on_adopt.call(id.clone()) }, "Track" }
                                        }
                                    }
                                }
                                if !o.tasks.is_empty() {
                                    div { class: "obs-row", span { class: "k", "Linked cards" } }
                                    for t in o.tasks.clone() { div { class: "obs-card", "{t}" } }
                                }
                                div { class: "obs-actions",
                                    if o.can_arm { button { id: "arm", onclick: move |_| props.on_arm.call((chair.clone(), board.clone())), "Arm on latest request (read-only)" } }
                                    if o.can_pause { button { id: "pause", onclick: move |_| props.on_pause.call(()), "Pause continuation" } }
                                    button { id: "refresh", onclick: move |_| props.on_refresh.call(()), "Check now" }
                                    if o.limit_hit { button { id: "continue-rounds", onclick: move |_| props.on_continue.call(()), "Continue +{o.continue_by} rounds" } }
                                    if o.sends_on { button { id: "stop", class: "danger", onclick: move |_| props.on_stop.call(()), "Stop discussion (native)" } }
                                }
                                if o.sends_on {
                                    div { class: "compose",
                                        textarea { id: "compose", rows: "3", placeholder: "Write to the room as yourself…", value: "{props.draft}",
                                            oninput: move |e| props.on_draft.call(e.value()) }
                                        button { id: "send", disabled: props.draft.trim().is_empty(), onclick: move |_| props.on_send.call(props.draft.clone()), "Send as you" }
                                    }
                                } else {
                                    div { class: "obs-note", id: "compose-off", "Sending is not allowed for this room. Allow it deliberately with: pp-app --allow-sends <room_id>" }
                                }
                                if let Some(n) = props.notice.clone() { div { class: "obs-note", id: "notice", "{n}" } }
                                if props.selected.as_deref().is_some_and(|k| k.starts_with("hosted:")) {
                                    RemoveRoom { remove: props.remove.clone(), on_open: props.on_remove_open, on_typed: props.on_remove_typed, on_cancel: props.on_remove_cancel, on_confirm: props.on_remove_confirm }
                                }
                            }
                        }
                        if is_mirror {
                            div { class: "banner",
                                button { id: "import-room", class: "importbtn", onclick: move |_| props.on_import.call(()), "Import as hosted room…" }
                                "Read-only view of a Desktop bot group (synced mirror; may lag the Desktop)."
                                if let Some(n) = omitted { " At least {n} earlier messages are not in the mirror." }
                            }
                        }
                        }
                        if transcript_open || props.read.is_none() {
                        if let Some(r) = props.read.clone().filter(|r| r.rows.len() == lines.len() && !lines.is_empty()) {
                            div { class: "filters", id: "filters",
                                for (f, label) in [(Filter::All, "All"), (Filter::Chair, "Chair"), (Filter::NeedsYou, "Needs you"), (Filter::Cards, "Cards")] {
                                    button { key: "{label}", class: if *filter.read() == f { "fchip on" } else { "fchip" }, onclick: move |_| filter.set(f), "{label}" }
                                }
                                span { class: "muted", " hide:" }
                                for s in r.speakers.clone() {
                                    button { key: "{s}", class: if hidden.read().contains(&s) { "fchip on" } else { "fchip" }, title: "hide / show {s}",
                                        onclick: { let s = s.clone(); move |_| hidden.with_mut(|h| { if let Some(p) = h.iter().position(|x| *x == s) { h.remove(p); } else { h.push(s.clone()); } }) }, "{s}" }
                                }
                            }
                        }
                        div { class: "log",
                            if lines.is_empty() { p { class: "muted", "No messages." } }
                            if let Some(r) = props.read.clone().filter(|r| r.rows.len() == lines.len()) {
                                for (i, (l, m)) in lines.iter().zip(r.rows.clone().into_iter()).enumerate().rev() {
                                    if visible(&m, *filter.read(), &hidden.read()) {
                                        div { key: "{l.id}-{i}", id: "m-{m.seq}",
                                            class: format!("msg{}{}{}{}", if l.is_user { " user" } else { "" }, if m.kind == pp_core::digest::RowKind::AutoRound { " auto" } else { "" }, if m.asks_you { " asks" } else { "" }, if m.chair { " chairmsg" } else { "" }),
                                            if m.kind == pp_core::digest::RowKind::AutoRound {
                                                div { class: "autoline",
                                                    span { "{m.headline}" }
                                                    span { class: "time", title: "{fmt_time_full(l.at)}", " {fmt_time(l.at)}" }
                                                    button { class: "linkbtn", onclick: { let s = m.seq; move |_| expanded.with_mut(|v| toggle(v, s)) }, if expanded.read().contains(&m.seq) { "hide" } else { "show" } }
                                                }
                                                if expanded.read().contains(&m.seq) { div { class: "body", dangerous_inner_html: markdown::render(&l.text) } }
                                            } else {
                                                div { class: "who", "{l.author}" span { class: "time", title: "{fmt_time_full(l.at)}", " {fmt_time(l.at)}" }
                                                    if let Some(v) = m.verdict.clone() { span { class: "chip v-{v.to_lowercase()}", "{v}" } }
                                                    if m.asks_you { span { class: "chip ask-chip", "asks you" } }
                                                    else if m.mentions_you { span { class: "chip", "tags you" } }
                                                }
                                                if m.long && !expanded.read().contains(&m.seq) {
                                                    div { class: "body collapsedmsg",
                                                        span { class: "hl", "{m.headline}" }
                                                        span { class: "muted", " · {m.words} words" }
                                                        button { class: "linkbtn expand", onclick: { let s = m.seq; move |_| expanded.with_mut(|v| toggle(v, s)) }, "Show full message" }
                                                    }
                                                } else {
                                                    div { class: "body", dangerous_inner_html: markdown::render(&l.text) }
                                                    if m.long { button { class: "linkbtn collapse", onclick: { let s = m.seq; move |_| expanded.with_mut(|v| toggle(v, s)) }, "Collapse" } }
                                                }
                                            }
                                            if r.marker_seq == Some(m.seq) { div { class: "newmark", id: "newmark", "{new_label(r.unread_messages)}" } }
                                        }
                                    }
                                }
                            } else {
                                for (i, l) in lines.iter().enumerate().rev() {
                                    div { key: "{l.id}-{i}", class: if l.is_user { "msg user" } else { "msg" },
                                        div { class: "who", "{l.author}" span { class: "time", title: "{fmt_time_full(l.at)}", " {fmt_time(l.at)}" } }
                                        div { class: "body", dangerous_inner_html: markdown::render(&l.text) }
                                    }
                                }
                            }
                        }
                        }
                    },
                }
                }
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn render(rail: Rail, selected: Option<&str>, pane: Pane) -> String {
        render_with(rail, selected, pane, None)
    }

    pub fn render_with(rail: Rail, selected: Option<&str>, pane: Pane, observer: Option<ObserverView>) -> String {
        render_full(rail, selected, pane, observer, None)
    }

    pub fn render_full(rail: Rail, selected: Option<&str>, pane: Pane, observer: Option<ObserverView>, form: Option<RoomForm>) -> String {
        render_read(rail, selected, pane, observer, form, None, HashMap::new())
    }

    pub fn render_engine(engine: Option<String>) -> String {
        let (rail, pane) = (Rail::Ready(groups()), Pane::Idle);
        render_read_e(rail, None, pane, None, None, None, HashMap::new(), engine)
    }

    pub fn render_read(rail: Rail, selected: Option<&str>, pane: Pane, observer: Option<ObserverView>, form: Option<RoomForm>, read: Option<ReadView>, badges: HashMap<String, usize>) -> String {
        render_read_e(rail, selected, pane, observer, form, read, badges, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_read_e(rail: Rail, selected: Option<&str>, pane: Pane, observer: Option<ObserverView>, form: Option<RoomForm>, read: Option<ReadView>, badges: HashMap<String, usize>, engine: Option<String>) -> String {
        render_all(rail, selected, pane, observer, form, read, badges, engine, vec![])
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_all(rail: Rail, selected: Option<&str>, pane: Pane, observer: Option<ObserverView>, form: Option<RoomForm>, read: Option<ReadView>, badges: HashMap<String, usize>, engine: Option<String>, stalled: Vec<StalledView>) -> String {
        render_all_o(rail, selected, pane, observer, form, read, badges, engine, stalled, false, None)
    }

    thread_local! {
        static TEST_REMOVE: std::cell::RefCell<Option<RemoveForm>> = const { std::cell::RefCell::new(None) };
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_all_o(rail: Rail, selected: Option<&str>, pane: Pane, observer: Option<ObserverView>, form: Option<RoomForm>, read: Option<ReadView>, badges: HashMap<String, usize>, engine: Option<String>, stalled: Vec<StalledView>, open: bool, briefing_msg: Option<String>) -> String {
        #[derive(Clone, Props, PartialEq)]
        struct W {
            rail: Rail,
            selected: Option<String>,
            pane: Pane,
            observer: Option<ObserverView>,
            form: Option<RoomForm>,
            read: Option<ReadView>,
            badges: HashMap<String, usize>,
            engine: Option<String>,
            stalled: Vec<StalledView>,
            open: bool,
            briefing_msg: Option<String>,
        }
        fn wrap(p: W) -> Element {
            rsx! { View { rail: p.rail, selected: p.selected, pane: p.pane, observer: p.observer, draft: String::new(), notice: None, engine: p.engine, boards: vec![], remove: TEST_REMOVE.with(|r| r.borrow().clone()), on_remove_open: |_| {}, on_remove_typed: |_| {}, on_remove_cancel: |_| {}, on_remove_confirm: |_| {}, on_continue: |_| {}, on_resume_members: |_| {}, on_adopt: |_| {}, on_draft: |_| {}, on_send: |_| {}, on_stop: |_| {}, members: vec![("m-chair".into(), "Chair".into()), ("m2".into(), "EM".into())], on_select: |_| {}, on_arm: |_| {}, on_pause: |_| {}, on_refresh: |_| {}, form: p.form, on_new_room: |_| {}, on_import: |_| {}, on_form: |_| {}, on_form_submit: |_| {}, on_form_cancel: |_| {}, read: p.read, badges: p.badges, on_reply: |_| {}, on_dismiss: |_| {}, on_mark_read: |_| {}, stalled: p.stalled, on_retry_task: |_| {}, on_ignore_task: |_| {}, on_release_card: |_| {}, release_msg: None, stalled_msg: None, on_request_briefing: |_| {}, briefing_msg: p.briefing_msg, open_transcript: p.open } }
        }
        let mut vd = VirtualDom::new_with_props(wrap, W { rail, selected: selected.map(Into::into), pane, observer, form, read, badges, engine, stalled, open, briefing_msg });
        vd.rebuild_in_place();
        dioxus_ssr::render(&vd)
    }

    fn groups() -> Vec<GroupSummary> {
        vec![
            GroupSummary { key: "hosted:a".into(), name: "Alpha".into(), source: GroupSource::Hosted, members: 2, omitted: None },
            GroupSummary { key: "mirror:id:z".into(), name: "Zed".into(), source: GroupSource::DesktopMirror, members: 3, omitted: Some(5) },
        ]
    }

    fn line(a: &str, user: bool, t: &str) -> Line {
        Line { id: format!("{a}1"), author: a.into(), is_user: user, text: t.into(), at: 3_600.0 * 14.0 + 60.0 * 5.0 }
    }

    fn obs(can_arm: bool) -> ObserverView {
        ObserverView {
            headline: "Not armed".into(),
            owner_note: "This app is the decision owner for this data directory.".into(),
            sends_note: "Automated sends are OFF — the app only reads and prepares; nothing is posted to the room.".into(),
            activity: "last check: nothing new to decide".into(),
            hold: Some("d11_disabled: refused".into()),
            target: Some("“ship it”".into()),
            outstanding: None,
            facts: vec![("Room position".into(), "seq 9".into())],
            attention: vec!["<b>x</b> hostile".into()],
            can_arm,
            can_pause: !can_arm,
            sends_on: !can_arm,
            board: None,
            link_marker: Some("Patch-Parliament-Link: {\"v\":1}".into()),
            tasks: vec!["t1 — running — <i>x</i>".into()],
            limit_hit: false,
            rounds_used: 0,
            rounds_cap: Some(20),
            continue_by: 10,
            adopt_ok: true,
            armed: true,
            native_pending: vec![],
            native_ignored: vec![],
            member_trouble: vec![],
            trouble_held: false,
            stuck_work: vec![],
            cards_running: 1,
            cards_total: 1,
            chair: None,
            mentioned: vec!["t_5ecd3019".into()],
        }
    }

    #[test]
    fn observer_panel_shows_sends_off_state_buttons_and_escapes_attention_text() {
        let h = render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(obs(true)));
        assert!(h.contains("Continuation observer") && h.contains("Automated sends are OFF"));
        assert!(h.contains("id=\"arm\"") && !h.contains("id=\"pause\""));
        assert!(h.contains("Check now") && h.contains("seq 9") && h.contains("Bound request"));
        assert!(h.contains("id=\"chair\"") && h.contains("value=\"m-chair\"") && h.contains("no Chair"));
        assert!(!h.contains("<b>x</b>") && h.contains("&#60;b&#62;x&#60;/b&#62; hostile"), "attention text must be escaped as text");
        let h = render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(obs(false)));
        assert!(h.contains("id=\"pause\"") && !h.contains("id=\"arm\""));
    }

    #[test]
    fn new_room_button_is_always_there_and_import_only_for_desktop_groups() {
        let hosted = render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, None);
        assert!(hosted.contains("id=\"new-room\"") && !hosted.contains("import-room"));
        let mirror = render_with(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Ready { lines: vec![], omitted: Some(5) }, None);
        assert!(mirror.contains("id=\"import-room\"") && mirror.contains("Import as hosted room"));
    }

    #[test]
    fn the_form_replaces_the_pane_lists_profiles_defaults_sends_off_and_escapes_text() {
        use crate::roomform::{MemberRow, RoomForm};
        use pp_hermes::groups::ProfileInfo;
        let mut f = RoomForm::blank(vec![ProfileInfo { name: "forge".into(), display_name: "Forge".into(), model: "qwen".into() }]);
        f.name = "<b>x</b>".into();
        f.members = vec![MemberRow { profile: "forge".into(), handle: "chair".into(), display: "Chair".into() }];
        f.notes = vec!["note <i>one</i>".into()];
        f.error = Some("Member 1: pick a profile.".into());
        let h = render_full(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![line("bob", false, "TRANSCRIPT")], omitted: None }, None, Some(f.clone()));
        assert!(h.contains("id=\"roomform\"") && !h.contains("TRANSCRIPT"), "form replaces the transcript");
        assert!(h.contains("forge — qwen") && h.contains("id=\"rf-create\"") && h.contains("id=\"rf-cancel\"") && h.contains("id=\"rf-add\""));
        assert!(h.contains("id=\"rf-error\"") && h.contains("pick a profile"));
        assert!(!h.contains("<b>x</b>") && !h.contains("<i>one</i>"), "user/room text is escaped");
        let input = |id: &str| { let at = h.find(&format!("id=\"{id}\"")).unwrap(); let from = h[..at].rfind("<input").unwrap(); h[from..at + h[at..].find('>').unwrap()].to_string() };
        assert!(h.contains("id=\"rf-allow\"") && !input("rf-allow").contains("checked"), "sending is unticked by default");
        assert!(input("rf-makeboard").contains("checked") && h.contains("id=\"rf-boardslug\"") && h.contains("value=\"parliament-room\""), "a board is offered by default");
        f.allow_sends = true;
        let on = render_full(Rail::Ready(groups()), Some("hosted:a"), Pane::Idle, None, Some(f));
        assert!(on.contains("checked"));
        let imp = RoomForm::from_mirror("Zed", &pp_contracts::MirrorRoom { name: Some("Zed".into()), room_id: None, members: vec![], log: vec![], omitted: None }, vec![]);
        let h = render_full(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Idle, None, Some(imp));
        assert!(h.contains("Import “Zed” as a hosted room") && h.contains("Chat history is not copied"));
    }

    // ── reading aids ──
    fn hline(seq: i64, who: &str, user: bool, text: &str, at: f64) -> Line {
        Line { id: format!("room:{seq}"), author: if user { "You".into() } else { format!("member:m-{who}") }, is_user: user, text: text.into(), at }
    }

    fn council() -> Vec<Line> {
        vec![
            hline(1, "", true, "build it", 1000.0),
            hline(2, "lead", false, "**GREEN — go ahead with the edit.**\n\nDetails follow.", 1010.0),
            hline(3, "scout", false, &format!("{} <script>alert(1)</script>", "long attestation text. ".repeat(60)), 1020.0),
            hline(4, "", true, "Patch Parliament continuation — automation; host attribution may be User(user).\nPending linked-work milestones (coalesced into this one root):\n- task t_5ecd3019 completed (event 6218)\n\nQuestion", 1030.0),
            hline(5, "lead", false, "@user, **yes or no: may the Executor edit <b>the file</b>?**", 1100.0),
            hline(6, "scout", false, "@user @lead — logged.", 1110.0),
        ]
    }

    fn rv(lines: &[Line], last_seen: i64) -> ReadView {
        crate::readview::build(lines, Some("m-lead"), "hosted:a", true, last_seen, 1300.0, &|_| false)
    }

    /// The full-transcript page.
    fn tpage(lines: Vec<Line>, read: ReadView, o: Option<ObserverView>) -> String {
        render_all_o(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines, omitted: None }, o, None, Some(read), [("hosted:a".to_string(), 2usize)].into(), None, vec![], true, None)
    }

    fn page(lines: Vec<Line>, read: ReadView, o: Option<ObserverView>) -> String {
        render_read(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines, omitted: None }, o, None, Some(read), [("hosted:a".to_string(), 2usize)].into())
    }

    #[test]
    fn the_inbox_shows_the_question_escaped_with_reply_only_when_sending_is_allowed() {
        let lines = council();
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false))); // sends on
        assert!(h.contains("id=\"needs-you\"") && h.contains("Needs you (1)") && h.contains("waiting 3 min"), "{h}");
        assert!(h.contains("yes or no: may the Executor edit") && !h.contains("<b>the file</b>"), "question text is escaped");
        assert!(h.contains("class=\"reply\"") && h.contains("class=\"dismiss\"") && h.contains("class=\"jump\""));
        assert!(h.contains("reminded 1×"));
        let off = page(lines.clone(), rv(&lines, 0), Some(obs(true))); // sends off
        assert!(off.contains("Needs you (1)") && !off.contains("class=\"reply\"") && off.contains("needs sending to be allowed"));
        assert!(off.contains("class=\"dismiss\""), "dismissing never needs send permission");
        let none = page(lines.clone(), crate::readview::build(&lines, Some("m-lead"), "hosted:a", true, 0, 1300.0, &|_| true), Some(obs(false)));
        assert!(!none.contains("id=\"needs-you\"") && !none.contains("Needs you ("), "dismissed asks leave the inbox");
    }

    #[test]
    fn an_explicit_ask_shows_options_as_one_click_replies() {
        let lines = vec![hline(1, "lead", false, "Ask-Owner: Ship Friday or wait? | Ship Friday / Wait", 1000.0)];
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(h.contains("class=\"opt\"") && h.contains("Ship Friday") && h.contains("marked as a question"));
    }

    #[test]
    fn the_status_strip_answers_whether_you_are_needed_and_lists_decisions() {
        let lines = council();
        let h = page(lines.clone(), rv(&lines, 0), None);
        assert!(h.contains("id=\"statusbar\"") && h.contains("Waiting for you — 1 open question"), "{h}");
        assert!(h.contains("latest verdict"));
        assert!(h.contains("v-green") && h.contains("go ahead with the edit."));
        let calm = crate::readview::build(&lines[..3], Some("m-lead"), "hosted:a", true, 0, 5000.0, &|_| false);
        let h2 = page(lines[..3].to_vec(), calm, None);
        assert!(h2.contains("Nothing needs you right now") && !h2.contains("id=\"needs-you\""));
    }

    #[test]
    fn long_messages_and_app_rounds_are_collapsed_and_nothing_hostile_leaks() {
        let lines = council();
        let h = tpage(lines.clone(), rv(&lines, 0), None);
        assert!(h.contains("class=\"body collapsedmsg\"") && h.contains("Show full message") && h.contains("words"));
        assert!(!h.contains("<script>alert(1)</script>"), "collapsed text is plain and the full text is never raw HTML");
        assert!(h.contains("App round · t_5ecd3019 completed") && h.contains("autoline"), "the app round is one line");
        assert!(!h.contains("Pending linked-work milestones"), "the round's full text stays hidden until expanded");
        assert!(h.contains("id=\"m-3\"") && h.contains("id=\"m-5\""), "every message has an anchor for jump-to");
        assert!(h.contains("asks you") && h.contains("tags you"));
    }

    #[test]
    fn a_stalled_turn_card_explains_it_and_offers_a_retry_only_where_sending_is_allowed() {
        let lines = council();
        let st = vec![crate::readview::stalled_view("retry", "dtask:abc", Some(&crate::readview::StalledDetail { member: "hermione".into(), reason: "member_unavailable".into(), round: 1, at: 1000.0 }))];
        let go = |sends_off: bool| render_all(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: lines.clone(), omitted: None }, Some(obs(sends_off)), None, Some(rv(&lines, 0)), HashMap::new(), None, st.clone());
        let on = go(false);
        assert!(on.contains("id=\"stalled\"") && on.contains("Hermes is holding this room") && on.contains("hermione&#39;s turn in round 2") || on.contains("hermione's turn in round 2"), "{on}");
        assert!(on.contains("id=\"ignore\"") && on.contains("Carry on without it"), "the working option is the primary one");
        assert!(on.contains("id=\"retry\"") && !on.contains("id=\"retry-yes\""), "retry asks first; nothing is confirmed by default");
        let off = go(true);
        assert!(off.contains("id=\"stalled\"") && !off.contains("id=\"retry\"") && off.contains("id=\"ignore\""), "ignoring is local, so it needs no send permission; retry does");
        let none = render_all(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: lines.clone(), omitted: None }, Some(obs(false)), None, Some(rv(&lines, 0)), HashMap::new(), None, vec![]);
        assert!(!none.contains("id=\"stalled\""));
    }

    #[test]
    fn the_engine_banner_shows_only_while_hermes_is_down() {
        assert!(!render_engine(None).contains("id=\"engine-banner\""));
        let h = render_engine(Some("Hermes engine stopped (exited (signal: 9)) — restarting, attempt 1…".into()));
        assert!(h.contains("id=\"engine-banner\"") && h.contains("restarting, attempt 1"));
    }

    #[test]
    fn timestamps_are_dd_mm_yyyy_hh_mm_with_the_full_offset_on_hover() {
        let t = fmt_time(1_792_617_335.0);
        let b = t.as_bytes();
        assert!(t.len() == 16 && b[2] == b'-' && b[5] == b'-' && b[10] == b' ' && b[13] == b':', "{t}");
        assert!(fmt_time_full(1_792_617_335.0).len() >= 22, "{}", fmt_time_full(1_792_617_335.0));
        assert_eq!(fmt_time(f64::MAX), "—", "out-of-range never panics");
    }

    #[test]
    fn the_transcript_is_newest_first_and_the_unread_line_sits_under_the_oldest_unread_message() {
        let lines = council();
        let h = tpage(lines.clone(), rv(&lines, 3), None);
        let pos = |id: &str| h.find(&format!("id=\"m-{id}\"")).unwrap_or_else(|| panic!("m-{id} missing"));
        assert!(pos("6") < pos("5") && pos("5") < pos("3") && pos("3") < pos("2") && pos("2") < pos("1"), "newest message first");
        let mark = h.find("id=\"newmark\"").unwrap();
        assert!(pos("5") < mark && mark < pos("3"), "marker is under the oldest unread (5) and above the already-read (3)");
        let plain = render(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![line("a", false, "FIRST"), line("b", false, "SECOND")], omitted: None });
        assert!(plain.find("SECOND").unwrap() < plain.find("FIRST").unwrap(), "the fallback list is newest-first too");
    }

    #[test]
    fn unread_marker_filters_and_rail_badge_render() {
        let lines = council();
        let h = tpage(lines.clone(), rv(&lines, 3), None);
        assert!(h.contains("id=\"newmark\"") && h.contains("New since you last looked (2 messages)"), "first unread council message is seq 5");
        let summary = page(lines.clone(), rv(&lines, 3), None);
        assert!(summary.contains("id=\"unread\"") && summary.contains("2 new") && summary.contains("id=\"mark-read\""));
        assert!(h.contains("id=\"filters\"") && h.contains(">Needs you<") && h.contains(">Chair<") && h.contains(">Cards<") && h.contains("hide:"));
        assert!(h.contains("class=\"badge\"") && h.contains("2 question(s) waiting for you"));
        let fresh = page(lines.clone(), rv(&lines, 0), None);
        assert!(!fresh.contains("id=\"newmark\""), "first visit: everything is new, so no marker line");
    }

    #[test]
    fn option_buttons_render_but_nothing_is_confirmed_or_sent_until_clicked() {
        let lines = vec![hline(1, "lead", false, "Ask-Owner: Ship Friday or wait? | Ship Friday / Wait", 1000.0)];
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(h.contains("class=\"opt\"") && !h.contains("id=\"confirm-box\"") && !h.contains("id=\"confirm-send\""));
    }

    #[test]
    fn the_sent_log_panel_lists_each_app_round_with_why_and_outcome() {
        let mut lines = council();
        lines.push(hline(7, "scout", false, "reply one two", 1190.0));
        let h = page(lines.clone(), rv(&lines, 0), None);
        // the council fixture has one app round at seq 4 followed by an ask, so it must be listed
        assert!(h.contains("id=\"sent-log\"") && h.contains("What the app sent (1 round)"), "{h}");
        assert!(h.contains("t_5ecd3019") || h.contains("The app asked the council to continue") || h.contains("told the council"));
        assert!(h.contains("repl"), "outcome text is shown");
        let none = page(lines[..3].to_vec(), crate::readview::build(&lines[..3], Some("m-lead"), "hosted:a", true, 0, 1300.0, &|_| false), None);
        assert!(!none.contains("id=\"sent-log\""), "no section when the app has sent nothing");
    }

    #[test]
    fn a_read_view_that_does_not_match_the_lines_falls_back_to_the_plain_transcript() {
        let lines = council();
        let mut r = rv(&lines, 0);
        r.rows.pop();
        let h = tpage(lines, r, None);
        assert!(h.contains("long attestation text.") && !h.contains("class=\"body collapsedmsg\""), "plain fallback (the CSS text itself mentions the class)");
    }

    #[test]
    fn adopt_box_and_mentioned_cards_render_only_when_allowed() {
        let mut o = obs(true);
        o.adopt_ok = true;
        o.mentioned = vec!["t_5ecd3019".into()];
        let h = render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(o.clone()));
        assert!(h.contains("id=\"adopt-id\"") && h.contains("id=\"adopt\"") && h.contains("Named in the room") && h.contains("t_5ecd3019") && h.contains("never edited"));
        o.adopt_ok = false;
        let h = render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(o));
        assert!(!h.contains("adopt-id") && !h.contains("Named in the room"));
    }

    #[test]
    fn continue_button_appears_only_when_the_limit_holds() {
        let mut o = obs(true);
        let h = render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(o.clone()));
        assert!(!h.contains("continue-rounds"));
        o.limit_hit = true;
        let h = render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(o));
        assert!(h.contains("id=\"continue-rounds\"") && h.contains("Continue +10 rounds"));
    }

    #[test]
    fn default_chair_follows_the_current_members_not_the_first_render() {
        assert_eq!(default_chair(&[]), "");
        let m = vec![("m-a".to_string(), "Scout".to_string()), ("m-c".to_string(), "Chair (forge)".to_string())];
        assert_eq!(default_chair(&m), "m-c");
        assert_eq!(default_chair(&[("m-a".into(), "Scout".into())]), "", "no chair-labelled member => none");
    }

    #[test]
    fn link_line_and_cards_render_and_card_text_is_escaped() {
        let h = render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(obs(true)));
        assert!(h.contains("id=\"board\"") && h.contains("no board"));
        assert!(h.contains("id=\"link-marker\"") && h.contains("Patch-Parliament-Link"));
        assert!(h.contains("t1 — running") && !h.contains("<i>x</i>"));
    }

    #[test]
    fn compose_and_stop_only_appear_when_sends_are_on() {
        let off = render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(obs(true)));
        assert!(!off.contains("id=\"compose\"") && !off.contains("id=\"stop\"") && !off.contains("id=\"send\""));
        assert!(off.contains("pp-app --allow-sends"));
        let on = render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(obs(false)));
        assert!(on.contains("id=\"compose\"") && on.contains("id=\"stop\"") && on.contains("Send as you"));
        assert!(on.contains("id=\"send\"") && on.contains("disabled"), "send is disabled with an empty draft");
        assert!(!on.contains("compose-off"));
    }

    #[test]
    fn no_observer_panel_for_mirror_groups() {
        let h = render(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Ready { lines: vec![], omitted: None });
        assert!(!h.contains("Continuation observer"));
    }

    #[test]
    fn rail_lists_groups_with_source_labels() {
        let h = render(Rail::Ready(groups()), None, Pane::Idle);
        assert!(h.contains("Alpha") && h.contains("Hosted · live · 2 members"));
        assert!(h.contains("Zed") && h.contains("Desktop · read-only · 3 members"));
        assert!(h.contains("Select a group."));
    }

    #[test]
    fn rail_failure_is_visible_not_blank() {
        let h = render(Rail::Failed("boom".into()), None, Pane::Idle);
        assert!(h.contains("Cannot reach Hermes: boom"));
    }

    #[test]
    fn mirror_pane_shows_readonly_banner_and_omitted() {
        let h = render(
            Rail::Ready(groups()),
            Some("mirror:id:z"),
            Pane::Ready { lines: vec![line("You", true, "hi **there**")], omitted: Some(5) },
        );
        assert!(h.contains("Read-only view of a Desktop bot group"));
        assert!(h.contains("At least 5 earlier messages"));
        assert!(h.contains("<strong>there</strong>"));
        assert!(h.contains(&fmt_time(3_600.0 * 14.0 + 300.0)) && !h.contains(" UTC\""), "device-local DD-MM-YYYY HH:MM, no UTC label");
        assert!(h.contains("class=\"msg user\""));
    }

    #[test]
    fn hosted_pane_has_no_readonly_banner() {
        let h = render(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![line("snape", false, "x")], omitted: None });
        assert!(!h.contains("Read-only view"));
        assert!(h.contains("class=\"item sel\""));
    }

    #[test]
    fn hostile_message_text_cannot_inject_markup() {
        let h = render(Rail::Ready(groups()), Some("hosted:a"),
            Pane::Ready { lines: vec![line("evil", false, "<script>alert(1)</script><img src=x onerror=1>")], omitted: None });
        assert!(!h.contains("<script>") && !h.contains("<img"));
    }

    #[test]
    fn empty_transcript_says_so() {
        let h = render(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None });
        assert!(h.contains("No messages."));
    }

    fn brief_lines() -> Vec<Line> {
        let mut v = council();
        let n = v.len() as i64;
        let mk = |k: i64, who: &str, t: &str| Line { id: format!("room:{}", n + k), author: format!("member:m-{who}"), is_user: false, text: t.into(), at: 3_600.0 * 14.0 + 600.0 + k as f64 };
        v.push(mk(1, "lead", "Briefing: The shipping plan is chosen and the first part is being built.\n- Done: Plan approved\n- Now: Building part one\n- Next: Test it\n- Blocked: nothing"));
        v
    }

    #[test]
    fn the_main_page_is_the_summary_and_the_full_chat_is_behind_one_button() {
        let lines = brief_lines();
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(h.contains("id=\"briefing\"") && h.contains("Where things stand"));
        assert!(h.contains("The shipping plan is chosen") && h.contains("id=\"briefing-points\"") && h.contains("Building part one"));
        assert!(h.contains("id=\"briefing-meta\"") && h.contains("The Chair&#39;s summary") || h.contains("The Chair's summary"));
        assert!(h.contains("id=\"open-transcript\"") && h.contains("Full transcript (7 messages)"), "{}", h.find("open-transcript").map(|i| h[i..i + 200].to_string()).unwrap_or_default());
        assert!(!h.contains("class=\"log\"") && !h.contains("id=\"m-1\"") && !h.contains("id=\"filters\""), "no chat on the main page");
        assert!(h.contains("id=\"needs-you\"") && h.contains("id=\"statusbar\""), "what needs you stays on the main page");
        let t = tpage(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(t.contains("id=\"back-briefing\"") && t.contains("class=\"log\"") && t.contains("id=\"m-1\""));
        assert!(!t.contains("id=\"briefing\"") && !t.contains("id=\"observer\""), "the transcript page is only the chat");
    }

    #[test]
    fn without_a_chair_briefing_the_page_says_so_and_shows_what_the_app_knows() {
        let lines = council();
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(h.contains("id=\"briefing-none\"") && h.contains("has not written a summary yet") && h.contains("id=\"briefing-rules\""));
        assert!(h.contains("The Chair&#39;s latest decision") || h.contains("The Chair's latest decision"));
        assert!(!h.contains("id=\"briefing-stale\"") && !h.contains("id=\"briefing-older\""));
    }

    #[test]
    fn asking_the_chair_needs_sending_allowed_a_known_chair_and_no_held_room() {
        let lines = brief_lines();
        let go = |o: Option<ObserverView>, st: Vec<StalledView>| render_all(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: lines.clone(), omitted: None }, o, None, Some(rv(&lines, 0)), HashMap::new(), None, st);
        let on = go(Some(obs(false)), vec![]);
        assert!(on.contains("id=\"briefing-ask\"") && !on.contains("id=\"briefing-yes\""), "asks first; nothing is sent by default");
        let off = go(Some(obs(true)), vec![]); // sends off
        assert!(!off.contains("id=\"briefing-ask\"") && off.contains("id=\"briefing-why\"") && off.contains("Sending is not allowed"));
        let held = go(Some(obs(false)), vec![crate::readview::stalled_view("retry", "dtask:x", None)]);
        assert!(!held.contains("id=\"briefing-ask\"") && held.contains("holding this room"));
        let mirror = render_all(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Ready { lines: lines.clone(), omitted: None }, Some(obs(false)), None, Some(crate::readview::build(&lines_to_mirror(&lines), None, "mirror:id:z", false, 0, 9e9, &|_| false)), HashMap::new(), None, vec![]);
        assert!(!mirror.contains("id=\"briefing-ask\"") && mirror.contains("read-only view of a Desktop group"));
    }

    fn lines_to_mirror(l: &[Line]) -> Vec<Line> {
        l.to_vec()
    }

    #[test]
    fn an_outstanding_request_shows_waiting_and_the_result_message_sits_inside_the_card() {
        let mut lines = council();
        let n = lines.len() as i64;
        lines.push(Line { id: format!("room:{}", n + 1), author: "You".into(), is_user: true, text: format!("{} - sent\n@lead please", pp_core::root::BRIEFING_REQUEST_HEADER), at: 3_600.0 * 14.0 + 700.0 });
        let h = render_all_o(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: lines.clone(), omitted: None }, Some(obs(false)), None, Some(rv(&lines, 0)), HashMap::new(), None, vec![], false, Some("Asked the Chair.".into()));
        assert!(h.contains("id=\"briefing-waiting\"") || h.contains("id=\"briefing-overdue\""), "an unanswered request is visible");
        assert!(!h.contains("id=\"briefing-ask\""), "no second request while one is outstanding");
        let card = &h[h.find("id=\"briefing\"").unwrap()..];
        assert!(card.contains("id=\"briefing-msg\"") && card.contains("Asked the Chair."));
    }

    #[test]
    fn a_hostile_briefing_is_shown_as_plain_text() {
        let mut lines = council();
        let n = lines.len() as i64;
        lines.push(Line { id: format!("room:{}", n + 1), author: "member:m-lead".into(), is_user: false, text: "Briefing: <script>alert(1)</script> [x](javascript:alert(1))\n- Now: <img src=x onerror=alert(1)>".into(), at: 3_600.0 * 14.0 + 800.0 });
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(!h.contains("<script>alert") && !h.contains("<img src=x"), "raw markup never reaches the page");
    }

    #[test]
    fn failing_members_are_listed_with_cause_and_advice_and_resume_shows_only_while_the_rounds_are_held() {
        use pp_daemon::service::MemberTroubleStatus;
        let lines = council();
        let m = |persistent: bool| MemberTroubleStatus { member: "wizengamot-mcgonagall".into(), cause: if persistent { "out of credits or quota".into() } else { "blocked by the provider's content filter".into() }, advice: "Switch this member's profile to a model that has quota.".into(), persistent, failures: 3, since_at: 1_792_779_000.0, last_error: "HTTP 402: <b>spending-limit</b>".into() };
        // healthy: no card at all
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(!h.contains("id=\"member-trouble\""));
        // held: names the member, cause, advice, the escaped provider text and the Resume button
        let mut o = obs(false);
        o.member_trouble = vec![m(true)];
        o.trouble_held = true;
        let h = page(lines.clone(), rv(&lines, 0), Some(o));
        assert!(h.contains("id=\"member-trouble\"") && h.contains("wizengamot-mcgonagall") && h.contains("out of credits or quota") && h.contains("3 turns failed in a row"));
        assert!(h.contains("has quota") && h.contains("id=\"trouble-held\"") && h.contains("id=\"trouble-resume\""));
        assert!(!h.contains("<b>spending-limit</b>"), "provider text is not rendered as html: {}", h.find("spending-limit").map(|i| h[i.saturating_sub(30)..i + 30].to_string()).unwrap_or_default());
        // an intermittent cause is listed but never holds, so there is no Resume button
        let mut o = obs(false);
        o.member_trouble = vec![m(false)];
        let h = page(lines.clone(), rv(&lines, 0), Some(o));
        assert!(h.contains("id=\"member-trouble\"") && !h.contains("id=\"trouble-resume\"") && !h.contains("id=\"trouble-held\""));
    }

    #[test]
    fn a_stuck_linked_card_is_listed_with_hermes_words_and_a_carry_on_button_and_a_released_card_offers_to_wait_again() {
        use pp_daemon::service::StuckWorkStatus;
        let lines = council();
        let card = |released: bool| StuckWorkStatus { task_id: "t_10824a04".into(), title: "Produce the <b>packet</b>".into(), assignee: "atelier".into(), status: "ready".into(), age: "17.6h".into(), reason: "Ready for 17.6h with no worker".into(), source: "hermes".into(), released };
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(!h.contains("id=\"stuck-work\""), "no card when nothing is stuck");
        let mut o = obs(false);
        o.stuck_work = vec![card(false)];
        let h = page(lines.clone(), rv(&lines, 0), Some(o));
        assert!(h.contains("id=\"stuck-work\"") && h.contains("t_10824a04") && h.contains("atelier") && h.contains("17.6h") && h.contains("Ready for 17.6h with no worker"), "{h}");
        assert!(h.contains("id=\"stuck-release-t_10824a04\"") && h.contains("Carry on without it") && !h.contains("id=\"stuck-wait-t_10824a04\""));
        assert!(!h.contains("<b>packet</b>"), "card titles are text, never html");
        let mut o = obs(false);
        o.stuck_work = vec![card(true)];
        let h = page(lines.clone(), rv(&lines, 0), Some(o));
        assert!(h.contains("id=\"stuck-wait-t_10824a04\"") && h.contains("Carrying on without it") && !h.contains("id=\"stuck-release-t_10824a04\""));
    }

    #[test]
    fn a_needs_you_line_in_the_chairs_briefing_becomes_a_labelled_question_and_the_round_count_is_shown() {
        let mut lines = council();
        let n = lines.len() as i64;
        // clear council()'s own open question by ending with a human message, then the Chair's briefing
        lines.push(Line { id: format!("room:{}", n + 1), author: "You".into(), is_user: true, text: "ok".into(), at: 3_600.0 * 14.0 + 650.0 });
        lines.push(Line { id: format!("room:{}", n + 2), author: "member:m-lead".into(), is_user: false, text: "Briefing: design is ready\n- Now: waiting\n- Needs you: Approve the visual design?".into(), at: 3_600.0 * 14.0 + 700.0 });
        let mut o = obs(false);
        o.rounds_used = 40;
        o.rounds_cap = Some(40);
        let h = page(lines.clone(), rv(&lines, 0), Some(o));
        assert!(h.contains("id=\"needs-you\"") && h.contains("Approve the visual design?") && h.contains("id=\"from-briefing\""));
        assert!(h.contains("id=\"rounds-line\"") && h.contains("40 of 40 used") && h.contains("id=\"rounds-continue\""));
        // answering in the room clears it
        lines.push(Line { id: format!("room:{}", n + 3), author: "You".into(), is_user: true, text: "approved".into(), at: 3_600.0 * 14.0 + 800.0 });
        let h2 = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(!h2.contains("id=\"from-briefing\""), "a later message from you answers it");
    }

    #[test]
    fn removing_a_room_is_offered_for_hosted_rooms_only_and_needs_the_typed_name() {
        let lines = council();
        let hosted = |remove: Option<RemoveForm>| {
            TEST_REMOVE.with(|r| *r.borrow_mut() = remove);
            let h = render_all_o(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: lines.clone(), omitted: None }, Some(obs(false)), None, Some(rv(&lines, 0)), HashMap::new(), None, vec![], false, None);
            TEST_REMOVE.with(|r| *r.borrow_mut() = None);
            h
        };
        let h = hosted(None);
        assert!(h.contains("id=\"remove-room\"") && !h.contains("id=\"remove-box\""), "a quiet link, no confirmation yet");
        let mut f = RemoveForm { room_id: "pp-a-1".into(), name: "Alpha <b>".into(), members: 6, messages: 40, armed: true, cards_running: 1, sends_on: true, typed: String::new(), busy: false, error: None };
        let h = hosted(Some(f.clone()));
        assert!(h.contains("id=\"remove-box\"") && h.contains("6 members") && h.contains("cannot be undone") && h.contains("currently armed") && h.contains("1 linked card is still running"));
        assert!(h.contains("id=\"remove-confirm\"") && h.contains("disabled"), "disabled until the name is typed");
        assert!(!h.contains("Alpha <b>"), "the room name is escaped");
        f.typed = "Alpha <b>".into();
        let h = hosted(Some(f.clone()));
        let at = h.find("id=\"remove-confirm\"").unwrap();
        let tag_start = h[..at].rfind("<button").unwrap();
        let tag = &h[tag_start..at + h[at..].find('>').unwrap()];
        assert!(!tag.contains("disabled"), "enabled once typed: {tag}");
        f.error = Some("Could not remove the room: Hermes refused".into());
        assert!(hosted(Some(f)).contains("id=\"remove-error\""));
        // a read-only Desktop mirror never offers it
        let h = render_all_o(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Ready { lines: lines.clone(), omitted: Some(5) }, None, None, None, HashMap::new(), None, vec![], false, None);
        assert!(!h.contains("remove-room"));
    }
}

#[cfg(test)]
mod dump {
    use super::tests::render;
    use super::*;

    /// PP_DUMP_HTML=/path/file.html cargo test -p pp-app dump_demo -- --ignored  (visual check only)
    #[test]
    #[ignore]
    fn dump_demo() {
        let Ok(path) = std::env::var("PP_DUMP_HTML") else { return };
        let g = vec![
            GroupSummary { key: "hosted:a".into(), name: "Alpha council".into(), source: GroupSource::Hosted, members: 4, omitted: None },
            GroupSummary { key: "mirror:z".into(), name: "Desktop room".into(), source: GroupSource::DesktopMirror, members: 3, omitted: Some(42) },
        ];
        let l = |a: &str, u: bool, t: &str, m: f64| Line { id: a.into(), author: a.into(), is_user: u, text: t.into(), at: 1.7e9 + m };
        let lines = vec![
            l("You", true, "Please review the **plan** and list risks.", 0.0),
            l("snape", false, "Three risks:\n\n1. token handling\n2. `orphan` processes\n3. [docs](https://example.com)\n\n```rust\nfn main() {}\n```", 90.0),
            l("evil", false, "<script>alert(1)</script> [x](javascript:alert(1))", 120.0),
        ];
        std::fs::write(path, render(Rail::Ready(g), Some("mirror:z"), Pane::Ready { lines, omitted: Some(42) })).unwrap();
    }

}

#[cfg(test)]
mod perf {
    use super::tests::render;
    use super::*;

    /// Spike S3: a 2,000-message markdown transcript must build its full VDOM→HTML quickly even in a debug build.
    #[test]
    fn two_thousand_message_transcript_renders_fast() {
        let lines: Vec<Line> = (0..2000)
            .map(|i| Line {
                id: format!("m{i}"),
                author: if i % 3 == 0 { "You".into() } else { format!("member{}", i % 5) },
                is_user: i % 3 == 0,
                text: format!("## Msg {i}\n\nSome **bold** text with `code` and a [link](https://example.com/{i}).\n\n- a\n- b\n\n```rust\nfn f() {{ {i} }}\n```"),
                at: 1.7e9 + i as f64,
            })
            .collect();
        let t = std::time::Instant::now();
        let h = render(Rail::Ready(vec![]), Some("hosted:a"), Pane::Ready { lines, omitted: None });
        let dt = t.elapsed();
        eprintln!("2000 msgs -> {} KiB html in {:?}", h.len() / 1024, dt);
        assert!(h.matches("class=\"msg").count() == 2000);
        assert!(dt < std::time::Duration::from_secs(3), "too slow: {dt:?}");
    }

}
