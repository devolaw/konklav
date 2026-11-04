use crate::markdown;
use crate::observer_view::{Disarm, ObserverView};
use crate::phase::{self, PaneKind, Phase, PhaseIn};
use crate::readview::{ask_state, option_reply_text, rule_briefing, AskState, ReadView, StalledView};
use crate::roomform::{self, FormEvent, RoomForm, Source};
use crate::roomremove::RemoveForm;
use dioxus::prelude::*;
use pp_contracts::{GroupSummary, Line};
use std::collections::HashMap;

/// Courier Prime subset (OFL, base64) + the Nous Alt stylesheet. See design/nous-alt/DESIGN.md.
pub const CSS: &str = concat!(include_str!("../assets/fonts.css"), include_str!("../assets/app.css"));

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

/// The three pages of a room. The room page is the summary; the others are one tap away.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    Room,
    Transcript,
    Observer,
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
    /// The app's last result message (sent, refused, created, removed …). Stays until dismissed or another room is opened.
    pub notice: Option<String>,
    /// Set while the Hermes engine is down / reconnecting / restarting.
    pub engine: Option<String>,
    pub on_draft: EventHandler<String>,
    pub on_send: EventHandler<String>,
    pub on_stop: EventHandler<()>,
    pub on_select: EventHandler<String>,
    /// Phone layout: back from a room to the room list.
    pub on_back: EventHandler<()>,
    pub on_dismiss_notice: EventHandler<()>,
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
    /// Open form (new room / import); replaces the room pane while open.
    pub form: Option<RoomForm>,
    pub on_new_room: EventHandler<()>,
    pub on_import: EventHandler<()>,
    pub on_form: EventHandler<FormEvent>,
    pub on_form_submit: EventHandler<()>,
    pub on_form_cancel: EventHandler<()>,
    /// Reading aids for the selected room (None until the transcript is loaded).
    pub read: Option<ReadView>,
    /// Group key -> open questions waiting for the owner (room list highlight).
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
    /// Open this page first (tests and deep links).
    #[props(default)]
    pub open_page: Page,
    /// The Kanban board created with this room (pre-selected in the Arm picker).
    #[props(default)]
    pub default_board: String,
}

fn plural(n: usize, w: &str) -> String {
    format!("{n} {w}{}", if n == 1 { "" } else { "s" })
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

/// First member whose label says "chair" (explicit pick always wins; empty = no Chair).
pub fn default_chair(members: &[(String, String)]) -> String {
    members.iter().find(|(_, l)| l.to_lowercase().contains("chair")).map(|(id, _)| id.clone()).unwrap_or_default()
}

// ───────────────────────────── blocks on the room page ─────────────────────────────

#[component]
fn NoticeBar(notice: Option<String>, on_dismiss: EventHandler<()>) -> Element {
    rsx! {
        if let Some(n) = notice {
            // keyed by its text: a new message is a new node, so it arrives (flash + drop) instead of changing silently
            for k in [n.clone()] {
                div { key: "{k}", class: "noticebar", id: "notice", role: "status",
                    span { "{n}" }
                    button { class: "linkbtn", id: "notice-dismiss", onclick: move |_| on_dismiss.call(()), "Dismiss" }
                }
            }
        }
    }
}

#[component]
fn MemberTroubleCard(trouble: Vec<pp_daemon::service::MemberTroubleStatus>, held: bool, on_resume: EventHandler<()>) -> Element {
    rsx! {
        if !trouble.is_empty() {
            section { class: "alert dash", id: "member-trouble",
                div { class: "lbl", "Members having trouble" }
                if held {
                    p { id: "trouble-held", "The app has stopped starting new rounds, because another round would only fail again for the same reason. Discussion in the room is not affected." }
                }
                for m in trouble.clone() {
                    div { class: "sitem", key: "{m.member}", id: "trouble-{m.member}",
                        h3 { "{m.member} — {m.cause}" }
                        div { class: "mut small",
                            "{m.failures} turn{plural_s(m.failures)} failed in a row"
                            if m.since_at > 0.0 { " · since {fmt_time_full(m.since_at)}" }
                        }
                        p { class: "advice", "{m.advice}" }
                        if !m.last_error.is_empty() { div { class: "mut small mono", title: "As reported by Hermes", "“{m.last_error}”" } }
                    }
                }
                if held {
                    div { class: "btns",
                        button { class: "btn pri", id: "trouble-resume", title: "Sends nothing by itself: the next round goes out when something is due, and one more failure holds it again", onclick: move |_| on_resume.call(()), "Resume rounds — I have fixed it" }
                    }
                }
            }
        }
    }
}

fn plural_s(n: u32) -> &'static str {
    if n == 1 { "" } else { "s" }
}

#[component]
fn StuckWorkCard(stuck: Vec<pp_daemon::service::StuckWorkStatus>, msg: Option<String>, on_release: EventHandler<(String, bool)>) -> Element {
    rsx! {
        if !stuck.is_empty() {
            section { class: "alert dash", id: "stuck-work",
                div { class: "lbl", "Work the room is waiting on is stuck" }
                p { "Nobody is making these cards progress, so waiting for them would hold the room indefinitely. The app has told the council once so the Execution Manager can unblock them. You can also carry on without a card; nothing is changed on the board." }
                for s in stuck.clone() {
                    div { class: "sitem", key: "{s.task_id}", id: "stuck-{s.task_id}",
                        b { class: "mono", "{s.task_id}" }
                        " — {s.title}"
                        div { class: "mut small", "{s.assignee} · {s.status} · {s.age}" }
                        div { class: "mut small", title: if s.source == "hermes" { "Hermes' own board diagnostic" } else { "The app's own finding: no board activity for a long time" }, "{s.reason}" }
                        div { class: "btns",
                            if s.released {
                                span { class: "mut", id: "stuck-released-{s.task_id}", "Carrying on without it." }
                                button { class: "linkbtn", id: "stuck-wait-{s.task_id}", onclick: { let t = s.task_id.clone(); move |_| on_release.call((t.clone(), false)) }, "Wait for it again" }
                            } else {
                                button { class: "btn pri", id: "stuck-release-{s.task_id}", title: "The room stops waiting for this card. The card is not touched; if it ever finishes, its result still reaches the council.", onclick: { let t = s.task_id.clone(); move |_| on_release.call((t.clone(), true)) }, "Carry on without it" }
                            }
                        }
                    }
                }
                if let Some(m) = msg { div { class: "inl", id: "stuck-msg", "{m}" } }
            }
        }
    }
}

#[component]
fn StalledCard(stalled: Vec<StalledView>, ignored: Vec<String>, sends_on: bool, msg: Option<String>, on_retry: EventHandler<String>, on_ignore: EventHandler<(String, bool)>) -> Element {
    let mut confirm = use_signal(|| None::<String>);
    rsx! {
        if !stalled.is_empty() {
            section { class: "alert", id: "stalled",
                div { class: "lbl", "Hermes is holding this room" }
                for s in stalled.clone() {
                    div { class: "sitem", key: "{s.task_id}", id: "stalled-{s.task_id}",
                        h3 { "{s.text}" }
                        if s.at > 0.0 { div { class: "mut small", "since {fmt_time(s.at)}" } }
                        if s.can_retry {
                            p { "The app stops waiting for this turn and sends the council its next round. Nothing is changed in Hermes; the turn stays listed there and you can hold for it again." }
                            if sends_on && confirm.read().as_deref() == Some(s.task_id.as_str()) {
                                div { class: "confirm", id: "retry-confirm",
                                    div { class: "mut", "Hermes will run that turn again from its original prompt, so the member answers what was said back then. Hermes only lets the process that runs this room's turns do that, so it may be refused. Continue?" }
                                    div { class: "btns",
                                        button { class: "btn pri", id: "retry-yes", onclick: { let t = s.task_id.clone(); move |_| { confirm.set(None); on_retry.call(t.clone()); } }, "Ask Hermes to retry" }
                                        button { class: "linkbtn", id: "retry-no", onclick: move |_| confirm.set(None), "Cancel" }
                                    }
                                }
                            }
                            div { class: "btns",
                                button { class: "btn pri", id: "ignore", title: "The app stops waiting for this turn and goes on with the council. Nothing changes in Hermes.", onclick: { let t = s.task_id.clone(); move |_| on_ignore.call((t.clone(), true)) }, "Carry on without it" }
                                if sends_on && confirm.read().is_none() {
                                    button { class: "linkbtn", id: "retry", onclick: { let t = s.task_id.clone(); move |_| confirm.set(Some(t.clone())) }, "Or ask Hermes to retry it…" }
                                }
                            }
                        } else {
                            p { "Decide it in Hermes Desktop; the app keeps waiting for it." }
                        }
                    }
                }
            }
        }
        if (!stalled.is_empty() || !ignored.is_empty()) && msg.is_some() {
            div { class: "inl", id: "stalled-msg", "{msg.clone().unwrap_or_default()}" }
        }
        if !ignored.is_empty() {
            div { class: "mut", id: "ignored-note",
                "Carrying on without {plural(ignored.len(), \"stalled turn\")} that Hermes still lists. "
                button { class: "linkbtn", id: "unignore", onclick: { let t = ignored[0].clone(); move |_| on_ignore.call((t.clone(), false)) }, "Hold for it again" }
            }
        }
    }
}

#[component]
fn NeedsYou(read: ReadView, can_reply: bool, on_reply: EventHandler<String>, on_send: EventHandler<String>, on_dismiss: EventHandler<i64>, on_jump: EventHandler<i64>) -> Element {
    // (ask seq, the exact text that would be posted) — nothing is sent until the owner confirms
    let mut confirm = use_signal(|| None::<(i64, String)>);
    rsx! {
        if !read.asks.is_empty() {
            section { class: "block hot", id: "needs-you",
                div { class: "lbl", "Needs you ({read.asks.len()})" }
                for a in read.asks.clone() {
                    div { class: "ask", key: "{a.seq}", id: "ask-{a.seq}",
                        div { class: "who", "{a.asker}" span { class: "mut", " asked · waiting {a.waiting}" } }
                        div { class: "q", "{a.question}" }
                        div { class: "chips",
                            if a.reminders > 0 { span { class: "chip", "reminded {a.reminders}×" } }
                            if a.explicit { span { class: "chip", "marked as a question" } }
                            if a.from_briefing { span { class: "chip", id: "from-briefing", title: "The Chair's summary says only you can decide this. It is the Chair's claim; answering in the room or Dismiss clears it.", "from the Chair's summary" } }
                        }
                        if let Some((cs, text)) = confirm.read().clone().filter(|(s, _)| *s == a.seq) {
                            div { class: "confirm", id: "confirm-box",
                                div { class: "mut", "This will be posted to the room as you:" }
                                div { class: "t", id: "confirm-text", "{text}" }
                                div { class: "btns",
                                    button { class: "btn pri", id: "confirm-send", onclick: { let t = text.clone(); move |_| { confirm.set(None); on_send.call(t.clone()); } }, "Send" }
                                    button { class: "btn", id: "confirm-edit", onclick: { let t = text.clone(); move |_| { confirm.set(None); on_reply.call(t.clone()); } }, "Edit first" }
                                    button { class: "linkbtn", id: "confirm-cancel", onclick: move |_| { let _ = cs; confirm.set(None) }, "Cancel" }
                                }
                            }
                        }
                        div { class: "btns",
                            if can_reply {
                                for o in a.options.clone() {
                                    button { class: "btn pri opt", key: "{o}", onclick: { let (o, who, q, seq) = (o.clone(), a.asker.clone(), a.question.clone(), a.seq); move |_| confirm.set(Some((seq, option_reply_text(&who, &q, &o)))) }, "{o}" }
                                }
                                button { class: "btn reply", onclick: { let who = a.asker.clone(); move |_| on_reply.call(format!("Re {who}: ")) }, "Reply" }
                            }
                            button { class: "btn dismiss", onclick: { let s = a.seq; move |_| on_dismiss.call(s) }, "Dismiss" }
                        }
                        div { button { class: "linkbtn jump", onclick: { let s = a.seq; move |_| on_jump.call(s) }, "Show message" } }
                    }
                }
                if !can_reply {
                    p { class: "small", style: "margin:18px 0 0;opacity:.8", "Answering from here needs sending to be allowed for this room (pp-app --allow-sends <room_id>), or answer in the Desktop app." }
                }
            }
        }
        if read.mentions > 0 {
            div { class: "line", id: "tagged", "Also tagged you {read.mentions}× without a question." }
        }
    }
}

#[component]
fn BriefingPanel(read: ReadView, observer: Option<ObserverView>, held: bool, msg: Option<String>, on_ask: EventHandler<String>, on_jump: EventHandler<i64>) -> Element {
    let mut confirm = use_signal(|| false);
    let now = now_secs();
    let state = ask_state(&read, now);
    let sends_on = observer.as_ref().is_some_and(|o| o.sends_on);
    let chair = read.chair.clone();
    let can_ask = read.hosted && sends_on && chair.is_some() && !held && state == AskState::Idle;
    // only reasons the owner can act on get a line; "posting is off" is already said by the tag on the page
    let why_not = if state != AskState::Idle || !read.hosted || !sends_on || can_ask {
        None
    } else if chair.is_none() {
        Some("No Chair is known for this room yet (arm the room with a Chair first).")
    } else {
        Some("Hermes is holding this room on a stalled turn; the Chair cannot answer until that is dealt with.")
    };
    let rules = if read.briefing.is_none() { rule_briefing(&read, observer.as_ref()) } else { vec![] };
    rsx! {
        section { id: "briefing",
            div { class: "lbl", "Where things stand" }
            if let Some(b) = read.briefing.clone() {
                if !b.summary.is_empty() { p { class: "sum", id: "briefing-summary", "{b.summary}" } }
                if !b.points.is_empty() {
                    ul { class: "pts", id: "briefing-points",
                        for (i, (label, text)) in b.points.clone().into_iter().enumerate() {
                            li { key: "{i}",
                                if !label.is_empty() { span { class: "k", "{label}" } }
                                "{text}"
                            }
                        }
                    }
                }
                div { class: "meta", id: "briefing-meta",
                    "The Chair's summary, written {b.when} ago ({fmt_time(b.at)}) · {b.since_messages} council message(s) since. "
                    if b.stale { span { class: "chip dash", id: "briefing-stale", "may be out of date" } }
                    " "
                    button { class: "linkbtn", onclick: { let s = b.seq; move |_| on_jump.call(s) }, "Show message" }
                }
                if !read.briefings_older.is_empty() {
                    details { class: "disc", id: "briefing-older",
                        summary { "Earlier summaries · {read.briefings_older.len()}" }
                        div { class: "rows",
                            for o in read.briefings_older.clone() {
                                div { class: "drow", key: "{o.seq}",
                                    div { class: "mut small", "{fmt_time(o.at)} · {o.when} ago" }
                                    if !o.summary.is_empty() { div { "{o.summary}" } }
                                    for (label, text) in o.points.clone() { div { class: "mut small", if !label.is_empty() { "{label}: " } "{text}" } }
                                }
                            }
                        }
                    }
                }
            } else {
                p { class: "mut", id: "briefing-none", "The Chair has not written a summary yet. What the app can tell you from what it sees:" }
                ul { class: "pts", id: "briefing-rules",
                    for (i, t) in rules.into_iter().enumerate() { li { key: "{i}", "{t}" } }
                }
            }
            match state {
                AskState::Waiting { at, secs } => rsx! { div { class: "note", id: "briefing-waiting", "Asked the Chair at {fmt_time(at)} ({mins(secs)} ago) — waiting for the answer…" } },
                AskState::Overdue { at, secs } => rsx! { div { class: "note", id: "briefing-overdue", "Asked the Chair at {fmt_time(at)}; still no answer after {mins(secs)}. The Chair may be busy, or Hermes may be holding the room." } },
                AskState::Idle => rsx! {},
            }
            if let Some(m) = msg { div { class: "inl", id: "briefing-msg", "{m}" } }
            if can_ask {
                div { style: "margin-top:18px",
                    if *confirm.read() {
                        div { class: "confirm", id: "briefing-confirm",
                            div { class: "mut", "This posts one short message in the room, addressed to the Chair only. It does not count as a round and does not restart the council." }
                            div { class: "btns",
                                button { class: "btn pri", id: "briefing-yes", onclick: { let c = chair.clone().unwrap_or_default(); move |_| { confirm.set(false); on_ask.call(c.clone()); } }, "Send the request" }
                                button { class: "linkbtn", id: "briefing-no", onclick: move |_| confirm.set(false), "Cancel" }
                            }
                        }
                    } else {
                        button { class: "linkbtn", id: "briefing-ask", onclick: move |_| confirm.set(true), "Ask the Chair for an update…" }
                    }
                }
            } else if let Some(w) = why_not {
                p { class: "mut small", id: "briefing-why", "{w}" }
            }
        }
    }
}

// ───────────────────────────── forms and sheets ─────────────────────────────

#[component]
fn RoomFormView(form: RoomForm, notice: Option<String>, on_dismiss_notice: EventHandler<()>, on_form: EventHandler<FormEvent>, on_submit: EventHandler<()>, on_cancel: EventHandler<()>) -> Element {
    let imp = matches!(form.source, Source::Import(_));
    let title = match &form.source {
        Source::New => "New room".to_string(),
        Source::Import(n) => format!("Import “{n}” as a hosted room"),
    };
    let problems = roomform::problems(&form);
    rsx! {
        div { class: "top", button { class: "back mobile", onclick: move |_| on_cancel.call(()), "← Cancel" } }
        div { class: "scroll",
            div { class: "wrap form", id: "roomform",
                NoticeBar { notice, on_dismiss: on_dismiss_notice }
                button { class: "back desk", style: "padding-left:0;margin-bottom:10px", id: "rf-cancel", onclick: move |_| on_cancel.call(()), "← Cancel" }
                span { class: "tag", if imp { "Import" } else { "New room" } }
                h1 { class: "form-h", "{title}" }
                for n in form.notes.clone() { div { class: "note", style: "margin:0 0 18px", "{n}" } }
                div { class: "field",
                    span { class: "k", "Name" }
                    input { id: "rf-name", r#type: "text", value: "{form.name}", placeholder: "What is this council for?", oninput: move |e| on_form.call(FormEvent::Name(e.value())) }
                }
                div { class: "lbl", style: "margin-top:30px", "Members" }
                for (i, m) in form.members.clone().into_iter().enumerate() {
                    div { class: "mem rf-member", key: "{i}",
                        div { class: "field",
                            select { class: "rf-profile", value: "{m.profile}", "aria-label": "Profile for member {i + 1}", onchange: move |e| on_form.call(FormEvent::Profile(i, e.value())),
                                option { value: "", selected: m.profile.is_empty(), "Choose a profile" }
                                for p in form.profiles.clone() {
                                    option { value: "{p.name}", selected: m.profile == p.name, "{p.name} — {p.model}" }
                                }
                            }
                        }
                        div { class: "row2",
                            input { class: "rf-handle", r#type: "text", placeholder: "@handle", "aria-label": "Handle", value: "{m.handle}", oninput: move |e| on_form.call(FormEvent::Handle(i, e.value())) }
                            input { class: "rf-display", r#type: "text", placeholder: "Display name", "aria-label": "Display name", value: "{m.display}", oninput: move |e| on_form.call(FormEvent::Display(i, e.value())) }
                        }
                        div { class: "btns", button { class: "linkbtn rf-remove", onclick: move |_| on_form.call(FormEvent::Remove(i)), "Remove" } }
                    }
                }
                button { class: "linkbtn", id: "rf-add", onclick: move |_| on_form.call(FormEvent::Add), "+ Add member" }
                div { style: "margin-top:30px",
                    button { class: "switch", id: "rf-makeboard", role: "switch", "aria-checked": if form.make_board { "true" } else { "false" }, onclick: { let on = !form.make_board; move |_| on_form.call(FormEvent::MakeBoard(on)) },
                        span { class: "box" }
                        span { b { "Own Kanban board" } span { class: "mut small", "Keeps its cards apart from your other work. Ticked by default; untick to use an existing board (choose it when arming)." } }
                    }
                    if form.make_board {
                        div { class: "field", style: "padding:4px 0 6px 42px",
                            span { class: "k", "Board name" }
                            input { id: "rf-boardslug", r#type: "text", value: "{form.board_slug}", oninput: move |e| on_form.call(FormEvent::BoardSlug(e.value())) }
                            if let Some(p) = form.board_problem() { div { class: "err", id: "rf-board-problem", style: "margin-top:8px", "{p}" } }
                        }
                    }
                    button { class: "switch", id: "rf-allow", style: "border-bottom:1px solid var(--line)", role: "switch", "aria-checked": if form.allow_sends { "true" } else { "false" }, onclick: { let on = !form.allow_sends; move |_| on_form.call(FormEvent::Allow(on)) },
                        span { class: "box" }
                        span { b { "Let this app post here" } span { class: "mut small", "Your messages and automatic continuation rounds. Off by default; you can also allow it later with pp-app --allow-sends." } }
                    }
                }
                div { style: "margin-top:30px",
                    if let Some(err) = form.error.clone() { div { class: "err", id: "rf-error", style: "margin-bottom:14px", "{err}" } }
                    if form.busy {
                        button { class: "btn pri full", id: "rf-create", disabled: true, "Creating…" }
                    } else if let Some(p) = problems.first() {
                        span { class: "hint", id: "rf-problem", "{p}" }
                    } else {
                        button { class: "btn pri full", id: "rf-create", onclick: move |_| on_submit.call(()), "Create room" }
                    }
                }
            }
        }
    }
}

#[component]
fn RemoveSheet(remove: RemoveForm, on_typed: EventHandler<String>, on_cancel: EventHandler<()>, on_confirm: EventHandler<()>) -> Element {
    rsx! {
        div { class: "scrim",
            div { class: "sheet", id: "remove-box", style: "border-color:var(--danger)",
                span { class: "tag", style: "color:var(--dangertx)", "Remove room" }
                h2 { "Remove “{remove.expected()}”?" }
                p { class: "mut", "{remove.members} members · {remove.messages} messages · {remove.room_id}" }
                ul { id: "remove-consequences",
                    for c in remove.consequences() { li { key: "{c}", "{c}" } }
                }
                div { class: "field",
                    span { class: "k", "Type the room's name to confirm" }
                    input { id: "remove-typed", r#type: "text", value: "{remove.typed}", placeholder: "{remove.expected()}", disabled: remove.busy, oninput: move |e| on_typed.call(e.value()) }
                }
                if let Some(e) = remove.error.clone() { div { class: "err", id: "remove-error", style: "margin-bottom:14px", "{e}" } }
                div { class: "btns",
                    if remove.busy {
                        button { class: "btn danger pri", disabled: true, "Removing…" }
                    } else if remove.can_confirm() {
                        button { class: "btn danger pri", id: "remove-confirm", onclick: move |_| on_confirm.call(()), "Remove this room for good" }
                    }
                    button { class: "linkbtn", id: "remove-cancel", disabled: remove.busy, onclick: move |_| on_cancel.call(()), "Cancel" }
                }
            }
        }
    }
}

// ───────────────────────────── the view ─────────────────────────────

fn sentence(ph: Phase, o: Option<&ObserverView>, asks: usize, omitted: Option<u64>, quiet_secs: Option<i64>) -> Element {
    let has_observer = o.is_some();
    let o_default = ObserverView::default();
    let o = o.unwrap_or(&o_default);
    match ph {
        Phase::Mirror => rsx! { b { "A read-only copy" } " of a Desktop group. It may lag behind." if let Some(n) = omitted { " At least {n} earlier messages are missing." } " Import it to follow it and write to it." },
        Phase::Loading => rsx! { "Loading…" },
        Phase::Failed => rsx! { b { "Could not open this room." } " Pick it again from the list to retry." },
        Phase::Offline => rsx! { b { "Engine offline." } " You can read what is here; nothing can be sent until it is back." },
        Phase::Holding => rsx! { b { "On hold." } " Hermes is waiting for your decision on a stalled turn." },
        Phase::Trouble => {
            let who = o.member_trouble.iter().find(|m| m.persistent).or(o.member_trouble.first()).map_or("A member".to_string(), |m| format!("{} ({})", m.member, m.cause));
            rsx! { b { "On hold." } " {who} cannot run, so no new rounds go out. Fix it in Hermes, then resume." }
        }
        Phase::Needs => { let q = plural(asks, "question"); let be = if asks == 1 { "is" } else { "are" }; rsx! { b { "{q}" } " {be} waiting for you." } }
        Phase::Stuck => rsx! { b { "Waiting on stuck work." } " {plural(o.stuck_work.len(), \"card\")} nobody is moving." },
        Phase::RoundsFull => rsx! { b { "Round allowance used up" } " ({o.rounds_used} of {o.rounds_cap.unwrap_or(0)}). The app won't start new rounds until you allow more." },
        Phase::Fulfilled => rsx! { b { "Fulfilled." } " The Chair declared the target done." },
        Phase::Stopped => rsx! { b { "Stopped." } " Native Stop disarmed the observer." },
        Phase::Paused => rsx! { b { "Paused." } " The observer sends nothing until you arm it again." },
        Phase::Off => rsx! { b { "Observer off." } " The app only reads this room." },
        Phase::Working => rsx! { b { "Working." } " The council is waiting on {plural(o.cards_running, \"running card\")}." },
        Phase::Quiet if !has_observer => rsx! { b { "Observer unavailable." } " You can still read the room." },
        Phase::Quiet => match quiet_secs {
            None => rsx! { b { "Quiet." } " No council messages yet." },
            Some(s) if s < 180 => rsx! { b { "Active." } " The council is talking; nothing needs you." },
            Some(_) => rsx! { b { "Quiet." } " Nothing needs you right now." },
        },
    }
}

fn posting_word(o: &ObserverView) -> &'static str {
    if o.sends_on { " · posting on" } else { " · posting off" }
}

fn observer_word(o: &ObserverView) -> &'static str {
    if o.armed { "Armed" } else {
        match o.disarm {
            Disarm::ChairDone => "Fulfilled",
            Disarm::Stop => "Stopped",
            _ if o.has_record => "Paused",
            _ => "Not armed",
        }
    }
}

#[component]
pub fn View(props: ViewProps) -> Element {
    // The owner's pick, tied to the room it was made in; otherwise the room's own board (if it was created with one).
    let mut board_pick = use_signal(|| None::<(String, String)>);
    // The user's explicit pick (None = never touched). The default is derived from the CURRENT members on every render.
    let mut chair_pick = use_signal(|| None::<String>);
    let adopt_text = use_signal(String::new);
    let mut expanded = use_signal(Vec::<i64>::new);
    let mut arming = use_signal(|| false);
    // (room the page belongs to, page): a different room always starts on its room page.
    let mut page_of = use_signal({ let (k, p) = (props.selected.clone(), props.open_page); move || (k, p) });
    let selected_key = props.selected.clone();
    let go = use_callback({ let k = props.selected.clone(); move |p: Page| page_of.set((k.clone(), p)) });
    let page = if page_of.read().0 == props.selected { page_of.read().1 } else { Page::Room };
    let on_jump = use_callback(move |seq: i64| {
        page_of.set((selected_key.clone(), Page::Transcript));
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
    let is_hosted = props.selected.as_deref().is_some_and(|k| k.starts_with("hosted:"));
    let groups: Vec<GroupSummary> = match &props.rail {
        Rail::Ready(g) => g.clone(),
        _ => vec![],
    };
    let room_name = props.selected.as_ref().and_then(|k| groups.iter().find(|g| &g.key == k)).map(|g| g.name.clone()).unwrap_or_default();
    let pane_kind = match &props.pane {
        Pane::Loading => PaneKind::Loading,
        Pane::Failed(_) => PaneKind::Failed,
        _ => PaneKind::Ready,
    };
    let offline = props.engine.is_some();
    let asks = props.read.as_ref().map_or(0, |r| r.asks.len());
    let ph = if is_mirror {
        if pane_kind == PaneKind::Ready { Phase::Mirror } else { phase::phase(&PhaseIn { pane: pane_kind, ..PhaseIn::mirror() }) }
    } else {
        match &props.observer {
            Some(o) => phase::phase(&PhaseIn::hosted(o, asks, pane_kind, offline)),
            // the observation service has not answered (yet): the room can still be read, and questions still show
            None if pane_kind == PaneKind::Ready && props.read.is_some() => if asks > 0 { Phase::Needs } else { Phase::Quiet },
            None => if pane_kind == PaneKind::Ready { Phase::Loading } else { phase::phase(&PhaseIn { pane: pane_kind, ..PhaseIn::mirror() }) },
        }
    };
    let sends_on = is_hosted && props.observer.as_ref().is_some_and(|o| o.sends_on) && !offline && pane_kind == PaneKind::Ready;
    let can_reply = props.observer.as_ref().is_some_and(|o| o.sends_on) && !offline;
    let held = !props.stalled.is_empty() || props.observer.as_ref().is_some_and(|o| !o.native_pending.is_empty());
    let omitted = match &props.pane {
        Pane::Ready { omitted, .. } => *omitted,
        _ => None,
    };

    let draft = props.draft.clone();
    // a new room or a new page is a new node, so its entrance plays (a restyle alone never would)
    let page_key = format!("{}-{:?}", props.selected.clone().unwrap_or_default(), page);
    let conn = matches!(props.rail, Rail::Starting | Rail::Failed(_)) || groups.is_empty();
    let view = if conn && props.form.is_none() { "conn" } else if props.selected.is_some() || props.form.is_some() { "room" } else { "home" };

    rsx! {
        style { "{CSS}" }
        div { class: "frame",
            div { class: "app",
                if let Some(b) = props.engine.clone() { div { class: "gbanner", id: "engine-banner", "{b}" } }
                div { class: "cols", "data-view": "{view}",
                    if view != "conn" {
                        nav { class: "rail",
                            div { class: "rhead", "Patch Parliament" }
                            if props.selected.is_none() && props.notice.is_some() {
                                div { class: "railnotice", style: "padding:0 24px", NoticeBar { notice: props.notice.clone(), on_dismiss: props.on_dismiss_notice } }
                            }
                            ul { class: "rooms",
                                for g in groups.clone() {
                                    {
                                        let open = props.selected.as_deref() == Some(g.key.as_str()) && props.form.is_none();
                                        let is_sel_row = props.selected.as_deref() == Some(g.key.as_str());
                                        let n = if is_sel_row { asks } else { props.badges.get(&g.key).copied().unwrap_or(0) };
                                        let is_sel = props.selected.as_deref() == Some(g.key.as_str());
                                        let hot = n > 0 && !offline && g.source == pp_contracts::GroupSource::Hosted;
                                        // only the open room's state is known; the others say what the app knows without opening them
                                        let label = if n > 0 && !(is_sel && matches!(ph, Phase::Holding | Phase::Trouble | Phase::Loading | Phase::Failed)) { phase::blurb(Phase::Needs, n) }
                                            else if is_sel { phase::blurb(ph, n) }
                                            else if g.source == pp_contracts::GroupSource::Hosted { "Live room".to_string() } else { phase::blurb(Phase::Mirror, 0) };
                                        rsx! {
                                            li { key: "{g.key}", class: "item", onclick: { let k = g.key.clone(); move |_| props.on_select.call(k.clone()) },
                                                button { class: format!("room{}{}", if open { " sel" } else { "" }, if hot { " hot" } else { "" }), title: "{g.name}",
                                                    span { class: "nm", "{g.name}" }
                                                    for k in [label.clone()] { span { key: "{k}", class: "st", "{label}" } }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if !offline {
                                button { id: "new-room", class: "newrow", onclick: move |_| props.on_new_room.call(()), "+ New room" }
                            }
                        }
                    }
                    main { class: "main",
                        if let Rail::Starting = &props.rail {
                            div { class: "scroll", div { class: "center", id: "status",
                                span { class: "tag", "Hermes" }
                                div { class: "big", "Starting Hermes…" }
                                p { class: "sentence mut", "Rooms appear as soon as it answers." }
                                div { class: "dots", i {} i {} i {} }
                            } }
                        } else if let Rail::Failed(e) = &props.rail {
                            div { class: "scroll", div { class: "center", id: "status",
                                span { class: "tag", "Offline" }
                                div { class: "big", "Cannot reach Hermes." }
                                p { class: "sentence mut", "Nothing can be read or sent. The app keeps trying on its own." }
                                p { class: "err", "Cannot reach Hermes: {e}" }
                            } }
                        } else if let Some(f) = props.form.clone() {
                            RoomFormView { form: f, notice: props.notice.clone(), on_dismiss_notice: props.on_dismiss_notice, on_form: props.on_form, on_submit: props.on_form_submit, on_cancel: props.on_form_cancel }
                        } else if groups.is_empty() {
                            div { class: "scroll", div { class: "center",
                                NoticeBar { notice: props.notice.clone(), on_dismiss: props.on_dismiss_notice }
                                span { class: "tag", "No rooms yet" }
                                div { class: "big", "Start a council." }
                                p { class: "sentence mut", style: "margin-bottom:28px", "A room is a group of Hermes profiles that talk to each other. You read the summary; they do the arguing." }
                                if !offline { button { class: "btn pri", id: "new-room", onclick: move |_| props.on_new_room.call(()), "New room" } }
                            } }
                        } else if props.selected.is_none() {
                            div { class: "scroll", div { class: "center",
                                NoticeBar { notice: props.notice.clone(), on_dismiss: props.on_dismiss_notice }
                                div { class: "big", "Pick a room." }
                            } }
                        } else {
                            div { class: "top",
                                if page == Page::Room {
                                    button { class: "back mobile", id: "back-rooms", onclick: move |_| props.on_back.call(()), "← Rooms" }
                                } else {
                                    button { class: "back mobile", id: "back-briefing", onclick: move |_| go.call(Page::Room), "← {room_name}" }
                                }
                            }
                            div { class: "scroll", div { class: "wrap",
                                NoticeBar { notice: props.notice.clone(), on_dismiss: props.on_dismiss_notice }
                                for k in [page_key.clone()] {
    div { key: "{k}", class: "page",
                                        match page {
                                            Page::Transcript => rsx! { TranscriptPage { room_name: room_name.clone(), pane: props.pane.clone(), read: props.read.clone(), hosted: is_hosted, expanded, on_back: move |_| go.call(Page::Room), on_mark_read: props.on_mark_read } },
                                            Page::Observer if is_hosted && pane_kind == PaneKind::Ready && props.observer.is_some() => rsx! {
                                                ObserverPage {
                                                    room_name: room_name.clone(), o: props.observer.clone().unwrap_or_default(), read: props.read.clone(), engine_down: offline,
                                                    adopt_text, arming, remove: props.remove.clone(), notice_for_nothing: (),
                                                    on_back: move |_| go.call(Page::Room),
                                                    on_pause: props.on_pause, on_refresh: props.on_refresh, on_stop: props.on_stop, on_adopt: props.on_adopt,
                                                    on_remove_open: props.on_remove_open, on_jump,
                                                }
                                            },
                                            _ => rsx! {
                                                // ───── the room page ─────
                                                if is_mirror { span { class: "tag", "Read-only" } }
                                                else if is_hosted && props.observer.as_ref().is_some_and(|o| !o.sends_on) && ph != Phase::Loading { span { class: "tag posting", "Posting off" } }
                                                div { id: "statusbar",
                                                    h1 { class: "title", "{room_name}" }
                                                    for k in [format!("{ph:?}")] {
                                                p { key: "{k}", class: "sentence", id: "stat-line", {sentence(ph, props.observer.as_ref(), asks, omitted, props.read.as_ref().and_then(|r| r.quiet_secs))} }
                                            }
                                                }
                                                if let Pane::Failed(e) = &props.pane { p { class: "err", style: "margin-top:18px", "{e}" } }
                                                if pane_kind == PaneKind::Ready && !offline && ph != Phase::Loading && (is_mirror || props.observer.is_some()) {
                                                    if let Some((id, label)) = phase::primary(ph, props.observer.as_ref().is_some_and(|o| o.has_record)) {
                                                        div { class: "btns hact", style: "margin-top:26px",
                                                            if id == "arm" { button { class: "btn pri", id: "arm", onclick: move |_| arming.set(true), "{label}" } }
                                                            else if id == "pause" { button { class: "btn pri", id: "pause", onclick: move |_| props.on_pause.call(()), "{label}" } }
                                                            else { button { class: "btn pri", id: "import-room", onclick: move |_| props.on_import.call(()), "{label}" } }
                                                        }
                                                    }
                                                }
                                                if pane_kind == PaneKind::Ready && ph != Phase::Loading {
                                                    div { class: "stack",
                                                        if is_hosted {
                                                            StalledCard { stalled: props.stalled.clone(), ignored: props.observer.as_ref().map(|o| o.native_ignored.clone()).unwrap_or_default(), sends_on: can_reply, msg: props.stalled_msg.clone(), on_retry: props.on_retry_task, on_ignore: props.on_ignore_task }
                                                            if props.observer.as_ref().is_some_and(|o| o.armed && o.ownership_unverified) {
                                                                section { class: "alert dash", id: "owner-unverified",
                                                                    div { class: "lbl", "Decisions are held" }
                                                                    h3 { "Another Patch Parliament process may own decisions." }
                                                                    p { "This app only reads this room until that is sorted out. Nothing will be sent automatically." }
                                                                }
                                                            }
                                                            MemberTroubleCard { trouble: props.observer.as_ref().map(|o| o.member_trouble.clone()).unwrap_or_default(), held: props.observer.as_ref().is_some_and(|o| o.armed && o.trouble_held), on_resume: props.on_resume_members }
                                                            if let Some(r) = props.read.clone() {
                                                                NeedsYou { read: r, can_reply, on_reply: props.on_reply, on_send: props.on_send, on_dismiss: props.on_dismiss, on_jump }
                                                            }
                                                            StuckWorkCard { stuck: props.observer.as_ref().map(|o| o.stuck_work.clone()).unwrap_or_default(), msg: props.release_msg.clone(), on_release: props.on_release_card }
                                                            if let Some(o) = props.observer.clone().filter(|o| o.armed && (o.limit_hit || o.rounds_cap.is_some_and(|c| o.rounds_used as u32 >= c))) {
                                                                section { class: "alert", id: "rounds-block",
                                                                    div { class: "lbl", "Round allowance" }
                                                                    h3 { "{o.rounds_used} of {o.rounds_cap.unwrap_or(0)} follow-up rounds used." }
                                                                    p { "The app won't start more rounds on its own." }
                                                                    if o.sends_on && !offline {
                                                                        div { class: "btns",
                                                                            button { class: "btn pri", id: "rounds-continue", title: "Allow more follow-up rounds; nothing is sent by pressing this", onclick: move |_| props.on_continue.call(()), span { id: "continue-rounds", "Allow +{o.continue_by} more" } }
                                                                        }
                                                                    } else { p { class: "mut small", "Posting is off, so the allowance can't be raised here." } }
                                                                }
                                                            }
                                                            if let Some(r) = props.read.clone() {
                                                                BriefingPanel { read: r.clone(), observer: props.observer.clone(), held, msg: props.briefing_msg.clone(), on_ask: props.on_request_briefing, on_jump }
                                                                if let Some(v) = r.verdicts.first().cloned() {
                                                                    div { class: "verdictline", id: "verdictline",
                                                                        span { class: "lbl", style: "display:inline;margin-right:8px", "Chair's latest verdict" }
                                                                        span { class: format!("chip v-{}{}", v.kind.to_lowercase(), if v.kind == "GREEN" { " solid" } else { " dash" }), "{v.kind}" }
                                                                        " {v.detail} "
                                                                        span { class: "mut", "· {v.who}, {v.when} ago " }
                                                                        button { class: "linkbtn", onclick: { let s = v.seq; move |_| on_jump.call(s) }, "Show" }
                                                                    }
                                                                }
                                                                if let Some(c) = r.chair.clone() {
                                                                    div { class: "line", id: "chair-line", if r.chair_inferred { "Chair: {c} (guessed from who issues GREEN/BLOCK verdicts)" } else { "Chair: {c}" } }
                                                                }
                                                                if r.unread_messages > 0 && r.hosted {
                                                                    div { class: "unread",
                                                                        span { class: "chip solid", id: "unread", "{r.unread_messages} new" }
                                                                        span { class: "mut small", "≈{r.unread_words} words from the council since you last looked" }
                                                                        button { class: "linkbtn", id: "mark-read", onclick: move |_| props.on_mark_read.call(()), "Mark all read" }
                                                                    }
                                                                }
                                                            }
                                                            if let Some(o) = props.observer.clone().filter(|o| o.armed) {
                                                                div { class: "line", id: "rounds-line",
                                                                    match o.rounds_cap {
                                                                        Some(c) => rsx! { "Follow-up rounds the app may send: {o.rounds_used} of {c} used" },
                                                                        None => rsx! { "Follow-up rounds sent by the app: {o.rounds_used} (no limit)" },
                                                                    }
                                                                    if o.cards_total > 0 { " · {o.cards_running} of {o.cards_total} cards running" }
                                                                }
                                                            }
                                                        }
                                                        nav { class: "nav",
                                                            button { class: "navrow", id: "open-transcript", onclick: move |_| go.call(Page::Transcript),
                                                                span { class: "l", b { "Transcript" } span { class: "r",
                                                                    {match &props.pane { Pane::Ready { lines, .. } => plural(lines.len(), "message"), _ => String::new() }}
                                                                    if let Some(r) = props.read.as_ref().filter(|r| r.hosted && r.unread_messages > 0) { " · " em { "{r.unread_messages} new" } }
                                                                }
                            } }
                                                        }
                                                        if is_hosted {
                                                            if let Some(o) = props.observer.clone() {
                                                                button { class: "navrow", id: "open-observer", onclick: move |_| go.call(Page::Observer),
                                                                    span { class: "l", b { "Observer" } span { class: "r",
                                                                        "{observer_word(&o)}{posting_word(&o)}"
                                                                        if o.needs_look { " · " em { "needs a look" } }
                                                                    } }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        },
                                    }
                                }
                            } }
                            if sends_on && page != Page::Observer {
                                div { class: "compose",
                                    textarea { id: "compose", placeholder: "Write to the room…", "aria-label": "Message to the room", value: "{draft}", oninput: move |e| props.on_draft.call(e.value()) }
                                    if !draft.trim().is_empty() {
                                        button { class: "btn pri", id: "send", onclick: { let d = draft.clone(); move |_| props.on_send.call(d.clone()) }, "Send" }
                                    }
                                }
                            }
                        }
                    }
                }
                if arming() {
                    div { class: "scrim", onclick: move |_| arming.set(false),
                        div { class: "sheet", id: "arm-sheet", onclick: move |e| e.stop_propagation(),
                            span { class: "tag", "Arm observer" }
                            h2 { "Watch the latest request." }
                            p { class: "mut", "Read-only: arming reads the room log and binds the latest human request. It posts nothing." }
                            div { class: "field",
                                span { class: "k", "Chair" }
                                select { id: "chair", value: "{chair}", onchange: move |e| chair_pick.set(Some(e.value())),
                                    option { value: "", "(no Chair — fulfilment tokens will not be accepted)" }
                                    for (id, label) in props.members.clone() { option { value: "{id}", selected: chair == id, "{label}" } }
                                }
                            }
                            div { class: "field",
                                span { class: "k", "Board" }
                                select { id: "board", value: "{board}", onchange: { let k = props.selected.clone().unwrap_or_default(); move |e| board_pick.set(Some((k.clone(), e.value()))) },
                                    option { value: "", "(no board — cards are not tracked)" }
                                    for b in props.boards.clone() { option { value: "{b}", selected: board == b, "{b}" } }
                                }
                            }
                            div { class: "btns",
                                button { class: "btn pri", id: "arm-confirm", onclick: move |_| { arming.set(false); props.on_arm.call((chair.clone(), board.clone())); }, "Arm on latest request" }
                                button { class: "linkbtn", id: "arm-cancel", onclick: move |_| arming.set(false), "Cancel" }
                            }
                        }
                    }
                }
                if let Some(r) = props.remove.clone() {
                    RemoveSheet { remove: r, on_typed: props.on_remove_typed, on_cancel: props.on_remove_cancel, on_confirm: props.on_remove_confirm }
                }
            }
        }
    }
}

#[component]
fn TranscriptPage(room_name: String, pane: Pane, read: Option<ReadView>, hosted: bool, expanded: Signal<Vec<i64>>, on_back: EventHandler<()>, on_mark_read: EventHandler<()>) -> Element {
    let mut expanded = expanded;
    let (lines, omitted) = match &pane {
        Pane::Ready { lines, omitted } => (lines.clone(), *omitted),
        _ => (vec![], None),
    };
    let r = read.clone().filter(|r| r.rows.len() == lines.len());
    let count_label = plural(lines.len(), "message");
    let copy_label = if hosted { "" } else { " · read-only copy" };
    rsx! {
        button { class: "back desk", style: "padding-left:0;margin-bottom:10px", onclick: move |_| on_back.call(()), "← {room_name}" }
        h1 { class: "title", "Transcript" }
        p { class: "sentence mut", "{room_name} · {count_label}{copy_label}" }
        if !hosted {
            div { class: "banner note",
                "Read-only view of a Desktop bot group (synced mirror; may lag the Desktop)."
                if let Some(n) = omitted { " At least {n} earlier messages are not in the mirror." }
            }
        }
        if let Some(r) = r.clone().filter(|r| r.hosted && r.unread_messages > 0) {
            div { class: "unread", style: "margin-top:22px",
                span { class: "chip solid", id: "unread", "{r.unread_messages} new" }
                span { class: "mut small", "≈{r.unread_words} words from the council since you last looked" }
                button { class: "linkbtn", id: "mark-read", onclick: move |_| on_mark_read.call(()), "Mark all read" }
            }
        }
        div { class: "log", style: "margin-top:28px",
            if lines.is_empty() { p { class: "mut", "No messages." } }
            if let Some(r) = r {
                for (i, (l, m)) in lines.iter().zip(r.rows.clone().into_iter()).enumerate().rev() {
                    div { key: "{l.id}-{i}", id: "m-{m.seq}",
                        class: format!("msg{}{}{}{}", if l.is_user { " user" } else { "" }, if m.kind == pp_core::digest::RowKind::AutoRound { " auto" } else { "" }, if m.asks_you { " asksyou" } else { "" }, if m.chair { " chair" } else { "" }),
                        if m.kind == pp_core::digest::RowKind::AutoRound {
                            div { class: "autoline line",
                                span { "{m.headline}" }
                                span { class: "time", title: "{fmt_time_full(l.at)}", " · {fmt_time(l.at)} " }
                                button { class: "linkbtn", onclick: { let s = m.seq; move |_| expanded.with_mut(|v| toggle(v, s)) }, if expanded.read().contains(&m.seq) { "hide" } else { "show" } }
                            }
                            if expanded.read().contains(&m.seq) { div { class: "body tx prose", dangerous_inner_html: markdown::render(&l.text) } }
                        } else {
                            div { class: "who", "{l.author}" span { class: "t time", title: "{fmt_time_full(l.at)}", "{fmt_time(l.at)}" }
                                if let Some(v) = m.verdict.clone() { span { class: format!("chip v-{}{}", v.to_lowercase(), if v == "GREEN" { " solid" } else { " dash" }), "{v}" } }
                                if m.asks_you { span { class: "chip solid ask-chip", "asks you" } }
                                else if m.mentions_you { span { class: "chip", "tags you" } }
                            }
                            if m.long && !expanded.read().contains(&m.seq) {
                                div { class: "body tx collapsedmsg",
                                    b { class: "hl", "{m.headline}" }
                                    span { class: "mut", " · {m.words} words" }
                                    br {}
                                    button { class: "linkbtn expand", onclick: { let s = m.seq; move |_| expanded.with_mut(|v| toggle(v, s)) }, "Show full message" }
                                }
                            } else {
                                div { class: "body tx prose", dangerous_inner_html: markdown::render(&l.text) }
                                if m.long { button { class: "linkbtn collapse", onclick: { let s = m.seq; move |_| expanded.with_mut(|v| toggle(v, s)) }, "Collapse" } }
                            }
                        }
                        if r.marker_seq == Some(m.seq) { div { class: "newmark", id: "newmark", "{new_label(r.unread_messages)}" } }
                    }
                }
            } else {
                for (i, l) in lines.iter().enumerate().rev() {
                    div { key: "{l.id}-{i}", class: if l.is_user { "msg user" } else { "msg" },
                        div { class: "who", "{l.author}" span { class: "t time", title: "{fmt_time_full(l.at)}", "{fmt_time(l.at)}" } }
                        div { class: "body tx prose", dangerous_inner_html: markdown::render(&l.text) }
                    }
                }
            }
        }
    }
}

#[component]
fn ObserverPage(
    room_name: String, o: ObserverView, read: Option<ReadView>, engine_down: bool, adopt_text: Signal<String>, arming: Signal<bool>, remove: Option<RemoveForm>, notice_for_nothing: (),
    on_back: EventHandler<()>, on_pause: EventHandler<()>, on_refresh: EventHandler<()>, on_stop: EventHandler<()>, on_adopt: EventHandler<String>, on_remove_open: EventHandler<()>, on_jump: Callback<i64>,
) -> Element {
    let _ = (notice_for_nothing, &remove);
    let mut arming = arming;
    let mut adopt_text = adopt_text;
    let show_cards = !o.tasks.is_empty() || o.link_marker.is_some() || o.adopt_ok;
    let (sent, sent_total, verdicts) = read.as_ref().map(|r| (r.sent.clone(), r.sent_total, r.verdicts.clone())).unwrap_or_default();
    let show_history = sent_total > 0 || verdicts.len() > 1;
    let rounds_word = if sent_total == 1 { "round" } else { "rounds" };
    rsx! {
        button { class: "back desk", style: "padding-left:0;margin-bottom:10px", onclick: move |_| on_back.call(()), "← {room_name}" }
        div { id: "observer",
            h1 { class: "title", "Observer" }
            p { class: "sentence obs-state", "{o.headline}" }
            if o.sends_on {
                p { class: "mut", style: "margin:10px 0 0;max-width:560px", id: "sends-note", "{o.sends_note}" }
            } else {
                p { class: "mut", style: "margin:10px 0 0;max-width:560px", id: "compose-off", "{o.sends_note} Allow it deliberately with: pp-app --allow-sends <room_id>" }
            }
            div { class: "stack", style: "margin-top:28px",
                if !engine_down || o.sends_on {
                    section {
                        div { class: "lbl", "Controls" }
                        div { class: "btns",
                            if o.can_arm && !engine_down { button { class: "btn pri", id: "arm", onclick: move |_| arming.set(true), if o.has_record { "Arm again" } else { "Arm observer" } } }
                            if o.can_pause && !engine_down { button { class: "btn", id: "pause", onclick: move |_| on_pause.call(()), "Pause observer" } }
                            if !engine_down { button { class: "btn", id: "refresh", onclick: move |_| on_refresh.call(()), "Check now" } }
                            if o.sends_on && !engine_down { button { class: "btn danger", id: "stop", onclick: move |_| on_stop.call(()), "Stop discussion (native)" } }
                        }
                    }
                }
                section {
                    details { class: "disc", id: "observer-details",
                        summary { "Details" }
                        div { class: "rows",
                            div { class: "kv",
                                div { span { class: "k", "Ownership" } span { "{o.owner_note}" } }
                                div { span { class: "k", "Activity" } span { "{o.activity}" } }
                                if let Some(t) = o.target.clone() { div { span { class: "k", "Bound request" } span { "{t}" } } }
                                if let Some(x) = o.outstanding.clone() { div { span { class: "k", "Root" } span { "{x}" } } }
                                if let Some(h) = o.hold.clone() { div { span { class: "k", "Hold" } span { "{h}" } } }
                                for (k, v) in o.facts.clone() { div { key: "{k}", span { class: "k", "{k}" } span { "{v}" } } }
                            }
                            for a in o.attention.clone() { div { class: "note", "{a}" } }
                        }
                    }
                    if show_cards {
                        details { class: "disc", id: "cards-drawer",
                            summary { "Linked cards · {o.cards_total}" }
                            div { class: "rows",
                                if o.tasks.is_empty() { p { class: "mut", "None yet." } }
                                for t in o.tasks.clone() { div { class: "drow obs-card", "{t}" } }
                                if let Some(m) = o.link_marker.clone() {
                                    div { class: "lbl", style: "margin-top:20px", "Link line" }
                                    div { class: "code", id: "link-marker", "{m}" }
                                    p { class: "mut small", "Put this line in a Kanban card's body to link the card to this goal; the card then appears here and, when it finishes or blocks, can trigger a continuation. Read-only: the app never edits the board." }
                                }
                                if o.adopt_ok && !engine_down {
                                    div { class: "field", style: "margin-top:18px",
                                        span { class: "k", "Adopt a card" }
                                        input { id: "adopt-id", r#type: "text", placeholder: "t_5ecd3019", value: "{adopt_text}", oninput: move |e| adopt_text.set(e.value()) }
                                    }
                                    if !adopt_text.read().trim().is_empty() {
                                        button { class: "btn", id: "adopt", onclick: move |_| { on_adopt.call(adopt_text.read().clone()); adopt_text.set(String::new()); }, "Track this card" }
                                    }
                                    p { class: "mut small", "Cards without the link line (made before arming, or by an agent that ignored it) are invisible to the app. Adopting one starts tracking it and, if it already finished, delivers its result to the council. The card itself is never edited." }
                                    for id in o.mentioned.clone() {
                                        div { class: "drow", key: "{id}",
                                            "Named in the room: " code { "{id}" } " "
                                            button { class: "linkbtn adopt-chip", onclick: { let id = id.clone(); move |_| on_adopt.call(id.clone()) }, "Track" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if show_history {
                        details { class: "disc", id: "history-drawer",
                            summary { "History" }
                            div { class: "rows",
                                if sent_total > 0 {
                                    div { class: "lbl", id: "sent-log", "What the app sent · {sent_total} {rounds_word}" }
                                    for s in sent.clone() {
                                        div { class: "drow", key: "{s.seq}",
                                            span { class: "chip", "#{s.n}" } " " span { class: "mut", "{fmt_time(s.at)}" }
                                            br {}
                                            "{s.why}" span { class: "mut", " · {s.outcome} " }
                                            button { class: "linkbtn", onclick: { let q = s.seq; move |_| on_jump.call(q) }, "Show" }
                                        }
                                    }
                                    if sent_total > sent.len() { div { class: "mut", "…and {sent_total - sent.len()} older" } }
                                }
                                if verdicts.len() > 1 {
                                    div { class: "lbl", id: "decisions", style: "margin-top:18px", "Chair's decisions · {verdicts.len()}" }
                                    for v in verdicts.clone() {
                                        div { class: "drow", key: "{v.seq}",
                                            span { class: format!("chip v-{}{}", v.kind.to_lowercase(), if v.kind == "GREEN" { " solid" } else { " dash" }), "{v.kind}" } " {v.detail} "
                                            span { class: "mut", "· {v.when} ago " }
                                            button { class: "linkbtn", onclick: { let s = v.seq; move |_| on_jump.call(s) }, "Show" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !engine_down {
                    section { class: "zone removeroom",
                        button { class: "linkbtn danger", id: "remove-room", title: "Disband this room in Hermes and forget it here", onclick: move |_| on_remove_open.call(()), "Remove this room…" }
                        p { class: "mut small", style: "margin:6px 0 0", "Disbands the room in Hermes and forgets it here." }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use pp_contracts::GroupSource;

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
        static TEST_PAGE: std::cell::Cell<Page> = const { std::cell::Cell::new(Page::Room) };
    }

    /// Render the selected hosted room on its Observer page.
    pub fn observer_page(lines: Vec<Line>, read: Option<ReadView>, o: ObserverView) -> String {
        TEST_PAGE.with(|p| p.set(Page::Observer));
        let h = render_all_o(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines, omitted: None }, Some(o), None, read, HashMap::new(), None, vec![], false, None);
        TEST_PAGE.with(|p| p.set(Page::Room));
        h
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
            rsx! { View { rail: p.rail, selected: p.selected, pane: p.pane, observer: p.observer, draft: String::new(), notice: None, engine: p.engine, boards: vec![], remove: TEST_REMOVE.with(|r| r.borrow().clone()), on_remove_open: |_| {}, on_remove_typed: |_| {}, on_remove_cancel: |_| {}, on_remove_confirm: |_| {}, on_continue: |_| {}, on_resume_members: |_| {}, on_adopt: |_| {}, on_draft: |_| {}, on_send: |_| {}, on_stop: |_| {}, members: vec![("m-chair".into(), "Chair".into()), ("m2".into(), "EM".into())], on_select: |_| {}, on_arm: |_| {}, on_pause: |_| {}, on_refresh: |_| {}, form: p.form, on_new_room: |_| {}, on_import: |_| {}, on_form: |_| {}, on_form_submit: |_| {}, on_form_cancel: |_| {}, read: p.read, badges: p.badges, on_reply: |_| {}, on_dismiss: |_| {}, on_mark_read: |_| {}, stalled: p.stalled, on_retry_task: |_| {}, on_ignore_task: |_| {}, on_release_card: |_| {}, release_msg: None, stalled_msg: None, on_request_briefing: |_| {}, briefing_msg: p.briefing_msg, open_page: if p.open { Page::Transcript } else { TEST_PAGE.with(|p| p.get()) }, on_back: |_| {}, on_dismiss_notice: |_| {} } }
        }
        let mut vd = VirtualDom::new_with_props(wrap, W { rail, selected: selected.map(Into::into), pane, observer, form, read, badges, engine, stalled, open, briefing_msg });
        vd.rebuild_in_place();
        // the stylesheet (with the embedded font) would drown every assertion message
        let html = dioxus_ssr::render(&vd);
        match (html.find("<style>"), html.find("</style>")) {
            (Some(a), Some(b)) if b > a => format!("{}{}", &html[..a], &html[b + 8..]),
            _ => html,
        }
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
            has_record: !can_arm,
            disarm: Disarm::None,
            ownership_unverified: false,
            needs_look: false,
        }
    }

    #[test]
    fn observer_page_shows_sends_off_state_buttons_and_escapes_attention_text() {
        let h = observer_page(vec![], None, obs(true));
        assert!(h.contains("id=\"observer\"") && h.contains("Not armed") && h.contains("Automated sends are OFF") && h.contains("pp-app --allow-sends"));
        assert!(h.contains("id=\"arm\"") && !h.contains("id=\"pause\"") && !h.contains("id=\"stop\""), "unarmed: Arm, never Pause; sends off: never Stop");
        assert!(h.contains("Check now") && h.contains("seq 9") && h.contains("Bound request"));
        assert!(!h.contains("id=\"chair\""), "the Chair/board picker exists only in the Arm sheet");
        assert!(!h.contains("<b>x</b>") && h.contains("&#60;b&#62;x&#60;/b&#62; hostile"), "attention text must be escaped as text");
        let h = observer_page(vec![], None, obs(false));
        assert!(h.contains("id=\"pause\"") && !h.contains("id=\"arm\"") && h.contains("id=\"stop\""));
        assert!(!h.contains("id=\"compose-off\"") && h.contains("id=\"sends-note\""));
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
        assert!(h.contains("id=\"rf-error\"") && h.contains("pick a profile"), "a server error is shown beside Create");
        assert!(!h.contains("<b>x</b>") && !h.contains("<i>one</i>"), "user/room text is escaped");
        let switch = |h: &str, id: &str| { let at = h.find(&format!("id=\"{id}\"")).unwrap(); h[at..at + h[at..].find('>').unwrap()].to_string() };
        assert!(h.contains("id=\"rf-allow\"") && switch(&h, "rf-allow").contains("aria-checked=\"false\""), "sending is off by default");
        assert!(switch(&h, "rf-makeboard").contains("aria-checked=\"true\"") && h.contains("id=\"rf-boardslug\"") && h.contains("value=\"parliament-room\""), "a board is offered by default");
        f.allow_sends = true;
        let on = render_full(Rail::Ready(groups()), Some("hosted:a"), Pane::Idle, None, Some(f.clone()));
        assert!(switch(&on, "rf-allow").contains("aria-checked=\"true\""));
        // Create is drawn only while the form is valid; otherwise the first problem stands in its place
        assert!(h.contains("id=\"rf-create\"") && !h.contains("id=\"rf-problem\""));
        f.name = "".into();
        let bad = render_full(Rail::Ready(groups()), Some("hosted:a"), Pane::Idle, None, Some(f.clone()));
        assert!(!bad.contains("id=\"rf-create\"") && bad.contains("id=\"rf-problem\"") && bad.contains("Give the room a name."));
        f.name = "x".into();
        f.members.clear();
        let none = render_full(Rail::Ready(groups()), Some("hosted:a"), Pane::Idle, None, Some(f));
        assert!(!none.contains("id=\"rf-create\"") && none.contains("Add at least one member."));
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
        assert!(h.contains("btn reply") && h.contains("btn dismiss") && h.contains("linkbtn jump"));
        assert!(h.contains("reminded 1×"));
        let off = page(lines.clone(), rv(&lines, 0), Some(obs(true))); // sends off
        assert!(off.contains("Needs you (1)") && !off.contains("btn reply") && off.contains("needs sending to be allowed"));
        assert!(off.contains("btn dismiss"), "dismissing never needs send permission");
        let none = page(lines.clone(), crate::readview::build(&lines, Some("m-lead"), "hosted:a", true, 0, 1300.0, &|_| true), Some(obs(false)));
        assert!(!none.contains("id=\"needs-you\"") && !none.contains("Needs you ("), "dismissed asks leave the inbox");
    }

    #[test]
    fn an_explicit_ask_shows_options_as_one_click_replies() {
        let lines = vec![hline(1, "lead", false, "Ask-Owner: Ship Friday or wait? | Ship Friday / Wait", 1000.0)];
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(h.contains("btn pri opt") && h.contains("Ship Friday") && h.contains("marked as a question"));
    }

    #[test]
    fn the_status_strip_answers_whether_you_are_needed_and_lists_decisions() {
        let lines = council();
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(h.contains("id=\"statusbar\"") && h.contains("1 question") && h.contains("waiting for you"), "{h}");
        assert!(h.contains("Chair&#39;s latest verdict") || h.contains("Chair's latest verdict"));
        assert!(h.contains("v-green") && h.contains("go ahead with the edit."));
        let calm = crate::readview::build(&lines[..3], Some("m-lead"), "hosted:a", true, 0, 5000.0, &|_| false);
        let mut o = obs(false);
        o.cards_running = 0;
        let h2 = page(lines[..3].to_vec(), calm, Some(o));
        assert!(h2.contains("Nothing needs you right now") && !h2.contains("id=\"needs-you\""));
        // the observation service has not answered: questions still show and the room can still be opened
        let h3 = page(lines.clone(), rv(&lines, 0), None);
        assert!(h3.contains("id=\"needs-you\"") && h3.contains("id=\"open-transcript\"") && !h3.contains("id=\"pause\""), "{h3}");
    }

    #[test]
    fn long_messages_and_app_rounds_are_collapsed_and_nothing_hostile_leaks() {
        let lines = council();
        let h = tpage(lines.clone(), rv(&lines, 0), None);
        assert!(h.contains("body tx collapsedmsg") && h.contains("Show full message") && h.contains("words"));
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
        let plain = render_all_o(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![line("a", false, "FIRST"), line("b", false, "SECOND")], omitted: None }, None, None, None, HashMap::new(), None, vec![], true, None);
        assert!(plain.find("SECOND").unwrap() < plain.find("FIRST").unwrap(), "the fallback list is newest-first too");
    }

    #[test]
    fn unread_marker_and_room_list_count_render() {
        let lines = council();
        let h = tpage(lines.clone(), rv(&lines, 3), None);
        assert!(h.contains("id=\"newmark\"") && h.contains("New since you last looked (2 messages)"), "first unread council message is seq 5");
        let summary = page(lines.clone(), rv(&lines, 3), Some(obs(false)));
        assert!(summary.contains("id=\"unread\"") && summary.contains("2 new") && summary.contains("id=\"mark-read\""));
        assert!(!h.contains("id=\"filters\"") && !h.contains("fchip"), "the owner never filters the transcript");
        assert!(h.contains("1 question for you"), "the room list says how many questions wait");
        // a room that is not open shows its badge count
        let other = render_read(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Idle, None, None, None, [("hosted:a".to_string(), 3usize)].into());
        assert!(other.contains("3 questions for you"));
        let fresh = page(lines.clone(), rv(&lines, 0), None);
        assert!(!fresh.contains("id=\"newmark\""), "first visit: everything is new, so no marker line");
    }

    #[test]
    fn option_buttons_render_but_nothing_is_confirmed_or_sent_until_clicked() {
        let lines = vec![hline(1, "lead", false, "Ask-Owner: Ship Friday or wait? | Ship Friday / Wait", 1000.0)];
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(h.contains("btn pri opt") && !h.contains("id=\"confirm-box\"") && !h.contains("id=\"confirm-send\""));
    }

    #[test]
    fn the_sent_log_panel_lists_each_app_round_with_why_and_outcome() {
        let mut lines = council();
        lines.push(hline(7, "scout", false, "reply one two", 1190.0));
        let h = observer_page(lines.clone(), Some(rv(&lines, 0)), obs(false));
        // the council fixture has one app round at seq 4 followed by an ask, so it must be listed
        assert!(h.contains("id=\"history-drawer\"") && h.contains("id=\"sent-log\"") && h.contains("What the app sent · 1 round"), "{h}");
        assert!(h.contains("t_5ecd3019") || h.contains("The app asked the council to continue") || h.contains("told the council"));
        assert!(h.contains("repl"), "outcome text is shown");
        let none = observer_page(lines[..3].to_vec(), Some(crate::readview::build(&lines[..3], Some("m-lead"), "hosted:a", true, 0, 1300.0, &|_| false)), obs(false));
        assert!(!none.contains("id=\"sent-log\"") && !none.contains("id=\"history-drawer\""), "no section when the app has sent nothing");
    }

    #[test]
    fn a_read_view_that_does_not_match_the_lines_falls_back_to_the_plain_transcript() {
        let lines = council();
        let mut r = rv(&lines, 0);
        r.rows.pop();
        let h = tpage(lines, r, None);
        assert!(h.contains("long attestation text.") && !h.contains("body tx collapsedmsg"), "plain fallback");
    }

    #[test]
    fn adopt_box_and_mentioned_cards_render_only_when_allowed() {
        let mut o = obs(true);
        o.adopt_ok = true;
        o.mentioned = vec!["t_5ecd3019".into()];
        let h = observer_page(vec![], None, o.clone());
        assert!(h.contains("id=\"adopt-id\"") && h.contains("Named in the room") && h.contains("t_5ecd3019") && h.contains("never edited"));
        assert!(!h.contains("id=\"adopt\""), "the Track button is drawn only once an id is typed");
        o.adopt_ok = false;
        let h = observer_page(vec![], None, o);
        assert!(!h.contains("adopt-id") && !h.contains("Named in the room"));
    }

    #[test]
    fn continue_button_appears_only_when_the_limit_holds() {
        let mut o = obs(false);
        let room = |o: ObserverView| render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(o));
        assert!(!room(o.clone()).contains("continue-rounds"));
        o.rounds_used = 20; // the cap
        let h = room(o.clone());
        assert!(h.contains("id=\"rounds-block\"") && h.contains("id=\"continue-rounds\"") && h.contains("Allow +10 more"));
        o.rounds_cap = None; // "no limit" never shows it
        assert!(!room(o.clone()).contains("continue-rounds"));
        o.limit_hit = true; // unless the daemon is holding the next root
        assert!(room(o.clone()).contains("continue-rounds"));
        o.sends_on = false; // posting off: it can't be raised from here
        let off = room(o);
        assert!(!off.contains("id=\"rounds-continue\"") && off.contains("Posting is off"));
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
        let h = observer_page(vec![], None, obs(true));
        assert!(h.contains("id=\"cards-drawer\"") && h.contains("id=\"link-marker\"") && h.contains("Patch-Parliament-Link"));
        assert!(h.contains("t1 — running") && !h.contains("<i>x</i>"));
    }

    #[test]
    fn compose_and_stop_only_appear_when_sends_are_on() {
        let room = |o: ObserverView| render_with(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, Some(o));
        let off = room(obs(true));
        assert!(!off.contains("id=\"compose\"") && !off.contains("id=\"stop\"") && !off.contains("id=\"send\"") && off.contains("Posting off"));
        assert!(observer_page(vec![], None, obs(true)).contains("pp-app --allow-sends"));
        let on = room(obs(false));
        assert!(on.contains("id=\"compose\"") && on.contains("Write to the room…") && !on.contains("Posting off"));
        assert!(!on.contains("id=\"send\""), "Send is drawn only when there is something to send");
        assert!(observer_page(vec![], None, obs(false)).contains("id=\"stop\""));
    }

    #[test]
    fn no_observer_panel_for_mirror_groups() {
        let h = render(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Ready { lines: vec![], omitted: None });
        assert!(!h.contains("Continuation observer"));
    }

    #[test]
    fn rail_lists_groups_with_source_labels() {
        let h = render(Rail::Ready(groups()), None, Pane::Idle);
        assert!(h.contains("Alpha") && h.contains("Live room"));
        assert!(h.contains("Zed") && h.contains("Read-only copy"));
        assert!(h.contains("Pick a room."));
    }

    #[test]
    fn rail_failure_is_visible_not_blank() {
        let h = render(Rail::Failed("boom".into()), None, Pane::Idle);
        assert!(h.contains("Cannot reach Hermes: boom"));
    }

    #[test]
    fn mirror_pane_shows_readonly_banner_and_omitted() {
        let lines = vec![line("You", true, "hi **there**")];
        let room = render(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Ready { lines: lines.clone(), omitted: Some(5) });
        assert!(room.contains("read-only copy") && room.contains("At least 5 earlier messages") && room.contains("id=\"import-room\""));
        let h = render_all_o(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Ready { lines, omitted: Some(5) }, None, None, None, HashMap::new(), None, vec![], true, None);
        assert!(h.contains("Read-only view of a Desktop bot group"));
        assert!(h.contains("At least 5 earlier messages"));
        assert!(h.contains("<strong>there</strong>"));
        assert!(h.contains(&fmt_time(3_600.0 * 14.0 + 300.0)) && !h.contains(" UTC\""), "device-local DD-MM-YYYY HH:MM, no UTC label");
        assert!(h.contains("class=\"msg user\""));
    }

    #[test]
    fn hosted_pane_has_no_readonly_banner() {
        let h = render(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![line("snape", false, "x")], omitted: None });
        assert!(!h.contains("Read-only view") && !h.contains("read-only copy"));
        assert!(h.contains("room sel"));
    }

    #[test]
    fn hostile_message_text_cannot_inject_markup() {
        let h = render(Rail::Ready(groups()), Some("hosted:a"),
            Pane::Ready { lines: vec![line("evil", false, "<script>alert(1)</script><img src=x onerror=1>")], omitted: None });
        assert!(!h.contains("<script>") && !h.contains("<img"));
    }

    #[test]
    fn empty_transcript_says_so() {
        let h = render_all_o(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: vec![], omitted: None }, None, None, None, HashMap::new(), None, vec![], true, None);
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
        assert!(h.contains("id=\"open-transcript\"") && h.contains("7 messages"), "{}", h.find("open-transcript").map(|i| h[i..i + 200].to_string()).unwrap_or_default());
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
        assert!(!off.contains("id=\"briefing-ask\"") && !off.contains("id=\"briefing-why\""), "posting off is said by the tag, not repeated");
        let nochair = { let mut o = obs(false); o.chair = None; let l = council(); render_all(Rail::Ready(groups()), Some("hosted:a"), Pane::Ready { lines: l.clone(), omitted: None }, Some(o), None, Some(crate::readview::build(&l[..1], None, "hosted:a", true, 0, 1300.0, &|_| false)), HashMap::new(), None, vec![]) };
        assert!(!nochair.contains("id=\"briefing-ask\"") && nochair.contains("No Chair is known"));
        let held = go(Some(obs(false)), vec![crate::readview::stalled_view("retry", "dtask:x", None)]);
        assert!(!held.contains("id=\"briefing-ask\"") && held.contains("holding this room"));
        let mirror = render_all(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Ready { lines: lines.clone(), omitted: None }, Some(obs(false)), None, Some(crate::readview::build(&lines_to_mirror(&lines), None, "mirror:id:z", false, 0, 9e9, &|_| false)), HashMap::new(), None, vec![]);
        assert!(!mirror.contains("id=\"briefing-ask\"") && mirror.contains("read-only copy"));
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

    /// PP_DUMP_DIR=/dir cargo test -p pp-app dump_states -- --ignored   (visual check of the real DOM + CSS in a browser)
    #[test]
    #[ignore]
    fn dump_states() {
        let Ok(dir) = std::env::var("PP_DUMP_DIR") else { return };
        let wrap = |h: String| format!("<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><style>{CSS}</style>{h}");
        let lines = council();
        let read = rv(&lines, 3);
        let put = |name: &str, h: String| std::fs::write(format!("{dir}/{name}.html"), wrap(h)).unwrap();
        put("needs", page(lines.clone(), read.clone(), Some(obs(false))));
        put("transcript", tpage(lines.clone(), read.clone(), Some(obs(false))));
        put("observer", observer_page(lines.clone(), Some(read.clone()), obs(false)));
        let mut o = obs(false);
        o.member_trouble = vec![pp_daemon::service::MemberTroubleStatus { member: "forge".into(), cause: "out of credits or quota".into(), advice: "Switch this member's profile to a model that has quota.".into(), persistent: true, failures: 3, since_at: 0.0, last_error: "402 payment required".into() }];
        o.trouble_held = true;
        let calm = crate::readview::build(&lines[..3], Some("m-lead"), "hosted:a", true, 0, 5000.0, &|_| false);
        put("trouble", page(lines[..3].to_vec(), calm, Some(o)));
        put("list", render(Rail::Ready(groups()), None, Pane::Idle));
        put("mirror", render(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Ready { lines: vec![line("You", true, "hi")], omitted: Some(5) }));
        put("offline", render_engine(Some("Hermes engine stopped (exited (signal: 9)) — restarting, attempt 1…".into())));
        let mut f = crate::roomform::RoomForm::blank(vec![pp_hermes::groups::ProfileInfo { name: "forge".into(), display_name: "Forge".into(), model: "qwen".into() }]);
        f.name = "Docs sweep".into();
        put("form", render_full(Rail::Ready(groups()), Some("hosted:a"), Pane::Idle, None, Some(f)));
        TEST_REMOVE.with(|r| *r.borrow_mut() = Some(RemoveForm { room_id: "pp-a-1".into(), name: "Alpha".into(), members: 6, messages: 40, armed: true, cards_running: 1, sends_on: true, typed: String::new(), busy: false, error: None }));
        put("remove", observer_page(lines.clone(), Some(read), obs(false)));
        TEST_REMOVE.with(|r| *r.borrow_mut() = None);
    }

    /// The motion system is a stylesheet contract: every animation exists, only cheap properties move,
    /// nothing is long except the loading dots, and reduced-motion switches all of it off.
    #[test]
    fn motion_is_defined_cheap_short_and_switched_off_for_reduced_motion() {
        let css = include_str!("../assets/app.css");
        let defined: Vec<&str> = css.split("@keyframes ").skip(1).filter_map(|r| r.split(['{', ' ']).next()).collect();
        assert!(defined.len() >= 8, "{defined:?}");
        // every `animation:` / `animation-name:` value names a defined keyframe (or none)
        for decl in css.split("animation:").skip(1) {
            let first = decl.trim_start().split([' ', ';', '}', ',', '!']).next().unwrap();
            assert!(first == "none" || defined.contains(&first), "unknown keyframes '{first}'");
        }
        // the reduced-motion block turns animation and transition off for everything
        let rm = css.split("prefers-reduced-motion:reduce").nth(1).expect("reduced-motion block");
        assert!(rm.contains("animation:none!important") && rm.contains("transition:none!important"));
        // design rule: no shadows or blurs (the select chevron's hard-stop gradient is a drawing, not a fade)
        for bad in ["box-shadow", "text-shadow", "blur("] {
            assert!(!css.contains(bad), "{bad} is not part of the style");
        }
        // keyframes only move transform / opacity / clip-path / colours
        for kf in css.split("@keyframes ").skip(1) {
            let body = kf.lines().next().unwrap();
            for prop in ["width", "height", "top:", "left:", "margin", "padding"] {
                assert!(!body.contains(prop), "keyframes must not animate {prop}: {body}");
            }
        }
        // durations: tokens are 0.12 / 0.2 / 0.32 s; the only 1+ s animation is the loading loop
        assert!(css.contains("--t-fast:.12s") && css.contains("--t:.2s") && css.contains("--t-slow:.32s"));
        let long: Vec<&str> = css.lines().filter(|l| l.contains("animation:") && (l.contains(" 1.2s") || l.contains(" 1s") || l.contains(" 2s"))).collect();
        assert!(long.len() == 1 && long[0].contains("pulse"), "{long:?}");
    }

    #[test]
    fn a_new_page_notice_and_state_sentence_are_fresh_nodes_so_their_entrance_plays() {
        // the page container carries the .page class the entrance targets
        let lines = council();
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(h.contains("class=\"page\"") && h.contains("class=\"stack\""));
        let t = tpage(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(t.contains("class=\"page\"") && t.contains("class=\"log\""));
    }

    #[test]
    fn removing_a_room_is_offered_for_hosted_rooms_only_and_needs_the_typed_name() {
        let lines = council();
        let hosted = |remove: Option<RemoveForm>| {
            TEST_REMOVE.with(|r| *r.borrow_mut() = remove);
            let h = observer_page(lines.clone(), Some(rv(&lines, 0)), obs(false));
            TEST_REMOVE.with(|r| *r.borrow_mut() = None);
            h
        };
        let h = hosted(None);
        assert!(h.contains("id=\"remove-room\"") && !h.contains("id=\"remove-box\""), "a quiet link, no confirmation yet");
        let mut f = RemoveForm { room_id: "pp-a-1".into(), name: "Alpha <b>".into(), members: 6, messages: 40, armed: true, cards_running: 1, sends_on: true, typed: String::new(), busy: false, error: None };
        let h = hosted(Some(f.clone()));
        assert!(h.contains("id=\"remove-box\"") && h.contains("6 members") && h.contains("cannot be undone") && h.contains("currently armed") && h.contains("1 linked card is still running"));
        assert!(!h.contains("id=\"remove-confirm\""), "the confirm button is not drawn until the name is typed");
        assert!(!h.contains("Alpha <b>"), "the room name is escaped");
        f.typed = "Alpha <b>".into();
        assert!(hosted(Some(f.clone())).contains("id=\"remove-confirm\""), "drawn once the exact name is typed");
        f.busy = true;
        assert!(!hosted(Some(f.clone())).contains("id=\"remove-confirm\"") && hosted(Some(f.clone())).contains("Removing…"));
        f.busy = false;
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
    use pp_contracts::GroupSource;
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
    use pp_contracts::GroupSource;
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
        let groups = vec![GroupSummary { key: "hosted:a".into(), name: "A".into(), source: GroupSource::Hosted, members: 2, omitted: None }];
        let h = super::tests::render_all_o(Rail::Ready(groups), Some("hosted:a"), Pane::Ready { lines, omitted: None }, None, None, None, HashMap::new(), None, vec![], true, None);
        let dt = t.elapsed();
        eprintln!("2000 msgs -> {} KiB html in {:?}", h.len() / 1024, dt);
        assert!(h.matches("class=\"msg").count() == 2000);
        assert!(dt < std::time::Duration::from_secs(3), "too slow: {dt:?}");
    }

}
