use crate::markdown;
use crate::observer_view::{Disarm, ObserverView};
use crate::phase::{self, PaneKind, Phase, PhaseIn};
use crate::readview::{
    ask_state, option_reply_text, rule_briefing, AskState, AskView, ReadView, StalledView,
};
use crate::roomform::{self, FormEvent, RoomForm, Source};
use crate::roomremove::RemoveForm;
use dioxus::prelude::*;
use pp_contracts::{GroupSummary, Line};
use std::collections::HashMap;

/// Courier Prime subset (OFL, base64) + the Nous Alt stylesheet (generated from design/nous-alt/src.html by
/// design/nous-alt/tools/gen-app-css.py). See design/nous-alt/DESIGN.md.
pub const CSS: &str = concat!(
    include_str!("../assets/fonts.css"),
    include_str!("../assets/app.css")
);

/// The icon sprite (24 px grid, 2 px stroke, currentColor); every icon is `<use href="#i-name">`.
pub const ICONS: &str = include_str!("../assets/icons.svg");

/// `DD-MM-YYYY HH:MM` in the DEVICE's time zone (daylight saving applied for that date). CLI output and tooltips.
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
    chrono::Local
        .timestamp_opt(secs as i64, 0)
        .single()
        .map(|t| t.format("%d-%m-%Y %H:%M:%S %:z").to_string())
        .unwrap_or_default()
}

/// What people read: today "15:22", any other day "3 Nov 15:22" (device time zone).
pub fn fmt_when_at(secs: f64, now: f64) -> String {
    use chrono::TimeZone;
    let (Some(t), Some(n)) = (
        chrono::Local.timestamp_opt(secs as i64, 0).single(),
        chrono::Local.timestamp_opt(now as i64, 0).single(),
    ) else {
        return "—".into();
    };
    if t.date_naive() == n.date_naive() {
        t.format("%H:%M").to_string()
    } else {
        t.format("%-d %b %H:%M").to_string()
    }
}

pub fn fmt_when(secs: f64) -> String {
    fmt_when_at(secs, now_secs())
}

/// What the transcript pane shows. Pure data so it can be rendered (and tested) without Hermes.
#[derive(Clone, PartialEq)]
pub enum Pane {
    Idle,
    Loading,
    Failed(String),
    Ready {
        lines: Vec<Line>,
        omitted: Option<u64>,
    },
}

#[derive(Clone, PartialEq)]
pub enum Rail {
    Starting,
    Failed(String),
    Ready(Vec<GroupSummary>),
}

/// The screens of a room. `Room` is the field (a question or a problem owns the whole screen) while something needs
/// the owner, and the conversation otherwise; `Chat` forces the conversation.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    /// The room's home (the summary). Everything else is opened from here.
    #[default]
    Room,
    /// The conversation.
    Chat,
    /// What needs the owner: questions and problems.
    Field,
    /// The tasks autopilot follows.
    Tasks,
    /// Autopilot's own page.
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
    /// Open "Delete room" confirmation (hosted rooms only).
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
    /// Skip a stuck task (`true`) or wait for it again (`false`).
    pub on_release_card: EventHandler<(String, bool)>,
    /// The action the owner just started, if it is still running or has just finished.
    #[props(default)]
    pub doing: Option<Doing>,
    /// Answer a question with one of its options, at once.
    pub on_answer: EventHandler<(i64, String)>,
    /// Ask the Chair (given by name) for a plain-language update now.
    pub on_request_briefing: EventHandler<String>,
    /// Open this page first (tests and deep links).
    #[props(default)]
    pub open_page: Page,
    /// How many of the newest messages / tasks to show at first (tests); 0 = the usual PAGE.
    #[props(default)]
    pub open_shown: usize,
    /// The Kanban created with this room (pre-selected in the Start picker).
    #[props(default)]
    pub default_board: String,
}

fn plural(n: usize, w: &str) -> String {
    format!("{n} {w}{}", if n == 1 { "" } else { "s" })
}

/// Seconds since the epoch, for ages shown next to the summary.
fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn mins(secs: i64) -> String {
    if secs < 90 {
        format!("{secs} s")
    } else {
        format!("{} min", secs / 60)
    }
}

/// First member whose label says "chair" (explicit pick always wins; empty = no Chair).
pub fn default_chair(members: &[(String, String)]) -> String {
    members
        .iter()
        .find(|(_, l)| l.to_lowercase().contains("chair"))
        .map(|(id, _)| id.clone())
        .unwrap_or_default()
}

// ───────────────────────────── small pieces ─────────────────────────────

/// An icon from the sprite. Decorative: hidden from screen readers (the button carries the name).
fn ic(name: &str, size: &str) -> Element {
    let cls = if size.is_empty() {
        "ic".to_string()
    } else {
        format!("ic {size}")
    };
    let inner = format!("<use href=\"#i-{name}\"/>");
    rsx! { svg { class: "{cls}", "aria-hidden": "true", "focusable": "false", dangerous_inner_html: "{inner}" } }
}

/// The icon for a phase and the tone of its block (`acc` / `red` / ``).
fn phase_icon(p: Phase) -> &'static str {
    match p {
        Phase::Mirror => "lock",
        Phase::Offline => "plug",
        Phase::Loading | Phase::Working => "loader",
        Phase::Failed => "alert",
        Phase::Holding => "hold",
        Phase::Trouble => "user-off",
        Phase::Needs => "ask",
        Phase::Stuck => "hourglass",
        Phase::RoundsFull => "rounds",
        Phase::Fulfilled => "done",
        Phase::Stopped => "stop",
        Phase::Paused => "pause",
        Phase::Off => "power",
        Phase::Quiet => "moon",
    }
}

fn phase_tone(p: Phase) -> &'static str {
    match p {
        Phase::Needs | Phase::RoundsFull => "acc",
        Phase::Holding | Phase::Trouble | Phase::Stuck | Phase::Failed | Phase::Offline => "red",
        _ => "",
    }
}

/// The state word for the open room. Autopilot calls it Quiet when no task card runs, but while messages are
/// still arriving the room is busy, so say Working rather than Quiet.
fn state_word(d: &D, p: &ViewProps) -> String {
    let talking = p.observer.is_some()
        && p.read
            .as_ref()
            .and_then(|r| r.quiet_secs)
            .is_some_and(|s| s < 180);
    if d.ph == Phase::Quiet && talking {
        "Working".into()
    } else {
        phase::blurb(d.ph, d.asks)
    }
}

/// The one short sentence under the state word, only where it tells the owner what is wrong or what to do.
fn sentence_text(
    ph: Phase,
    o: Option<&ObserverView>,
    asks: usize,
    omitted: Option<u64>,
    quiet_secs: Option<i64>,
) -> Option<String> {
    let o_default = ObserverView::default();
    let has_observer = o.is_some();
    let o = o.unwrap_or(&o_default);
    match ph {
        Phase::Mirror => Some(match omitted {
            Some(n) => format!("A copy of a Desktop group. You can look, not write. At least {n} earlier messages are missing."),
            None => "A copy of a Desktop group. You can look, not write.".to_string(),
        }),
        Phase::Loading => None,
        Phase::Failed => Some("Tap the room to try again.".into()),
        Phase::Offline => Some("Hermes is off. You can read, not send.".into()),
        Phase::Holding => {
            let n = o.native_pending.iter().filter(|(k, _)| k == "retry").count();
            Some(if n > 0 && n == o.native_pending.len() { format!("{} Choose how to go on.", if n == 1 { "1 turn did not run.".to_string() } else { format!("{n} turns did not run.") }) } else { "Hermes needs your OK.".to_string() })
        }
        Phase::Trouble => {
            let who = o.member_trouble.iter().find(|m| m.persistent).or(o.member_trouble.first()).map_or("A member".to_string(), |m| format!("{}: {}", m.member, m.cause));
            Some(format!("{who}. Fix it, then continue."))
        }
        Phase::Needs => Some(format!("{} for you.", plural(asks, "question"))),
        Phase::Stuck => Some(format!("{} stuck.", if o.stuck_work.len() == 1 { "1 task is".to_string() } else { format!("{} tasks are", o.stuck_work.len()) })),
        Phase::RoundsFull => Some(format!("{} of {} rounds used. Add more to keep going.", o.rounds_used, o.rounds_cap.unwrap_or(0))),
        Phase::Fulfilled => Some("The Chair says the job is done.".into()),
        Phase::Stopped => Some("You stopped the council.".into()),
        Phase::Paused | Phase::Off | Phase::Working => None,
        Phase::Quiet if !has_observer => Some("You can still read the room.".into()),
        Phase::Quiet => Some(match quiet_secs {
            None => "No messages yet.".to_string(),
            Some(s) if s < 180 => "The council is talking.".to_string(),
            Some(_) => "Nothing for you to do.".to_string(),
        }),
    }
}

/// A filled block: an icon cell (its tone says what kind of thing this is) and a filled body.
#[component]
fn Blk(
    icon: String,
    k: Option<String>,
    tone: Option<String>,
    id: Option<String>,
    class: Option<String>,
    children: Element,
) -> Element {
    let tone = tone.unwrap_or_default();
    let class = class.unwrap_or_default();
    rsx! {
        div { class: "blk {class}", id: id,
            span { class: "cell {tone}", {ic(&icon, "m")} }
            div { class: "body",
                if let Some(k) = k { span { class: "k", "{k}" } }
                span { {children} }
            }
        }
    }
}

/// Segmented meter: `n` cells, the first `on` filled (a bar when there are too many to draw).
fn segs(n: usize, on: usize, full: bool) -> Element {
    if n > 30 {
        let pct = (on * 100).checked_div(n).unwrap_or(0);
        return rsx! { div { class: "tr", "aria-hidden": "true", i { style: "width:{pct}%" } } };
    }
    let cls = if full { "segs full" } else { "segs" };
    rsx! { div { class: "{cls}", "aria-hidden": "true", for i in 0..n { i { key: "{i}", class: if i < on { "on" } else { "" } } } } }
}

#[component]
fn NoticeBar(notice: Option<String>, on_dismiss: EventHandler<()>) -> Element {
    rsx! {
        if let Some(n) = notice {
            // keyed by its text: a new message is a new node, so it arrives (flash + drop) instead of changing silently
            for k in [n.clone()] {
                div { key: "{k}", class: "noticebar", id: "notice", role: "status",
                    span { "{n}" }
                    button { class: "ib", id: "notice-dismiss", "aria-label": "Close", title: "Close", onclick: move |_| on_dismiss.call(()), {ic("x", "")} }
                }
            }
        }
    }
}

// ───────────────────────────── long lists: the newest few, older on request ─────────────────────────────

/// A long list (the conversation, the tasks) shows this many of its newest items, and this many more per press.
pub const PAGE: usize = 5;

/// Where the shown part of a list starts: the newest `shown` items, widened to include `must_show` (an item the owner jumped to).
fn window_from(total: usize, shown: usize, must_show: Option<usize>) -> usize {
    let start = total.saturating_sub(shown.max(PAGE));
    must_show.map_or(start, |i| start.min(i))
}

/// The bar at the top of a list that brings in older items. It sits in the flow: it scrolls away with the list and never sticks.
#[component]
fn MoreButton(id: String, hidden: usize, on_more: EventHandler<()>) -> Element {
    let n = hidden.min(PAGE);
    rsx! {
        button { class: "btn more", id: "{id}", onclick: move |_| on_more.call(()), {ic("plus", "m")} span { "Show {n} more" } }
    }
}

// ───────────────────────────── actions in progress ─────────────────────────────

/// What an action is about. The screen that owns the buttons swaps them for the action's progress.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Stalled(String),
    Stuck(String),
    Trouble,
    Rounds,
    Ask(i64),
    Briefing,
    /// Start, Pause, Continue, Stop, Check now, Add task.
    Autopilot,
    /// "Wait again" on a skipped turn.
    Skipped,
}

/// An action the owner started. A click does the thing at once; from then on the screen shows this instead of the question and its buttons.
#[derive(Clone, Debug, PartialEq)]
pub struct Doing {
    pub id: u64,
    pub target: Target,
    /// One or two words: "Trying again".
    pub title: String,
    /// One short sentence: what is happening now, or what happened.
    pub text: String,
    /// The result is in (no moving bar).
    pub done: bool,
}

fn doing_is<'a>(d: &'a Option<Doing>, t: &Target) -> Option<&'a Doing> {
    d.as_ref().filter(|d| &d.target == t)
}

/// The whole field is the action's progress.
#[component]
fn DoingField(d: Doing) -> Element {
    rsx! {
        section { class: "fitem c doing", id: "doing", role: "status", "aria-live": "polite",
            div { class: "cap", if d.done { "Done" } else { "Working" } }
            div { class: "big", "{d.title}" }
            if !d.done { div { class: "meter run", "aria-hidden": "true", div { class: "tr", i {} } } }
            p { "{d.text}" }
        }
    }
}

/// The action's progress as a filled block (inside a list, a page or a strip).
fn doing_blk(d: &Doing) -> Element {
    rsx! {
        div { class: "sec",
            Blk { icon: if d.done { "check" } else { "loader" }, tone: "acc", id: "doing", "{d.title}. {d.text}" }
            if !d.done { div { class: "meter run", "aria-hidden": "true", div { class: "tr", i {} } } }
        }
    }
}

/// The answer column of a question: the options as bars, then Reply / Ignore / See message as three equal tiles.
/// An option sends that answer at once; the field then shows the progress instead of these buttons.
#[component]
fn AskActions(
    ask: AskView,
    can_reply: bool,
    on_reply: EventHandler<String>,
    on_answer: EventHandler<(i64, String)>,
    on_dismiss: EventHandler<i64>,
    on_jump: EventHandler<i64>,
) -> Element {
    let a = ask;
    rsx! {
        if can_reply {
            for (n, o) in a.options.clone().into_iter().enumerate() {
                button { class: "btn pri opt", key: "{n}-{o}", onclick: { let (o, who, q, seq) = (o.clone(), a.asker.clone(), a.question.clone(), a.seq); move |_| on_answer.call((seq, option_reply_text(&who, &q, &o))) },
                    span { "{o}" }
                    {ic("fwd", "m")}
                }
            }
        }
        div { class: "ic3",
            if can_reply {
                button { class: "icap reply", "aria-label": "Reply", onclick: { let who = a.asker.clone(); move |_| on_reply.call(format!("Re {who}: ")) }, {ic("reply", "")} span { class: "cap", "Reply" } }
            }
            button { class: "icap dismiss", "aria-label": "Ignore", onclick: { let s = a.seq; move |_| on_dismiss.call(s) }, {ic("x", "")} span { class: "cap", "Ignore" } }
            button { class: "icap jump", "aria-label": "See message", onclick: { let s = a.seq; move |_| on_jump.call(s) }, {ic("jump", "")} span { class: "cap", "See message" } }
        }
    }
}

/// "Reminded 1×", "marked question", "from the Chair": what the owner can know about why this is a question.
fn ask_caps(a: &AskView) -> Element {
    rsx! {
        if a.reminders > 0 || a.explicit || a.from_briefing {
            div { class: "caps",
                if a.reminders > 0 { span { class: "cap", "asked again {a.reminders}×" } }
                if a.explicit { span { class: "cap", "marked question" } }
                if a.from_briefing { span { class: "cap", id: "from-briefing", title: "The Chair thinks only you can decide this.", "from the Chair" } }
            }
        }
    }
}

// ───────────────────────────── derived state ─────────────────────────────

/// Everything the screens need that follows from the props (pure; the same inputs always give the same screen).
struct D {
    is_mirror: bool,
    is_hosted: bool,
    ready: bool,
    offline: bool,
    ph: Phase,
    room_name: String,
    asks: usize,
    /// Writing to this room is possible right now (allowed, engine up, room open).
    sends_on: bool,
    can_reply: bool,
    omitted: Option<u64>,
    /// Something owns the screen: a stalled turn, failing members, a question, stuck work or a used-up round limit.
    blocking: bool,
    /// How many separate things need the owner (the number on the room list).
    items: usize,
    trouble_shown: bool,
    cap_hit: bool,
}

fn derive(p: &ViewProps) -> D {
    let is_mirror = p
        .selected
        .as_deref()
        .is_some_and(|k| k.starts_with("mirror:"));
    let is_hosted = p
        .selected
        .as_deref()
        .is_some_and(|k| k.starts_with("hosted:"));
    let groups: &[GroupSummary] = match &p.rail {
        Rail::Ready(g) => g,
        _ => &[],
    };
    let room_name = p
        .selected
        .as_ref()
        .and_then(|k| groups.iter().find(|g| &g.key == k))
        .map(|g| g.name.clone())
        .unwrap_or_default();
    let pane_kind = match &p.pane {
        Pane::Loading => PaneKind::Loading,
        Pane::Failed(_) => PaneKind::Failed,
        _ => PaneKind::Ready,
    };
    let offline = p.engine.is_some();
    let asks = p.read.as_ref().map_or(0, |r| r.asks.len());
    let ph = if is_mirror {
        if pane_kind == PaneKind::Ready {
            Phase::Mirror
        } else {
            phase::phase(&PhaseIn {
                pane: pane_kind,
                ..PhaseIn::mirror()
            })
        }
    } else {
        match &p.observer {
            Some(o) => phase::phase(&PhaseIn::hosted(o, asks, pane_kind, offline)),
            // the observation service has not answered (yet): the room can still be read, and questions still show
            None if pane_kind == PaneKind::Ready && p.read.is_some() => {
                if asks > 0 {
                    Phase::Needs
                } else {
                    Phase::Quiet
                }
            }
            None => {
                if pane_kind == PaneKind::Ready {
                    Phase::Loading
                } else {
                    phase::phase(&PhaseIn {
                        pane: pane_kind,
                        ..PhaseIn::mirror()
                    })
                }
            }
        }
    };
    let ready =
        pane_kind == PaneKind::Ready && !matches!(p.pane, Pane::Idle) && ph != Phase::Loading;
    let o = p.observer.as_ref();
    let sends_on = is_hosted && o.is_some_and(|o| o.sends_on) && !offline && ready;
    let can_reply = o.is_some_and(|o| o.sends_on) && !offline;
    let omitted = match &p.pane {
        Pane::Ready { omitted, .. } => *omitted,
        _ => None,
    };
    let trouble_shown =
        o.is_some_and(|o| o.armed && o.trouble_held && !o.member_trouble.is_empty());
    let cap_hit = o.is_some_and(|o| {
        o.armed && (o.limit_hit || o.rounds_cap.is_some_and(|c| o.rounds_used as u32 >= c))
    });
    let stuck = o.is_some_and(|o| !o.stuck_work.is_empty());
    let pending = !p.stalled.is_empty();
    let blocking = is_hosted && ready && (pending || trouble_shown || asks > 0 || stuck || cap_hit);
    let items = p.stalled.len()
        + usize::from(trouble_shown)
        + asks
        + usize::from(stuck)
        + usize::from(cap_hit);
    D {
        is_mirror,
        is_hosted,
        ready,
        offline,
        ph,
        room_name,
        asks,
        sends_on,
        can_reply,
        omitted,
        blocking,
        items,
        trouble_shown,
        cap_hit,
    }
}

/// The screen a room opens on: the field while something needs the owner, the conversation otherwise.
fn screen_of(page: Page, d: &D, p: &ViewProps) -> Page {
    if !(d.is_hosted && d.ready) {
        return Page::Chat;
    }
    match page {
        Page::Observer if p.observer.is_some() => Page::Observer,
        Page::Tasks if p.observer.is_some() => Page::Tasks,
        Page::Chat => Page::Chat,
        Page::Field if d.blocking => Page::Field,
        _ if p.read.is_some() => Page::Room,
        _ => Page::Chat,
    }
}

// ───────────────────────────── strips shared by the field and the chat ─────────────────────────────

fn strips(
    p: &ViewProps,
    d: &D,
    in_field: bool,
    on_ignore: EventHandler<(String, bool)>,
) -> Element {
    let o = p.observer.as_ref();
    let held_shown_in_field = in_field && d.trouble_shown;
    let ignored: Vec<String> = o.map(|o| o.native_ignored.clone()).unwrap_or_default();
    rsx! {
        if d.is_mirror {
            div { class: "strip", {ic("lock", "m")} div { class: "grow", {sentence_text(Phase::Mirror, None, 0, d.omitted, None).unwrap_or_default()} } }
        }
        if d.is_hosted && d.ready {
            if !ignored.is_empty() {
                if let Some(dg) = doing_is(&p.doing, &Target::Skipped) {
                    {doing_blk(dg)}
                } else {
                    div { class: "strip", id: "ignored-note",
                        div { class: "grow", "Skipping {plural(ignored.len(), \"turn\")}." }
                        button { class: "btn mini", id: "unignore", onclick: { let t = ignored[0].clone(); move |_| on_ignore.call((t.clone(), false)) }, {ic("hold", "m")} span { "Wait again" } }
                    }
                }
            }
            if o.is_some_and(|o| o.armed && o.ownership_unverified) {
                div { class: "strip red", id: "owner-unverified", {ic("lock", "m")}
                    div { class: "grow", b { "Not in charge." } " Another copy of this app may be in charge. Nothing is sent from here." }
                }
            }
            if let (Some(o), false) = (o, held_shown_in_field) {
                if !o.member_trouble.is_empty() {
                    div { class: "strip red", id: "member-trouble", {ic("user-off", "m")}
                        div { class: "grow",
                            b { "Problem with a member" }
                            for m in o.member_trouble.clone() {
                                div { class: "sitem", key: "{m.member}", id: "trouble-{m.member}",
                                    b { "{m.member} — {m.cause}" } br {}
                                    "{plural(m.failures as usize, \"turn\")} failed in a row" if m.since_at > 0.0 { " · since {fmt_when(m.since_at)}" } br {}
                                    "{m.advice}"
                                    if !m.last_error.is_empty() { br {} span { class: "mono", title: "As reported by Hermes", "“{m.last_error}”" } }
                                }
                            }
                            if o.armed && o.trouble_held { p { id: "trouble-held", "No new rounds until this is fixed. Chat still works." } }
                        }
                    }
                }
            }
            if let Some(r) = p.read.as_ref().filter(|r| r.mentions > 0) {
                div { class: "strip", id: "tagged", {ic("at", "m")} div { class: "grow", "Mentioned you {plural(r.mentions, \"time\")}." } }
            }
        }
    }
}

// ───────────────────────────── the field: a question or a problem owns the screen ─────────────────────────────

/// Turns Hermes did not run (or an approval only Hermes can give), as ONE card with the choice spelled out. Both choices act at once.
#[component]
fn StalledGroup(
    items: Vec<StalledView>,
    can_reply: bool,
    up: bool,
    on_retry: EventHandler<String>,
    on_ignore: EventHandler<(String, bool)>,
) -> Element {
    let retry: Vec<StalledView> = items.iter().filter(|s| s.can_retry).cloned().collect();
    let other: Vec<StalledView> = items.iter().filter(|s| !s.can_retry).cloned().collect();
    let n = retry.len();
    let big = if n == 1 {
        "1 turn did not run".to_string()
    } else {
        format!("{n} turns did not run")
    };
    let skip_ids: Vec<String> = retry.iter().map(|s| s.task_id.clone()).collect();
    let again_ids = skip_ids.clone();
    let (them, again) = if n == 1 {
        ("that turn", "it")
    } else {
        ("those turns", "them")
    };
    rsx! {
        if n > 0 && up {
            section { class: "fitem r", id: "stalled",
                div { class: "cap", "Your call" }
                div { class: "big", "{big}" }
                p { "The council is paused until you choose. Nothing is broken." }
                for s in retry.clone() {
                    div { class: "sitem", key: "{s.task_id}",
                        p { id: "stalled-{s.task_id}", "{s.text}" }
                        if s.at > 0.0 { div { class: "cap", title: "{fmt_time_full(s.at)}", "since {fmt_when(s.at)}" } }
                    }
                }
                div { class: "bars push",
                    button { class: "btn pri", id: "ignore", onclick: move |_| { for t in skip_ids.clone() { on_ignore.call((t, true)); } }, {ic("skip", "m")} span { "Carry on" } }
                    if can_reply {
                        button { class: "btn", id: "retry", onclick: move |_| { for t in again_ids.clone() { on_retry.call(t); } }, {ic("refresh", "m")} span { "Run again" } }
                    }
                }
                p { class: "small", "Carry on: the council goes on without {them}. Run again: Hermes tries {again} once more." }
            }
        }
        if n > 0 && !up {
            section { class: "fitem r", id: "stalled",
                div { class: "cap", "Hermes is off" }
                div { class: "big", "{big}" }
                p { "Start Hermes again. Then you can choose here." }
            }
        }
        if !other.is_empty() {
            section { class: "fitem r", id: if n == 0 { Some("stalled".to_string()) } else { None },
                div { class: "cap", "Your call" }
                div { class: "big", "Hermes needs your OK" }
                p { "The council cannot go on until you give it. This app cannot give it for you." }
                ol { class: "steps",
                    li { "Open Hermes Desktop." }
                    li { "Open this room." }
                    li { "Tap OK on the waiting item." }
                }
                p { class: "small", "The council goes on by itself right after." }
            }
        }
    }
}

#[component]
fn FieldScreen(
    p: ViewProps,
    go: EventHandler<Page>,
    jump: EventHandler<i64>,
    reply: EventHandler<String>,
) -> Element {
    let d = derive(&p);
    let o = p.observer.clone();
    let asks: Vec<AskView> = p.read.as_ref().map(|r| r.asks.clone()).unwrap_or_default();
    let stuck = o.as_ref().map(|o| o.stuck_work.clone()).unwrap_or_default();
    // red only while a problem is still showing its buttons: once an action takes it over, the screen calms down
    let first_tone_red = p
        .stalled
        .iter()
        .any(|s| doing_is(&p.doing, &Target::Stalled(s.task_id.clone())).is_none())
        || (d.trouble_shown && doing_is(&p.doing, &Target::Trouble).is_none());
    let tone = if first_tone_red || (asks.is_empty() && !d.cap_hit && !stuck.is_empty()) {
        "r"
    } else {
        "c"
    };
    let on_ignore = p.on_ignore_task;
    let on_retry = p.on_retry_task;
    let on_release = p.on_release_card;
    let on_resume = p.on_resume_members;
    let on_continue = p.on_continue;
    let on_answer = p.on_answer;
    let on_dismiss = p.on_dismiss;
    let n_asks = asks.len();
    let sentence = sentence_text(d.ph, o.as_ref(), d.asks, d.omitted, None);
    let more_than_one = d.items > 1;
    rsx! {
        div { class: "bar fbar {tone}",
            button { class: "ib back", id: "back-home", "aria-label": "Home", title: "Home", onclick: move |_| go.call(Page::Room), {ic("back", "")} }
            div { class: "ttl", span { class: "cap", "{d.room_name}" } if more_than_one { span { class: "cap", "{d.items} need you" } } }
        }
        NoticeBar { notice: p.notice.clone(), on_dismiss: p.on_dismiss_notice }
        div { class: "scroll fscroll", id: "statusbar",
            if !p.stalled.is_empty() {
                if let Some(dg) = p.stalled.iter().rev().find_map(|s| doing_is(&p.doing, &Target::Stalled(s.task_id.clone()))) {
                    DoingField { d: dg.clone() }
                } else {
                    StalledGroup { items: p.stalled.clone(), can_reply: d.can_reply, up: !d.offline, on_retry, on_ignore }
                }
            }
            if d.trouble_shown && doing_is(&p.doing, &Target::Trouble).is_some() {
                DoingField { d: doing_is(&p.doing, &Target::Trouble).cloned().unwrap_or_else(|| unreachable!()) }
            } else if d.trouble_shown {
                if let Some(o) = o.clone() {
                    section { class: "fitem r", id: "member-trouble",
                        div { class: "cap", "Problem with a member" }
                        div { class: "big", "Problem" }
                        p { id: "trouble-held", "No new rounds until this is fixed. Chat still works." }
                        for m in o.member_trouble.clone() {
                            div { class: "sitem", key: "{m.member}", id: "trouble-{m.member}",
                                b { "{m.member} — {m.cause}" }
                                div { class: "small", "{plural(m.failures as usize, \"turn\")} failed in a row" if m.since_at > 0.0 { " · since {fmt_when(m.since_at)}" } }
                                p { style: "margin-top:6px", "{m.advice}" }
                                if !m.last_error.is_empty() { div { class: "small mono", title: "As reported by Hermes", "“{m.last_error}”" } }
                            }
                        }
                        div { class: "bars push",
                            button { class: "btn pri", id: "trouble-resume", onclick: move |_| on_resume.call(()), {ic("play", "m")} span { "Fixed — continue" } }
                        }
                    }
                }
            }
            for (i, a) in asks.clone().into_iter().enumerate() {
                if let Some(dg) = doing_is(&p.doing, &Target::Ask(a.seq)) {
                    DoingField { key: "ask-{a.seq}", d: dg.clone() }
                } else {
                section { class: "fitem c ask", key: "ask-{a.seq}", id: if i == 0 { Some("needs-you".to_string()) } else { None },
                    div { class: "qside",
                        div { class: "cap", "Needs you · {i + 1} of {n_asks}" }
                        div { class: "cap", id: "ask-{a.seq}", "{a.asker} asks · waiting {a.waiting}" }
                        div { class: "q", "{a.question}" }
                        {ask_caps(&a)}
                    }
                    div { class: "aside",
                        AskActions { ask: a.clone(), can_reply: d.can_reply, on_reply: reply, on_answer, on_dismiss, on_jump: jump }
                        if i + 1 == n_asks && !d.can_reply {
                            p { class: "small", if d.offline { "Reconnect to Hermes to answer." } else { "Answering here needs writing to be on for this room. Or answer in Hermes Desktop." } }
                        }
                    }
                }
                }
            }
            if !stuck.is_empty() {
                section { class: "fitem r", id: "stuck-work",
                    div { class: "cap", "Some tasks are stuck" }
                    div { class: "big", "Stuck" }
                    p { "The council was told once. You can skip a task. The Kanban is not changed." }
                    for s in stuck.clone() {
                        div { class: "sitem", key: "{s.task_id}", id: "stuck-{s.task_id}",
                            div { b { class: "mono", "{s.task_id}" } " — {s.title}" }
                            div { class: "small", "{s.assignee} · {s.status} · {s.age}" }
                            div { class: "small", title: if s.source == "hermes" { "Hermes' own check" } else { "No activity for a long time" }, "{s.reason}" }
                            div { class: "bars", style: "margin-top:12px",
                                if let Some(dg) = doing_is(&p.doing, &Target::Stuck(s.task_id.clone())) {
                                    {doing_blk(dg)}
                                } else if s.released {
                                    span { id: "stuck-released-{s.task_id}", "Skipping it." }
                                    button { class: "btn", id: "stuck-wait-{s.task_id}", onclick: { let t = s.task_id.clone(); move |_| on_release.call((t.clone(), false)) }, {ic("clock", "m")} span { "Wait again" } }
                                } else {
                                    button { class: "btn pri", id: "stuck-release-{s.task_id}", onclick: { let t = s.task_id.clone(); move |_| on_release.call((t.clone(), true)) }, {ic("skip", "m")} span { "Skip it" } }
                                }
                            }
                        }
                    }
                }
            }
            if d.cap_hit && doing_is(&p.doing, &Target::Rounds).is_some() {
                DoingField { d: doing_is(&p.doing, &Target::Rounds).cloned().unwrap_or_else(|| unreachable!()) }
            } else if d.cap_hit {
                if let Some(o) = o.clone() {
                    {
                        let cap = o.rounds_cap.unwrap_or(0);
                        let pct = (o.rounds_used * 100).checked_div(cap as usize).unwrap_or(100).min(100);
                        let by = o.continue_by;
                        rsx! {
                            section { class: "fitem c", id: "rounds-block",
                                div { class: "cap", "Round limit" }
                                div { class: "big", "{o.rounds_used}/{cap}" }
                                div { class: "meter", style: "max-width:560px", div { class: "tr", i { style: "width:{pct}%" } } }
                                p { "{o.rounds_used} of {cap} rounds used." }
                                div { class: "bars push",
                                    if o.sends_on && !d.offline {
                                        button { class: "btn pri", id: "rounds-continue", onclick: move |_| on_continue.call(()), {ic("bolt", "m")} span { id: "continue-rounds", "Add {by} rounds" } }
                                    } else {
                                        p { class: "small", "Writing is off, so the limit can't be raised here." }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "fbelow",
                {strips(&p, &d, true, on_ignore)}
                if let Some(s) = sentence { p { class: "mut small", id: "stat-line", style: "margin:8px 0 0", "{s}" } }
            }
        }
    }
}

// ───────────────────────────── the conversation ─────────────────────────────

fn verdict_class(kind: &str) -> &'static str {
    match kind {
        "GREEN" => "g",
        "BLOCK" | "RED" => "b",
        _ => "",
    }
}

/// One message of the room. Everything is shown in full: nothing here folds or unfolds.
fn msg_view(l: &Line, m: Option<&pp_core::digest::RowMeta>, hl: Option<i64>) -> Element {
    use pp_core::digest::RowKind;
    let when = fmt_when(l.at);
    let full = fmt_time_full(l.at);
    let Some(m) = m else {
        let you = if l.is_user { " you" } else { "" };
        return rsx! {
            div { class: "msg{you}",
                div { class: "who", b { "{l.author}" } span { class: "t time", title: "{full}", "{when}" } }
                div { class: "tx prose", dangerous_inner_html: markdown::render(&l.text) }
            }
        };
    };
    let hl_cls = if hl == Some(m.seq) { " hl" } else { "" };
    if m.kind == RowKind::AutoRound {
        return rsx! {
            div { class: "msg auto{hl_cls}", id: "m-{m.seq}",
                div { class: "who", span { "{m.headline}" } span { class: "t time", title: "{full}", "{when}" } }
                div { class: "tx prose", dangerous_inner_html: markdown::render(&l.text) }
            }
        };
    }
    let cls = format!(
        "msg{}{}{}{}",
        if l.is_user { " you" } else { "" },
        if m.chair { " chair" } else { "" },
        if m.asks_you { " asks" } else { "" },
        hl_cls
    );
    rsx! {
        div { class: "{cls}", id: "m-{m.seq}",
            div { class: "who",
                b { "{l.author}" }
                span { class: "t time", title: "{full}", "{when}" }
                if let Some(v) = m.verdict.clone() { span { class: "vw {verdict_class(&v)}", "{v}" } }
                if m.asks_you { span { class: "tg", "asks you" } } else if m.mentions_you { span { class: "tg", "mentions you" } }
            }
            div { class: "tx prose", dangerous_inner_html: markdown::render(&l.text) }
        }
    }
}

#[component]
fn ChatScreen(
    p: ViewProps,
    go: EventHandler<Page>,
    jump: EventHandler<i64>,
    reply: EventHandler<String>,
    hl: Option<i64>,
    shown: usize,
    on_more: EventHandler<()>,
) -> Element {
    let d = derive(&p);
    let o = p.observer.clone();
    let on_back = p.on_back;
    let on_ignore = p.on_ignore_task;
    let on_send = p.on_send;
    let on_answer = p.on_answer;
    let on_dismiss = p.on_dismiss;
    let on_mark_read = p.on_mark_read;
    let on_import = p.on_import;
    let on_draft = p.on_draft;
    let (lines, omitted) = match &p.pane {
        Pane::Ready { lines, omitted } => (lines.clone(), *omitted),
        _ => (vec![], None),
    };
    let r = p.read.clone().filter(|r| r.rows.len() == lines.len());
    // the newest few, widened to the message the owner jumped to
    let jumped = hl.and_then(|h| {
        r.as_ref()
            .and_then(|r| r.rows.iter().position(|m| m.seq == h))
    });
    let start = window_from(lines.len(), shown, jumped);
    let draft = p.draft.clone();
    let hosted_ready = d.is_hosted && d.ready;
    let word = state_word(&d, &p);
    let stat_tone = if hosted_ready && d.blocking {
        if !p.stalled.is_empty()
            || d.trouble_shown
            || o.as_ref().is_some_and(|o| !o.stuck_work.is_empty())
        {
            " red"
        } else {
            " hot"
        }
    } else {
        ""
    };
    let posting_off = hosted_ready && o.as_ref().is_some_and(|o| !o.sends_on);
    let autopilot_doing = doing_is(&p.doing, &Target::Autopilot).cloned();
    let action =
        if autopilot_doing.is_none() && d.ready && !d.offline && (d.is_mirror || o.is_some()) {
            phase::primary(d.ph, o.as_ref().is_some_and(|o| o.has_record))
        } else {
            None
        };
    let item_word = if d.items == 1 { "needs" } else { "need" };
    let pin = p.read.as_ref().filter(|_| hosted_ready).map(|r| {
        let text = match (&r.briefing, r.verdicts.first()) {
            (Some(b), _) if !b.summary.is_empty() => b.summary.clone(),
            (_, Some(v)) => format!("{} — {}", v.kind, v.detail),
            _ => "No summary yet.".to_string(),
        };
        let good = r.verdicts.first().is_some_and(|v| v.kind == "GREEN");
        (text, good)
    });
    let unread = p
        .read
        .as_ref()
        .filter(|r| r.hosted && r.unread_messages > 0 && hosted_ready)
        .map(|r| (r.unread_messages, r.marker_seq));
    let asks: Vec<AskView> = if hosted_ready {
        p.read.as_ref().map(|r| r.asks.clone()).unwrap_or_default()
    } else {
        vec![]
    };
    rsx! {
        div { class: "bar",
            if hosted_ready {
                button { class: "ib back", id: "back-home", "aria-label": "Home", title: "Home", onclick: move |_| go.call(Page::Room), {ic("back", "")} }
            } else {
                button { class: "ib back mobile", id: "back-rooms", "aria-label": "Rooms", title: "Rooms", onclick: move |_| on_back.call(()), {ic("back", "")} }
            }
            div { class: "ttl",
                b { "{d.room_name}" }
                span { class: "stat{stat_tone}", i {} "{word}" if posting_off { span { class: "tag posting", "Can't write" } } }
            }
            span { class: "sp" }
            // Start / Pause live on the home page; here only a Desktop copy has an action (make a copy)
            if let Some((_, label)) = action.filter(|(id, _)| *id == "import-room") {
                div { class: "hact",
                    button { class: "btn mini pri", id: "import-room", "aria-label": "{label}", onclick: move |_| on_import.call(()), {ic("import", "m")} span { "{label}" } }
                }
            }
        }
        if let Some(dg) = autopilot_doing {
            {doing_blk(&dg)}
        }
        if hosted_ready && d.blocking {
            button { class: if stat_tone == " red" { "strip tofield r" } else { "strip tofield" }, id: "tofield", onclick: move |_| go.call(Page::Field),
                span { class: "grow", "{d.items} {item_word} you" }
                {ic("fwd", "m")}
            }
        }
        if let Some((text, good)) = pin {
            button { class: "strip pin", id: "pin", onclick: move |_| go.call(Page::Room),
                {ic(if good { "check" } else { "doc" }, "m")}
                span { class: "grow", "{text}" }
                {ic("fwd", "m")}
            }
        }
        if let Some((n, _)) = unread {
            div { class: "strip",
                span { class: "chip", id: "unread", "{n} new" }
                span { class: "grow mut", "{plural(n, \"new message\")}" }
                button { class: "ilink", id: "mark-read", onclick: move |_| on_mark_read.call(()), {ic("check", "s")} span { "Mark as read" } }
            }
        }
        div { class: "msgs log",
            {strips(&p, &d, false, on_ignore)}
            if lines.is_empty() { p { class: "mut", "No messages." } }
            if d.is_mirror {
                if let Some(n) = omitted { p { class: "mut small", "At least {n} earlier messages are not here." } }
            }
            if start > 0 { MoreButton { id: "more-messages", hidden: start, on_more } }
            for (i, l) in lines.iter().enumerate().skip(start) {
                {
                    let m = r.as_ref().and_then(|r| r.rows.get(i));
                    // the line goes before the oldest message you have not seen
                    let mark = unread.is_some_and(|(_, ms)| ms.is_some() && m.is_some_and(|m| Some(m.seq) == ms));
                    rsx! {
                        if mark { div { class: "newmark", id: "newmark", key: "mark-{i}", "{plural(unread.map_or(0, |u| u.0), \"new message\")}" } }
                        {msg_view(l, m, hl)}
                    }
                }
            }
            for a in asks {
                if let Some(dg) = doing_is(&p.doing, &Target::Ask(a.seq)) {
                    div { class: "askcard", key: "ask-{a.seq}", {doing_blk(dg)} }
                } else {
                div { class: "askcard ask", key: "ask-{a.seq}", id: "ask-{a.seq}",
                    div { class: "qside",
                        div { class: "cap", "{a.asker} asks you · waiting {a.waiting}" }
                        div { class: "q", "{a.question}" }
                        {ask_caps(&a)}
                    }
                    div { class: "aside",
                        AskActions { ask: a.clone(), can_reply: d.can_reply, on_reply: reply, on_answer, on_dismiss, on_jump: jump }
                    }
                }
                }
            }
        }
        NoticeBar { notice: p.notice.clone(), on_dismiss: p.on_dismiss_notice }
        if d.sends_on {
            div { class: "compose",
                textarea { id: "compose", placeholder: "Write to the room…", "aria-label": "Message to the room", value: "{draft}", oninput: move |e| on_draft.call(e.value()) }
                if !draft.trim().is_empty() {
                    button { class: "ib", id: "send", "aria-label": "Send", title: "Send", onclick: { let t = draft.clone(); move |_| on_send.call(t.clone()) }, {ic("send", "")} }
                } else { span { id: "sendslot" } }
            }
        }
    }
}

// ───────────────────────────── summary ─────────────────────────────

#[component]
fn AskChair(
    read: ReadView,
    observer: Option<ObserverView>,
    held: bool,
    doing: Option<Doing>,
    on_ask: EventHandler<String>,
) -> Element {
    let now = now_secs();
    let state = ask_state(&read, now);
    let sends_on = observer.as_ref().is_some_and(|o| o.sends_on);
    let chair = read.chair.clone();
    let progress = doing_is(&doing, &Target::Briefing)
        .filter(|_| state == AskState::Idle)
        .cloned();
    let can_ask = read.hosted
        && sends_on
        && chair.is_some()
        && !held
        && state == AskState::Idle
        && progress.is_none();
    // only reasons the owner can act on get a line; "can't write" is already said by the tag on the chat
    let why_not =
        if state != AskState::Idle || progress.is_some() || !read.hosted || !sends_on || can_ask {
            None
        } else if chair.is_none() {
            Some("No Chair is known for this room yet. Start autopilot with a Chair first.")
        } else {
            Some("The council is paused until you choose. The Chair can't answer until then.")
        };
    rsx! {
        match state {
            AskState::Waiting { secs, .. } => rsx! { div { class: "sec", Blk { icon: "clock", tone: "acc", id: "briefing-waiting", "Asked the Chair {mins(secs)} ago. Waiting…" } } },
            AskState::Overdue { secs, .. } => rsx! { div { class: "sec", Blk { icon: "clock", tone: "acc", id: "briefing-overdue", "Asked {mins(secs)} ago. No answer yet." } } },
            AskState::Idle => rsx! {},
        }
        if let Some(dg) = progress { {doing_blk(&dg)} }
        if can_ask {
            div { class: "sec", style: "max-width:560px",
                button { class: "btn", id: "briefing-ask", onclick: { let c = chair.clone().unwrap_or_default(); move |_| on_ask.call(c.clone()) }, {ic("ask", "m")} span { "Ask for an update" } }
            }
        } else if let Some(w) = why_not {
            div { class: "sec", Blk { icon: "alert", id: "briefing-why", "{w}" } }
        }
    }
}

#[component]
fn HomeScreen(
    p: ViewProps,
    go: EventHandler<Page>,
    jump: EventHandler<i64>,
    arming: Signal<bool>,
) -> Element {
    let d = derive(&p);
    let Some(read) = p.read.clone() else {
        return rsx! {};
    };
    let o = p.observer.clone();
    let b = read.briefing.clone();
    let held = !p.stalled.is_empty() || o.as_ref().is_some_and(|o| !o.native_pending.is_empty());
    let rules = if b.is_none() {
        rule_briefing(&read, o.as_ref())
    } else {
        vec![]
    };
    let word = state_word(&d, &p);
    let sentence = sentence_text(d.ph, o.as_ref(), d.asks, d.omitted, read.quiet_secs);
    let icon = phase_icon(d.ph);
    let tone = phase_tone(d.ph);
    let verdict = read.verdicts.first().cloned();
    let on_back = p.on_back;
    let on_pause = p.on_pause;
    let mut arming = arming;
    let armed = o.as_ref().is_some_and(|o| o.armed);
    // the header: autopilot's status (it opens autopilot's page) and its one control
    let ap_word = o.as_ref().map(observer_word).unwrap_or("Off");
    let ap_tone = match o.as_ref() {
        Some(o) if o.armed && o.headline.is_empty() => " hot",
        Some(o) if o.armed => " red",
        _ => "",
    };
    let working = doing_is(&p.doing, &Target::Autopilot).cloned();
    let action = if working.is_none() && d.ready && !d.offline && o.is_some() {
        phase::primary(d.ph, o.as_ref().is_some_and(|o| o.has_record))
            .filter(|(id, _)| *id != "import-room")
    } else {
        None
    };
    let arm_label = o
        .as_ref()
        .map(|o| {
            if o.disarm == Disarm::User {
                "Continue"
            } else if o.has_record {
                "Start again"
            } else {
                "Start"
            }
        })
        .unwrap_or("Start");
    let red = !p.stalled.is_empty()
        || d.trouble_shown
        || o.as_ref().is_some_and(|o| !o.stuck_work.is_empty());
    let item_word = if d.items == 1 { "needs" } else { "need" };
    let unread = if read.hosted { read.unread_messages } else { 0 };
    let tasks_total = o.as_ref().map_or(0, |o| o.cards_total);
    rsx! {
        div { class: "bar",
            button { class: "ib back mobile", id: "back-rooms", "aria-label": "Rooms", title: "Rooms", onclick: move |_| on_back.call(()), {ic("back", "")} }
            div { class: "ttl",
                b { "{d.room_name}" }
                if o.is_some() {
                    button { class: "statlink", id: "open-observer", "aria-label": "Autopilot", title: "Autopilot", onclick: move |_| go.call(Page::Observer),
                        span { class: "stat{ap_tone}", i {} "Autopilot {ap_word}" }
                    }
                }
            }
            span { class: "sp" }
            if let Some((id, label)) = action {
                div { class: "hact",
                    if id == "pause" {
                        button { class: "ib pri", id: "pause", "aria-label": "{label}", title: "{label}", onclick: move |_| on_pause.call(()), {ic("pause", "")} }
                    } else {
                        button { class: "btn mini pri", id: "arm", "aria-label": "{label}", onclick: move |_| arming.set(true), {ic("target", "m")} span { "{arm_label}" } }
                    }
                }
            }
        }
        NoticeBar { notice: p.notice.clone(), on_dismiss: p.on_dismiss_notice }
        div { class: "scroll",
            div { class: "page", id: "statusbar",
                div { class: "big", "{word}" }
                if let Some(s) = sentence { Blk { icon: "{icon}", tone: "{tone}", id: "stat-line", "{s}" } }
                if let Some(dg) = working.as_ref() { div { style: "margin-top:20px", {doing_blk(dg)} } }
                if d.blocking {
                    button { class: if red { "strip tofield r" } else { "strip tofield" }, id: "tofield", onclick: move |_| go.call(Page::Field),
                        span { class: "grow", "{d.items} {item_word} you" }
                        {ic("fwd", "m")}
                    }
                }
                div { class: "sec navs",
                    button { class: "btn opt", id: "open-transcript", onclick: move |_| go.call(Page::Chat),
                        span { "Messages" if unread > 0 { " · {unread} new" } }
                        {ic("fwd", "m")}
                    }
                    if o.is_some() {
                        button { class: "btn opt", id: "open-tasks", onclick: move |_| go.call(Page::Tasks),
                            span { "Tasks" if tasks_total > 0 { " · {tasks_total}" } }
                            {ic("fwd", "m")}
                        }
                    }
                }
                section { id: "briefing",
                    if let Some(b) = b {
                        div { class: "say", id: "briefing-summary",
                            if !b.summary.is_empty() { p { class: "sumtx", "{b.summary}" } }
                            div { class: "meta", id: "briefing-meta",
                                {ic("clock", "s")}
                                span { class: "when", title: "{fmt_time_full(b.at)}", "{crate::readview::ago(&b.when)} · {plural(b.since_messages, \"new message\")}" }
                                if b.stale { span { class: "chip", id: "briefing-stale", "maybe old" } }
                                button { class: "ilink", onclick: { let s = b.seq; move |_| jump.call(s) }, {ic("jump", "s")} span { "See message" } }
                            }
                        }
                        if !b.points.is_empty() {
                            div { id: "briefing-points",
                                for (i, (label, text)) in b.points.clone().into_iter().enumerate() {
                                    {
                                        let (icon, tone) = match label.to_lowercase().as_str() {
                                            "decided" => ("check", "acc"),
                                            "in progress" => ("loader", ""),
                                            "open" => ("flag", "inv"),
                                            _ => ("doc", ""),
                                        };
                                        let k = label.clone();
                                        rsx! { Blk { key: "{i}", icon: "{icon}", tone: "{tone}", k: if k.is_empty() { None } else { Some(k) }, "{text}" } }
                                    }
                                }
                            }
                        }
                        if !read.briefings_older.is_empty() {
                            div { class: "sec", id: "briefing-older",
                                div { class: "cap mut", style: "margin-bottom:12px", "Older summaries · {read.briefings_older.len()}" }
                                for o in read.briefings_older.clone() {
                                    Blk { key: "{o.seq}", icon: "history", k: "{fmt_when(o.at)} · {crate::readview::ago(&o.when)}",
                                        "{o.summary}"
                                        for (label, text) in o.points.clone() { br {} span { class: "mut small", if !label.is_empty() { "{label}: " } "{text}" } }
                                    }
                                }
                            }
                        }
                    } else {
                        p { class: "mut", id: "briefing-none", style: "margin:20px 0 12px", "No summary yet. Here is what we see:" }
                        div { id: "briefing-rules",
                            for (i, (icon, t)) in rules.into_iter().enumerate() { Blk { key: "{i}", icon: "{icon}", "{t}" } }
                        }
                    }
                    if let Some(v) = verdict {
                        {
                            let bad = verdict_class(&v.kind) == "b";
                            let tone = if v.kind == "GREEN" { "acc" } else if bad { "red" } else { "" };
                            let icon = if v.kind == "GREEN" { "check" } else if bad { "x" } else { "alert" };
                            rsx! {
                                div { class: "blk", id: "verdictline",
                                    span { class: "cell {tone}", {ic(icon, "m")} }
                                    div { class: "body",
                                        span { class: "k", "Chair says" }
                                        span { span { class: "vw {verdict_class(&v.kind)}", "{v.kind}" } " {v.detail} " span { class: "mut", "· {v.who}, {crate::readview::ago(&v.when)}" } }
                                        span { button { class: "ilink", onclick: { let s = v.seq; move |_| jump.call(s) }, {ic("jump", "s")} span { "See" } } }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(c) = read.chair.clone() {
                        Blk { icon: "crown", k: "Chair", id: "chair-line", "{c}" if read.chair_inferred { span { class: "mut", " (our guess)" } } }
                    }
                    if armed {
                        if let Some(o) = o.clone() {
                            div { class: "sec", id: "rounds-line",
                                div { class: "tiles",
                                    div { class: "tile",
                                        span { class: "k", {ic("rounds", "s")} "Rounds" }
                                        span { class: "v",
                                            match o.rounds_cap {
                                                Some(c) => rsx! { "{o.rounds_used} / {c}" },
                                                None => rsx! { "{o.rounds_used}" {ic("inf", "m")} span { class: "sr", "(no limit)" } },
                                            }
                                        }
                                        match o.rounds_cap {
                                            Some(c) => segs(c as usize, o.rounds_used, false),
                                            None => segs(1, 1, true),
                                        }
                                    }
                                    if o.cards_total > 0 {
                                        div { class: "tile",
                                            span { class: "k", {ic("card", "s")} "Tasks running" }
                                            span { class: "v", "{o.cards_running} / {o.cards_total}" }
                                            {segs(o.cards_total, o.cards_running, false)}
                                        }
                                    }
                                }
                            }
                        }
                    }
                    AskChair { read: read.clone(), observer: o.clone(), held, doing: p.doing.clone(), on_ask: p.on_request_briefing }
                }
            }
        }
    }
}

// ───────────────────────────── autopilot ─────────────────────────────

fn observer_word(o: &ObserverView) -> &'static str {
    if o.armed {
        "On"
    } else {
        match o.disarm {
            Disarm::ChairDone => "Done",
            Disarm::Stop => "Stopped",
            _ if o.has_record => "Paused",
            _ => "Off",
        }
    }
}

fn detail_icon(k: &str) -> &'static str {
    match k {
        "Last check" => "pulse",
        "Working on" => "target",
        "Next round" => "send",
        "Problem" | "Saving problem" | "Can't read the room" => "alert",
        "Rounds" => "rounds",
        _ => "doc",
    }
}

#[component]
fn ObserverScreen(
    p: ViewProps,
    go: EventHandler<Page>,
    jump: EventHandler<i64>,
    arming: Signal<bool>,
) -> Element {
    let d = derive(&p);
    let o = p.observer.clone().unwrap_or_default();
    let mut arming = arming;
    let room_key = p.selected.clone().unwrap_or_default();
    let allow_cmd = format!(
        "pp-app --allow-sends {}",
        room_key.strip_prefix("hosted:").unwrap_or(&room_key)
    );
    let (sent, sent_total, verdicts) = p
        .read
        .as_ref()
        .map(|r| (r.sent.clone(), r.sent_total, r.verdicts.clone()))
        .unwrap_or_default();
    let show_history = sent_total > 0 || verdicts.len() > 1;
    let engine_down = d.offline;
    let on_pause = p.on_pause;
    let on_refresh = p.on_refresh;
    let on_stop = p.on_stop;
    let on_remove_open = p.on_remove_open;
    let word = observer_word(&o);
    let arm_label = if o.disarm == Disarm::User {
        "Continue"
    } else if o.has_record {
        "Start again"
    } else {
        "Start"
    };
    let state_icon = if o.armed && o.headline.is_empty() {
        "target"
    } else if o.armed {
        "hold"
    } else {
        match o.disarm {
            Disarm::ChairDone => "done",
            Disarm::Stop => "stop",
            _ if o.has_record => "pause",
            _ => "power",
        }
    };
    let state_tone = if o.armed && !o.headline.is_empty() {
        "red"
    } else {
        ""
    };
    rsx! {
        div { class: "bar",
            button { class: "ib back", id: "back-briefing", "aria-label": "{d.room_name}", title: "{d.room_name}", onclick: move |_| go.call(Page::Room), {ic("back", "")} }
            span { class: "cap", "{d.room_name}" }
        }
        NoticeBar { notice: p.notice.clone(), on_dismiss: p.on_dismiss_notice }
        div { class: "scroll",
            div { class: "page", id: "observer",
                div { class: "cap mut", "Autopilot" }
                div { class: "big", "{word}" }
                if !o.headline.is_empty() { Blk { icon: "{state_icon}", tone: "{state_tone}", class: "obs-state", "{o.headline}" } }
                if !o.owner_note.is_empty() { Blk { icon: "lock", tone: "red", "{o.owner_note}" } }
                if !o.sends_on {
                    Blk { icon: "send-off", id: "compose-off",
                        "{o.sends_note} To turn it on, run:"
                        br {}
                        span { class: "mono small", "{allow_cmd}" }
                    }
                }
                if let Some(dg) = doing_is(&p.doing, &Target::Autopilot) {
                    div { style: "margin-top:30px", {doing_blk(dg)} }
                } else if !engine_down || o.sends_on {
                    div { class: "bars", style: "margin-top:30px",
                        if o.can_arm && !engine_down { button { class: "btn pri", id: "arm", onclick: move |_| arming.set(true), {ic("target", "m")} span { "{arm_label}" } } }
                        if o.can_pause && !engine_down { button { class: "btn", id: "pause", onclick: move |_| on_pause.call(()), {ic("pause", "m")} span { "Pause" } } }
                        if !engine_down { button { class: "btn", id: "refresh", onclick: move |_| on_refresh.call(()), {ic("refresh", "m")} span { "Check now" } } }
                        if o.sends_on && !engine_down { button { class: "btn danger", id: "stop", onclick: move |_| on_stop.call(()), {ic("stop", "m")} span { "Stop the council" } } }
                    }
                }
                div { class: "sec", id: "observer-details",
                    div { class: "cap mut", style: "margin-bottom:12px", "Details" }
                    Blk { icon: "pulse", k: "Last check", "{o.activity}" }
                    if let Some(t) = o.target.clone() { Blk { icon: "target", k: "Working on", "{t}" } }
                    if let Some(x) = o.outstanding.clone() { Blk { icon: "send", k: "Next round", "{x}" } }
                    for (n, (k, v)) in o.facts.clone().into_iter().enumerate() {
                        Blk { key: "{n}-{k}", icon: "{detail_icon(&k)}", tone: if k == "Rounds" { "" } else { "red" }, k: "{k}", "{v}" }
                    }
                }
                if show_history {
                    div { class: "sec", id: "history-drawer",
                        if sent_total > 0 {
                            div { class: "cap mut", style: "margin-bottom:12px", id: "sent-log", "Sent by the app · {plural(sent_total, \"round\")}" }
                            for s in sent.clone() {
                                div { class: "drow", key: "{s.seq}",
                                    span { class: "chip", "#{s.n}" }
                                    span { class: "mut", title: "{fmt_time_full(s.at)}", "{fmt_when(s.at)}" }
                                    span { "{s.why} " span { class: "mut", "· {s.outcome}" } }
                                    button { class: "ilink", onclick: { let q = s.seq; move |_| jump.call(q) }, {ic("jump", "s")} span { "See" } }
                                }
                            }
                            if sent_total > sent.len() { div { class: "mut", "…and {sent_total - sent.len()} older" } }
                        }
                        if verdicts.len() > 1 {
                            div { class: "cap mut", id: "decisions", style: "margin:24px 0 12px", "Chair says · {verdicts.len()}" }
                            for v in verdicts.clone() {
                                div { class: "drow", key: "{v.seq}",
                                    span { class: "vw {verdict_class(&v.kind)}", "{v.kind}" }
                                    span { "{v.detail} " span { class: "mut", "· {crate::readview::ago(&v.when)}" } }
                                    button { class: "ilink", onclick: { let s = v.seq; move |_| jump.call(s) }, {ic("jump", "s")} span { "See" } }
                                }
                            }
                        }
                    }
                }
                if !o.attention.is_empty() || o.hold.is_some() || !o.technical.is_empty() {
                    div { class: "sec", id: "technical",
                        div { class: "cap mut", style: "margin-bottom:12px", "Technical" }
                        if let Some(h) = o.hold.clone() { div { class: "drow small mono", "{h}" } }
                        for (n, a) in o.attention.clone().into_iter().enumerate() { div { class: "drow small mono", key: "{n}-{a}", "{a}" } }
                        for (n, (k, v)) in o.technical.clone().into_iter().enumerate() { div { class: "drow small", key: "{n}-{k}", span { class: "mut", "{k}" } span { class: "mono", "{v}" } } }
                    }
                }
                if !engine_down {
                    div { class: "zone",
                        button { class: "linkbtn danger", id: "remove-room", onclick: move |_| on_remove_open.call(()), "Delete room" }
                    }
                }
            }
        }
    }
}

#[component]
fn TasksScreen(
    p: ViewProps,
    go: EventHandler<Page>,
    adopt_text: Signal<String>,
    shown: usize,
    on_more: EventHandler<()>,
) -> Element {
    let d = derive(&p);
    let o = p.observer.clone().unwrap_or_default();
    let mut adopt_text = adopt_text;
    let on_adopt = p.on_adopt;
    let engine_down = d.offline;
    rsx! {
        div { class: "bar",
            button { class: "ib back", id: "back-home", "aria-label": "Home", title: "Home", onclick: move |_| go.call(Page::Room), {ic("back", "")} }
            span { class: "cap", "{d.room_name}" }
        }
        NoticeBar { notice: p.notice.clone(), on_dismiss: p.on_dismiss_notice }
        div { class: "scroll",
            div { class: "page", id: "tasks",
                div { class: "big", "Tasks" }
                if let Some(dg) = doing_is(&p.doing, &Target::Autopilot) { div { style: "margin-top:20px", {doing_blk(dg)} } }
                    div { class: "sec", id: "cards-drawer",
                        div { class: "cap mut", style: "margin-bottom:12px", "Tasks · {o.cards_total}" }
                        if o.tasks.is_empty() { p { class: "mut", "None yet." } }
                        if window_from(o.tasks.len(), shown, None) > 0 { MoreButton { id: "more-tasks", hidden: window_from(o.tasks.len(), shown, None), on_more } }
                        for (n, t) in o.tasks.clone().into_iter().enumerate().skip(window_from(o.tasks.len(), shown, None)) { div { class: "drow obs-card", key: "{n}-{t}", {ic("card", "m")} span { "{t}" } } }
                        if let Some(m) = o.link_marker.clone() {
                            div { class: "cap mut", style: "margin:24px 0 12px", "Task link" }
                            div { class: "code", id: "link-marker", "{m}" }
                            p { class: "mut small", "Paste this line into a Kanban task to connect it to this room. The app never edits the Kanban." }
                        }
                        if o.adopt_ok && !engine_down {
                            div { class: "field", style: "margin-top:22px",
                                span { class: "k", "Add a task" }
                                input { id: "adopt-id", r#type: "text", placeholder: "t_5ecd3019", value: "{adopt_text}", oninput: move |e| adopt_text.set(e.value()) }
                            }
                            div { class: "bars", id: "adopt-slot",
                                if !adopt_text.read().trim().is_empty() {
                                    button { class: "btn", id: "adopt", onclick: move |_| { on_adopt.call(adopt_text.read().clone()); adopt_text.set(String::new()); }, {ic("plus", "m")} span { "Add task" } }
                                }
                            }
                            p { class: "mut small", "Tasks made before autopilot started are not seen. Add one by its id to follow it. The task itself is never changed." }
                            for (n, id) in o.mentioned.clone().into_iter().enumerate() {
                                div { class: "drow", key: "{n}-{id}",
                                    "Named in the room: " b { class: "mono", "{id}" }
                                    button { class: "btn mini adopt-chip", onclick: { let id = id.clone(); move |_| on_adopt.call(id.clone()) }, {ic("plus", "m")} span { "Add" } }
                                }
                            }
                        }
                    }
            }
        }
    }
}

// ───────────────────────────── forms and sheets ─────────────────────────────

#[component]
fn RoomFormView(
    form: RoomForm,
    notice: Option<String>,
    on_dismiss_notice: EventHandler<()>,
    on_form: EventHandler<FormEvent>,
    on_submit: EventHandler<()>,
    on_cancel: EventHandler<()>,
) -> Element {
    let imp = matches!(form.source, Source::Import(_));
    let title = match &form.source {
        Source::New => "New room".to_string(),
        Source::Import(n) => format!("Copy “{n}”"),
    };
    let problems = roomform::problems(&form);
    rsx! {
        div { class: "bar",
            button { class: "ib back", id: "rf-cancel", "aria-label": "Cancel", title: "Cancel", onclick: move |_| on_cancel.call(()), {ic("back", "")} }
            span { class: "cap", if imp { "Copy" } else { "New room" } }
        }
        NoticeBar { notice, on_dismiss: on_dismiss_notice }
        div { class: "scroll",
            div { class: "page form", id: "roomform",
                h1 { class: "formh", "{title}" }
                for n in form.notes.clone() { div { class: "note", style: "margin:0 0 18px", "{n}" } }
                div { class: "field",
                    span { class: "k", "Name" }
                    input { id: "rf-name", r#type: "text", value: "{form.name}", placeholder: "What is it for?", oninput: move |e| on_form.call(FormEvent::Name(e.value())) }
                }
                div { class: "cap mut", style: "margin:30px 0 10px", "Members" }
                for (i, m) in form.members.clone().into_iter().enumerate() {
                    div { class: "mem rf-member", key: "{i}",
                        div { class: "field",
                            select { class: "rf-profile", value: "{m.profile}", "aria-label": "Profile for member {i + 1}", onchange: move |e| on_form.call(FormEvent::Profile(i, e.value())),
                                option { value: "", selected: m.profile.is_empty(), "Pick a profile" }
                                for p in form.profiles.clone() {
                                    option { value: "{p.name}", selected: m.profile == p.name, "{p.name} — {p.model}" }
                                }
                            }
                        }
                        div { class: "row2",
                            input { class: "rf-handle", r#type: "text", placeholder: "@name", "aria-label": "@name", value: "{m.handle}", oninput: move |e| on_form.call(FormEvent::Handle(i, e.value())) }
                            input { class: "rf-display", r#type: "text", placeholder: "Name", "aria-label": "Name", value: "{m.display}", oninput: move |e| on_form.call(FormEvent::Display(i, e.value())) }
                        }
                        div { style: "margin-top:4px", button { class: "ib rf-remove", "aria-label": "Remove member", title: "Remove member", onclick: move |_| on_form.call(FormEvent::Remove(i)), {ic("trash", "")} } }
                    }
                }
                button { class: "ilink", id: "rf-add", onclick: move |_| on_form.call(FormEvent::Add), {ic("plus", "m")} span { "Add member" } }
                div { style: "margin-top:30px",
                    button { class: "switch", id: "rf-makeboard", role: "switch", "aria-checked": if form.make_board { "true" } else { "false" }, onclick: { let on = !form.make_board; move |_| on_form.call(FormEvent::MakeBoard(on)) },
                        span { class: "box" }
                        span { b { "Own Kanban" } span { class: "mut small", "Keeps its tasks apart from your other work." } }
                    }
                    if form.make_board {
                        div { class: "field", style: "padding:4px 0 6px 44px",
                            span { class: "k", "Kanban name" }
                            input { id: "rf-boardslug", r#type: "text", value: "{form.board_slug}", oninput: move |e| on_form.call(FormEvent::BoardSlug(e.value())) }
                            if let Some(p) = form.board_problem() { div { class: "err", id: "rf-board-problem", style: "margin-top:8px", "{p}" } }
                        }
                    }
                    button { class: "switch", id: "rf-allow", role: "switch", "aria-checked": if form.allow_sends { "true" } else { "false" }, onclick: { let on = !form.allow_sends; move |_| on_form.call(FormEvent::Allow(on)) },
                        span { class: "box" }
                        span { b { "Let the app write here" } span { class: "mut small", "Needed to answer and to send messages." } }
                    }
                }
                div { style: "margin-top:30px;max-width:560px",
                    if let Some(err) = form.error.clone() { div { class: "err", id: "rf-error", style: "margin-bottom:14px", "{err}" } }
                    if form.busy {
                        button { class: "btn pri", id: "rf-create", disabled: true, {ic("loader", "m")} span { "Creating…" } }
                    } else if let Some(p) = problems.first() {
                        span { class: "hint", id: "rf-problem", {ic("alert", "m")} span { "{p}" } }
                    } else {
                        button { class: "btn pri", id: "rf-create", onclick: move |_| on_submit.call(()), {ic("check", "m")} span { "Create" } }
                    }
                }
            }
        }
    }
}

#[component]
fn RemoveSheet(
    remove: RemoveForm,
    on_typed: EventHandler<String>,
    on_cancel: EventHandler<()>,
    on_confirm: EventHandler<()>,
) -> Element {
    rsx! {
        div { class: "scrim",
            div { class: "sheet", id: "remove-box",
                div { class: "cap", style: "color:var(--dangertx)", "Delete room" }
                h2 { "Delete “{remove.expected()}”?" }
                p { class: "mut", "{plural(remove.members, \"member\")} · {plural(remove.messages as usize, \"message\")}" }
                ul { id: "remove-consequences",
                    for c in remove.consequences() { li { key: "{c}", "{c}" } }
                }
                div { class: "field",
                    span { class: "k", "Type the name to confirm" }
                    input { id: "remove-typed", r#type: "text", value: "{remove.typed}", placeholder: "{remove.expected()}", disabled: remove.busy, oninput: move |e| on_typed.call(e.value()) }
                }
                if let Some(e) = remove.error.clone() { div { class: "err", id: "remove-error", style: "margin-bottom:14px", "{e}" } }
                div { class: "btns",
                    if remove.busy {
                        button { class: "btn danger", disabled: true, {ic("loader", "m")} span { "Deleting…" } }
                    } else if remove.can_confirm() {
                        button { class: "btn danger", id: "remove-confirm", onclick: move |_| on_confirm.call(()), {ic("trash", "m")} span { "Delete for good" } }
                    }
                    button { class: "btn", id: "remove-cancel", disabled: remove.busy, onclick: move |_| on_cancel.call(()), span { "Cancel" } }
                }
            }
        }
    }
}

// ───────────────────────────── the view ─────────────────────────────

#[component]
pub fn View(props: ViewProps) -> Element {
    // The owner's pick, tied to the room it was made in; otherwise the room's own Kanban (if it was created with one).
    let mut board_pick = use_signal(|| None::<(String, String)>);
    // The user's explicit pick (None = never touched). The default is derived from the CURRENT members on every render.
    let mut chair_pick = use_signal(|| None::<String>);
    let adopt_text = use_signal(String::new);
    let mut hl = use_signal(|| None::<i64>);
    let mut arming = use_signal(|| false);
    // (room the page belongs to, page): a different room always starts on its room page.
    let mut page_of = use_signal({
        let (k, p) = (props.selected.clone(), props.open_page);
        move || (k, p)
    });
    let selected_key = props.selected.clone();
    // how many of the newest messages / tasks are shown, per room (a different room starts over at PAGE)
    let mut msgs_pick = use_signal({
        let k = props.selected.clone();
        let n = props.open_shown;
        move || (k, n)
    });
    let mut tasks_pick = use_signal({
        let k = props.selected.clone();
        let n = props.open_shown;
        move || (k, n)
    });
    let msgs_shown = if msgs_pick.read().0 == props.selected {
        msgs_pick.read().1
    } else {
        PAGE
    };
    let tasks_shown = if tasks_pick.read().0 == props.selected {
        tasks_pick.read().1
    } else {
        PAGE
    };
    let more_msgs = use_callback({
        let k = props.selected.clone();
        move |_: ()| {
            let now = if msgs_pick.read().0 == k {
                msgs_pick.read().1
            } else {
                PAGE
            };
            msgs_pick.set((k.clone(), now.max(PAGE) + PAGE));
        }
    });
    let more_tasks = use_callback({
        let k = props.selected.clone();
        move |_: ()| {
            let now = if tasks_pick.read().0 == k {
                tasks_pick.read().1
            } else {
                PAGE
            };
            tasks_pick.set((k.clone(), now.max(PAGE) + PAGE));
        }
    });
    let go = use_callback({
        let k = props.selected.clone();
        move |p: Page| page_of.set((k.clone(), p))
    });
    let page = if page_of.read().0 == props.selected {
        page_of.read().1
    } else {
        Page::Room
    };
    let jump = use_callback(move |seq: i64| {
        page_of.set((selected_key.clone(), Page::Chat));
        hl.set(Some(seq));
        spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let _ = document::eval(&format!(
                "document.getElementById('m-{seq}')?.scrollIntoView({{block:'center'}});"
            ));
        });
    });
    // answering from the field needs the compose box, which lives in the conversation
    let on_reply_prop = props.on_reply;
    let reply = use_callback({
        let k = props.selected.clone();
        move |text: String| {
            page_of.set((k.clone(), Page::Chat));
            on_reply_prop.call(text);
        }
    });
    let chair = chair_pick().unwrap_or_else(|| default_chair(&props.members));
    let board: String = match board_pick() {
        Some((k, b)) if Some(&k) == props.selected.as_ref() => b,
        _ => props.default_board.clone(),
    };

    let d = derive(&props);
    let groups: Vec<GroupSummary> = match &props.rail {
        Rail::Ready(g) => g.clone(),
        _ => vec![],
    };
    let screen = screen_of(page, &d, &props);
    let offline = d.offline;
    let conn = matches!(props.rail, Rail::Starting | Rail::Failed(_)) || groups.is_empty();
    let view = if conn && props.form.is_none() {
        "conn"
    } else if props.selected.is_some() || props.form.is_some() {
        "room"
    } else {
        "home"
    };
    // a new room or a new screen is a new node, so its entrance plays (a restyle alone never would)
    let page_key = format!(
        "{}-{:?}",
        props.selected.clone().unwrap_or_default(),
        screen
    );
    let n_lines = match &props.pane {
        Pane::Ready { lines, .. } => lines.len(),
        _ => 0,
    };
    // keep the conversation at its newest message when the screen opens or a message arrives while you are at the bottom
    use_effect(use_reactive(
        (&page_key, &n_lines, &d.asks),
        |(k, _n, _a)| {
            let _ = document::eval(&format!("setTimeout(()=>{{const m=document.querySelector('.msgs');if(!m)return;const near=m.scrollHeight-m.scrollTop-m.clientHeight<320;if(m.dataset.k!=='{k}'||near){{m.scrollTop=m.scrollHeight}}m.dataset.k='{k}'}},30)"));
        },
    ));
    let on_select = props.on_select;
    let on_new_room = props.on_new_room;
    let on_back = props.on_back;
    let on_form_cancel = props.on_form_cancel;

    rsx! {
        style { "{CSS}" }
        div { style: "display:none", "aria-hidden": "true", dangerous_inner_html: "{ICONS}" }
        div { class: "frame",
            div { class: "app",
                if let Some(b) = props.engine.clone() { div { class: "gbanner", id: "engine-banner", {ic("plug", "m")} span { "{b}" } } }
                div { class: "cols", "data-view": "{view}",
                    if view != "conn" {
                        nav { class: "rail",
                            div { class: "rhead",
                                span { class: "cap", "Konklav" }
                                if !offline { button { class: "ib", id: "new-room", "aria-label": "New room", title: "New room", onclick: move |_| on_new_room.call(()), {ic("plus", "")} } }
                            }
                            if props.selected.is_none() && props.notice.is_some() {
                                div { class: "railnotice", NoticeBar { notice: props.notice.clone(), on_dismiss: props.on_dismiss_notice } }
                            }
                            ul { class: "rooms",
                                for g in groups.clone() {
                                    {
                                        let is_sel = props.selected.as_deref() == Some(g.key.as_str());
                                        let open = is_sel && props.form.is_none();
                                        let hosted_row = g.source == pp_contracts::GroupSource::Hosted;
                                        let badge = props.badges.get(&g.key).copied().unwrap_or(0);
                                        // only the open room's state is known; the others say what the app knows without opening them
                                        let (hot, red, n, label) = if is_sel {
                                            let hot = !offline && matches!(d.ph, Phase::Needs | Phase::RoundsFull);
                                            let red = !offline && matches!(d.ph, Phase::Holding | Phase::Trouble | Phase::Stuck);
                                            let n = if hot || red { d.items.max(1) } else { 0 };
                                            (hot, red, n, state_word(&d, &props))
                                        } else if badge > 0 && !offline && hosted_row {
                                            (true, false, badge, phase::blurb(Phase::Needs, badge))
                                        } else if hosted_row {
                                            (false, false, 0, "Room".to_string())
                                        } else {
                                            (false, false, 0, phase::blurb(Phase::Mirror, 0))
                                        };
                                        let cls = format!("room{}{}{}", if open { " sel" } else { "" }, if hot { " hot" } else { "" }, if red { " red" } else { "" });
                                        let aria = format!("{} — {}", g.name, label);
                                        rsx! {
                                            li { key: "{g.key}", class: "item", onclick: { let k = g.key.clone(); move |_| on_select.call(k.clone()) },
                                                button { class: "{cls}", title: "{g.name}", "aria-label": "{aria}",
                                                    if n > 0 { span { class: "n", "aria-hidden": "true", "{n}" } }
                                                    span {
                                                        span { class: "nm", "{g.name}" }
                                                        for k in [label.clone()] { span { key: "{k}", class: "cap", "{label}" } }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    main { class: "main",
                        if let Rail::Starting = &props.rail {
                            div { class: "scroll", div { class: "center", id: "status",
                                div { class: "cap mut", "Hermes" }
                                div { class: "big", "Starting Hermes…" }
                                p { class: "lead", "Your rooms will show up soon." }
                                div { class: "dots", i {} i {} i {} }
                            } }
                        } else if let Rail::Failed(e) = &props.rail {
                            div { class: "scroll", div { class: "center", id: "status",
                                div { class: "cap mut", "Offline" }
                                div { class: "big", "Can't reach Hermes." }
                                p { class: "lead", "We keep trying." }
                                p { class: "err", "Technical: {e}" }
                            } }
                        } else if let Some(f) = props.form.clone() {
                            RoomFormView { form: f, notice: props.notice.clone(), on_dismiss_notice: props.on_dismiss_notice, on_form: props.on_form, on_submit: props.on_form_submit, on_cancel: on_form_cancel }
                        } else if groups.is_empty() {
                            div { class: "scroll", div { class: "center",
                                NoticeBar { notice: props.notice.clone(), on_dismiss: props.on_dismiss_notice }
                                div { class: "cap mut", "No rooms yet" }
                                div { class: "big", "Start a council." }
                                p { class: "lead", style: "margin-bottom:28px", "A few AI helpers talk it over. You read the summary." }
                                if !offline { button { class: "btn pri", id: "new-room", onclick: move |_| on_new_room.call(()), {ic("plus", "m")} span { "New room" } } }
                            } }
                        } else if props.selected.is_none() {
                            div { class: "scroll", div { class: "center",
                                NoticeBar { notice: props.notice.clone(), on_dismiss: props.on_dismiss_notice }
                                div { class: "big", "Pick a room." }
                            } }
                        } else if !d.ready {
                            div { class: "bar",
                                button { class: "ib back mobile", id: "back-rooms", "aria-label": "Rooms", title: "Rooms", onclick: move |_| on_back.call(()), {ic("back", "")} }
                                div { class: "ttl", b { "{d.room_name}" } }
                            }
                            NoticeBar { notice: props.notice.clone(), on_dismiss: props.on_dismiss_notice }
                            div { class: "scroll", div { class: "page", id: "statusbar",
                                div { class: "big", "{phase::blurb(d.ph, d.asks)}" }
                                if let Some(s) = sentence_text(d.ph, props.observer.as_ref(), d.asks, d.omitted, None) { Blk { icon: "{phase_icon(d.ph)}", tone: "{phase_tone(d.ph)}", id: "stat-line", "{s}" } }
                                if let Pane::Failed(e) = &props.pane { p { class: "err", style: "margin-top:18px", "Technical: {e}" } }
                            } }
                        } else {
                            for k in [page_key.clone()] {
                                div { key: "{k}", class: "screen",
                                    match screen {
                                        Page::Room => rsx! { HomeScreen { p: props.clone(), go, jump, arming } },
                                        Page::Field => rsx! { FieldScreen { p: props.clone(), go, jump, reply } },
                                        Page::Observer => rsx! { ObserverScreen { p: props.clone(), go, jump, arming } },
                                        Page::Tasks => rsx! { TasksScreen { p: props.clone(), go, adopt_text, shown: tasks_shown, on_more: more_tasks } },
                                        Page::Chat => rsx! { ChatScreen { p: props.clone(), go, jump, reply, hl: hl(), shown: msgs_shown, on_more: more_msgs } },
                                    }
                                }
                            }
                        }
                    }
                }
                if arming() {
                    div { class: "scrim", onclick: move |_| arming.set(false),
                        div { class: "sheet", id: "arm-sheet", onclick: move |e| e.stop_propagation(),
                            div { class: "cap mut", "Autopilot" }
                            h2 { "Start autopilot" }
                            p { class: "mut", "It keeps the council going until the job is done." }
                            div { class: "field",
                                span { class: "k", "Who says it's done?" }
                                select { id: "chair", value: "{chair}", onchange: move |e| chair_pick.set(Some(e.value())),
                                    option { value: "", "(no one)" }
                                    for (id, label) in props.members.clone() { option { value: "{id}", selected: chair == id, "{label}" } }
                                }
                                div { class: "mut small", style: "margin-top:6px", "Without a Chair, \"done\" is not recognised." }
                            }
                            div { class: "field",
                                span { class: "k", "Kanban" }
                                select { id: "board", value: "{board}", onchange: { let k = props.selected.clone().unwrap_or_default(); move |e| board_pick.set(Some((k.clone(), e.value()))) },
                                    option { value: "", "(none)" }
                                    for b in props.boards.clone() { option { value: "{b}", selected: board == b, "{b}" } }
                                }
                                div { class: "mut small", style: "margin-top:6px", "Without a Kanban, tasks are not followed." }
                            }
                            div { class: "btns",
                                button { class: "btn pri", id: "arm-confirm", onclick: move |_| { arming.set(false); props.on_arm.call((chair.clone(), board.clone())); }, {ic("target", "m")} span { "Start" } }
                                button { class: "btn", id: "arm-cancel", onclick: move |_| arming.set(false), span { "Cancel" } }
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

#[cfg(test)]
pub mod tests {
    use super::*;
    use pp_contracts::GroupSource;

    pub fn render(rail: Rail, selected: Option<&str>, pane: Pane) -> String {
        render_with(rail, selected, pane, None)
    }

    pub fn render_with(
        rail: Rail,
        selected: Option<&str>,
        pane: Pane,
        observer: Option<ObserverView>,
    ) -> String {
        render_full(rail, selected, pane, observer, None)
    }

    pub fn render_full(
        rail: Rail,
        selected: Option<&str>,
        pane: Pane,
        observer: Option<ObserverView>,
        form: Option<RoomForm>,
    ) -> String {
        render_read(rail, selected, pane, observer, form, None, HashMap::new())
    }

    pub fn render_engine(engine: Option<String>) -> String {
        let (rail, pane) = (Rail::Ready(groups()), Pane::Idle);
        render_read_e(rail, None, pane, None, None, None, HashMap::new(), engine)
    }

    pub fn render_read(
        rail: Rail,
        selected: Option<&str>,
        pane: Pane,
        observer: Option<ObserverView>,
        form: Option<RoomForm>,
        read: Option<ReadView>,
        badges: HashMap<String, usize>,
    ) -> String {
        render_read_e(rail, selected, pane, observer, form, read, badges, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_read_e(
        rail: Rail,
        selected: Option<&str>,
        pane: Pane,
        observer: Option<ObserverView>,
        form: Option<RoomForm>,
        read: Option<ReadView>,
        badges: HashMap<String, usize>,
        engine: Option<String>,
    ) -> String {
        render_all(
            rail,
            selected,
            pane,
            observer,
            form,
            read,
            badges,
            engine,
            vec![],
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_all(
        rail: Rail,
        selected: Option<&str>,
        pane: Pane,
        observer: Option<ObserverView>,
        form: Option<RoomForm>,
        read: Option<ReadView>,
        badges: HashMap<String, usize>,
        engine: Option<String>,
        stalled: Vec<StalledView>,
    ) -> String {
        render_all_o(
            rail, selected, pane, observer, form, read, badges, engine, stalled, false, None,
        )
    }

    thread_local! {
        static TEST_REMOVE: std::cell::RefCell<Option<RemoveForm>> = const { std::cell::RefCell::new(None) };
        static TEST_PAGE: std::cell::Cell<Page> = const { std::cell::Cell::new(Page::Chat) };
        static TEST_NOTICE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
        static TEST_STAGE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
        static TEST_SHOWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static TEST_OBS2: std::cell::RefCell<Option<ObserverView>> = const { std::cell::RefCell::new(None) };
    }

    /// Render the selected hosted room on its Observer page.
    pub fn tasks_page(lines: Vec<Line>, read: Option<ReadView>, o: ObserverView) -> String {
        TEST_PAGE.with(|p| p.set(Page::Tasks));
        let h = render_all_o(
            Rail::Ready(groups()),
            Some("hosted:a"),
            Pane::Ready {
                lines,
                omitted: None,
            },
            Some(o),
            None,
            read,
            HashMap::new(),
            None,
            vec![],
            false,
            None,
        );
        TEST_PAGE.with(|p| p.set(Page::Chat));
        h
    }

    pub fn observer_page(lines: Vec<Line>, read: Option<ReadView>, o: ObserverView) -> String {
        TEST_PAGE.with(|p| p.set(Page::Observer));
        let h = render_all_o(
            Rail::Ready(groups()),
            Some("hosted:a"),
            Pane::Ready {
                lines,
                omitted: None,
            },
            Some(o),
            None,
            read,
            HashMap::new(),
            None,
            vec![],
            false,
            None,
        );
        TEST_PAGE.with(|p| p.set(Page::Chat));
        h
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_all_o(
        rail: Rail,
        selected: Option<&str>,
        pane: Pane,
        observer: Option<ObserverView>,
        form: Option<RoomForm>,
        read: Option<ReadView>,
        badges: HashMap<String, usize>,
        engine: Option<String>,
        stalled: Vec<StalledView>,
        open: bool,
        doing: Option<Doing>,
    ) -> String {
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
            doing: Option<Doing>,
        }
        fn wrap(p: W) -> Element {
            rsx! { View { rail: p.rail, selected: p.selected, pane: p.pane, observer: if TEST_STAGE.with(|s| s.get()) == 1 { TEST_OBS2.with(|o| o.borrow().clone()) } else { p.observer }, draft: String::new(), notice: TEST_NOTICE.with(|n| n.borrow().clone()), engine: p.engine, boards: vec![], remove: TEST_REMOVE.with(|r| r.borrow().clone()), on_remove_open: |_| {}, on_remove_typed: |_| {}, on_remove_cancel: |_| {}, on_remove_confirm: |_| {}, on_continue: |_| {}, on_resume_members: |_| {}, on_adopt: |_| {}, on_draft: |_| {}, on_send: |_| {}, on_stop: |_| {}, members: vec![("m-chair".into(), "Chair".into()), ("m2".into(), "EM".into())], on_select: |_| {}, on_arm: |_| {}, on_pause: |_| {}, on_refresh: |_| {}, form: p.form, on_new_room: |_| {}, on_import: |_| {}, on_form: |_| {}, on_form_submit: |_| {}, on_form_cancel: |_| {}, read: p.read, badges: p.badges, on_reply: |_| {}, on_dismiss: |_| {}, on_mark_read: |_| {}, stalled: p.stalled, on_retry_task: |_| {}, on_ignore_task: |_| {}, on_release_card: |_| {}, on_request_briefing: |_| {}, doing: p.doing, on_answer: |_| {}, open_shown: TEST_SHOWN.with(|n| n.get()), open_page: if p.open { Page::Chat } else { TEST_PAGE.with(|p| p.get()) }, on_back: |_| {}, on_dismiss_notice: |_| {} } }
        }
        let mut vd = VirtualDom::new_with_props(
            wrap,
            W {
                rail,
                selected: selected.map(Into::into),
                pane,
                observer,
                form,
                read,
                badges,
                engine,
                stalled,
                open,
                doing,
            },
        );
        vd.rebuild_in_place();
        // a second observer, if a test set one: render it as an UPDATE, so the keyed diff runs (SSR alone never diffs)
        if TEST_OBS2.with(|o| o.borrow().is_some()) {
            TEST_STAGE.with(|s| s.set(1));
            vd.mark_dirty(ScopeId::APP);
            let _ = vd.render_immediate_to_vec();
            TEST_STAGE.with(|s| s.set(0));
        }
        // the stylesheet (with the embedded font) would drown every assertion message
        let html = dioxus_ssr::render(&vd);
        match (html.find("<style>"), html.find("</style>")) {
            (Some(a), Some(b)) if b > a => format!("{}{}", &html[..a], &html[b + 8..]),
            _ => html,
        }
    }

    fn groups() -> Vec<GroupSummary> {
        vec![
            GroupSummary {
                key: "hosted:a".into(),
                name: "Alpha".into(),
                source: GroupSource::Hosted,
                members: 2,
                omitted: None,
            },
            GroupSummary {
                key: "mirror:id:z".into(),
                name: "Zed".into(),
                source: GroupSource::DesktopMirror,
                members: 3,
                omitted: Some(5),
            },
        ]
    }

    fn line(a: &str, user: bool, t: &str) -> Line {
        Line {
            id: format!("{a}1"),
            author: a.into(),
            is_user: user,
            text: t.into(),
            at: 3_600.0 * 14.0 + 60.0 * 5.0,
        }
    }

    fn obs(can_arm: bool) -> ObserverView {
        ObserverView {
            headline: String::new(),
            owner_note: String::new(),
            sends_note: if can_arm {
                "Writing is off for this room.".into()
            } else {
                String::new()
            },
            activity: "Nothing new.".into(),
            hold: Some("d11_disabled: refused".into()),
            target: Some("“ship it”".into()),
            outstanding: None,
            facts: vec![("Rounds".into(), "0 of 20".into())],
            attention: vec!["<b>x</b> hostile".into()],
            can_arm,
            can_pause: !can_arm,
            sends_on: !can_arm,
            board: None,
            link_marker: Some("Konklav-Link: {\"v\":1}".into()),
            tasks: vec!["t1 — <i>x</i> · running".into()],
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
            technical: vec![("Read up to message".into(), "9".into())],
        }
    }

    #[allow(dead_code)] // unused test fixture; kept until its removal is decided
    fn observer_view_off() -> ObserverView {
        // writing off, not started: the fixture "can arm, cannot pause, cannot write"
        let mut o = obs(true);
        o.armed = false;
        o.has_record = false;
        o
    }

    /// The same room on each of its screens (default = the field while something needs you, the conversation otherwise).
    fn on_page(
        pg: Page,
        lines: Vec<Line>,
        read: Option<ReadView>,
        o: Option<ObserverView>,
        stalled: Vec<StalledView>,
        doing: Option<Doing>,
    ) -> String {
        TEST_PAGE.with(|p| p.set(pg));
        let h = render_all_o(
            Rail::Ready(groups()),
            Some("hosted:a"),
            Pane::Ready {
                lines,
                omitted: None,
            },
            o,
            None,
            read,
            [("hosted:a".to_string(), 2usize)].into(),
            None,
            stalled,
            false,
            doing,
        );
        TEST_PAGE.with(|p| p.set(Page::Chat));
        h
    }

    /// The summary screen.
    fn spage(lines: Vec<Line>, read: ReadView, o: Option<ObserverView>) -> String {
        on_page(Page::Room, lines, Some(read), o, vec![], None)
    }

    /// Text a person sees: tags dropped, message bodies and raw system text left out, plus the words icons and fields announce.
    fn visible_words(html: &str) -> String {
        let mut s = html.to_string();
        // the icon sprite (no text) and message bodies (somebody else's words)
        for marker in [
            "class=\"tx prose\"",
            "class=\"mono",
            "class=\"code\"",
            "class=\"drow small mono\"",
        ] {
            while let Some(at) = s.find(marker) {
                let open = s[..at].rfind('<').unwrap();
                let tag_end = s[open..].find('>').map(|i| open + i + 1).unwrap();
                let name = s[open + 1..].split([' ', '>']).next().unwrap().to_string();
                let close = format!("</{name}>");
                let end = s[tag_end..]
                    .find(&close)
                    .map_or(tag_end, |i| tag_end + i + close.len());
                s.replace_range(open..end, " ");
            }
        }
        let mut out = String::new();
        let mut rest = s.as_str();
        while let Some(i) = rest.find('<') {
            out.push_str(&rest[..i]);
            out.push(' ');
            let Some(j) = rest[i..].find('>') else { break };
            let tag = &rest[i..i + j];
            for attr in ["aria-label=\"", "title=\"", "placeholder=\""] {
                if let Some(a) = tag.find(attr) {
                    let v = &tag[a + attr.len()..];
                    out.push_str(&format!(" {} ", &v[..v.find('"').unwrap_or(v.len())]));
                }
            }
            rest = &rest[i + j + 1..];
        }
        out.push_str(rest);
        out.replace("&#39;", "'").replace("&#38;", "&")
    }

    /// App words nobody under ten should have to meet. (Kanban, Chair, Hermes, council, room, member, profile are the product's own names.)
    const JARGON: &[&str] = &[
        "arm",
        "armed",
        "arming",
        "observer",
        "native",
        "continuation",
        "allowlist",
        "allowlisted",
        "hosted",
        "mirror",
        "card",
        "cards",
        "token",
        "tokens",
        "ownership",
        "owner",
        "root",
        "roots",
        "seq",
        "trigger",
        "triggers",
        "reconcile",
        "backoff",
        "disband",
        "handle",
        "engine",
        "gateway",
        "process",
        "tagged",
        "posting",
        "sends",
        "stalled",
        "dismiss",
        "adopt",
        "adopting",
        "bound",
        "unverified",
        "queued",
        "delivered",
        "pending",
        "fulfilled",
        "fulfilment",
        "settled",
        "boundary",
        "untick",
    ];

    fn jargon_in(text: &str) -> Vec<String> {
        text.to_lowercase()
            .split(|c: char| !(c.is_alphanumeric() || c == '\''))
            .filter(|w| JARGON.contains(w))
            .map(String::from)
            .collect()
    }

    fn fixture_unmarked(o: &mut ObserverView) {
        o.hold = None;
        o.attention = vec![];
        o.technical = vec![("Read up to message".into(), "9".into())];
    }

    #[test]
    fn autopilot_page_shows_state_controls_writing_off_and_escapes_text() {
        let h = observer_page(vec![], None, obs(true));
        assert!(
            h.contains("id=\"observer\"")
                && h.contains("Autopilot")
                && h.contains("id=\"compose-off\"")
                && h.contains("Writing is off for this room.")
                && h.contains("pp-app --allow-sends a"),
            "{h}"
        );
        assert!(
            h.contains("id=\"arm\"") && !h.contains("id=\"pause\"") && !h.contains("id=\"stop\""),
            "can start, never Pause; writing off: never Stop"
        );
        assert!(
            h.contains("Check now")
                && h.contains("Read up to message")
                && h.contains("Working on")
                && h.contains("Last check")
        );
        assert!(
            !h.contains("id=\"chair\""),
            "the Chair/Kanban picker exists only in the Start sheet"
        );
        assert!(
            !h.contains("<b>x</b>") && h.contains("&#60;b&#62;x&#60;/b&#62; hostile"),
            "attention text must be escaped as text"
        );
        assert!(
            h.contains("id=\"technical\"") && h.contains("d11_disabled"),
            "raw system text sits under Technical"
        );
        let h = observer_page(vec![], None, obs(false));
        assert!(
            h.contains("id=\"pause\"")
                && !h.contains("id=\"arm\"")
                && h.contains("id=\"stop\"")
                && h.contains("Stop the council")
        );
        assert!(
            !h.contains("id=\"compose-off\"") && !h.contains("id=\"sends-note\""),
            "nothing to say when writing is on"
        );
        assert!(
            h.contains(">On<") || h.contains(">On</div>"),
            "the state is one word: {h}"
        );
    }

    #[test]
    fn the_autopilot_word_is_one_plain_word_for_each_state() {
        let word = |f: &dyn Fn(&mut ObserverView)| {
            let mut o = obs(false);
            f(&mut o);
            let h = observer_page(vec![], None, o);
            let at = h.find("class=\"big\">").unwrap() + 12;
            h[at..at + h[at..].find('<').unwrap()].to_string()
        };
        assert_eq!(word(&|_| {}), "On");
        assert_eq!(
            word(&|o| {
                o.armed = false;
                o.has_record = false;
            }),
            "Off"
        );
        assert_eq!(
            word(&|o| {
                o.armed = false;
                o.has_record = true;
                o.disarm = Disarm::User;
            }),
            "Paused"
        );
        assert_eq!(
            word(&|o| {
                o.armed = false;
                o.has_record = true;
                o.disarm = Disarm::Stop;
            }),
            "Stopped"
        );
        assert_eq!(
            word(&|o| {
                o.armed = false;
                o.has_record = true;
                o.disarm = Disarm::ChairDone;
            }),
            "Done"
        );
        // Start / Start again / Continue
        let btn = |f: &dyn Fn(&mut ObserverView)| {
            let mut o = obs(true);
            f(&mut o);
            let h = observer_page(vec![], None, o);
            let at = h.find("id=\"arm\"").unwrap();
            let seg = &h[at..at + 400];
            ["Start again", "Continue", "Start"]
                .into_iter()
                .find(|w| seg.contains(&format!("<span>{w}</span>")))
                .unwrap_or("?")
                .to_string()
        };
        assert_eq!(
            btn(&|o| {
                o.armed = false;
                o.has_record = false;
            }),
            "Start"
        );
        assert_eq!(
            btn(&|o| {
                o.armed = false;
                o.has_record = true;
                o.disarm = Disarm::Stop;
            }),
            "Start again"
        );
        assert_eq!(
            btn(&|o| {
                o.armed = false;
                o.has_record = true;
                o.disarm = Disarm::User;
            }),
            "Continue"
        );
    }

    #[test]
    fn new_room_button_is_always_there_and_copy_only_for_desktop_groups() {
        let hosted = render_with(
            Rail::Ready(groups()),
            Some("hosted:a"),
            Pane::Ready {
                lines: vec![],
                omitted: None,
            },
            None,
        );
        assert!(hosted.contains("id=\"new-room\"") && !hosted.contains("import-room"));
        let mirror = render_with(
            Rail::Ready(groups()),
            Some("mirror:id:z"),
            Pane::Ready {
                lines: vec![],
                omitted: Some(5),
            },
            None,
        );
        assert!(mirror.contains("id=\"import-room\"") && mirror.contains("Make a copy"));
    }

    #[test]
    fn the_form_replaces_the_pane_lists_profiles_defaults_writing_off_and_escapes_text() {
        use crate::roomform::{MemberRow, RoomForm};
        use pp_hermes::groups::ProfileInfo;
        let mut f = RoomForm::blank(vec![ProfileInfo {
            name: "forge".into(),
            display_name: "Forge".into(),
            model: "qwen".into(),
        }]);
        f.name = "<b>x</b>".into();
        f.members = vec![MemberRow {
            profile: "forge".into(),
            handle: "chair".into(),
            display: "Chair".into(),
        }];
        f.notes = vec!["note <i>one</i>".into()];
        f.error = Some("Member 1: pick a profile.".into());
        let h = render_full(
            Rail::Ready(groups()),
            Some("hosted:a"),
            Pane::Ready {
                lines: vec![line("bob", false, "TRANSCRIPT")],
                omitted: None,
            },
            None,
            Some(f.clone()),
        );
        assert!(
            h.contains("id=\"roomform\"") && !h.contains("TRANSCRIPT"),
            "form replaces the conversation"
        );
        assert!(
            h.contains("forge — qwen")
                && h.contains("id=\"rf-create\"")
                && h.contains("id=\"rf-cancel\"")
                && h.contains("id=\"rf-add\"")
        );
        assert!(
            h.contains("id=\"rf-error\"") && h.contains("pick a profile"),
            "a server error is shown beside Create"
        );
        assert!(
            !h.contains("<b>x</b>") && !h.contains("<i>one</i>"),
            "user/room text is escaped"
        );
        let switch = |h: &str, id: &str| {
            let at = h.find(&format!("id=\"{id}\"")).unwrap();
            h[at..at + h[at..].find('>').unwrap()].to_string()
        };
        assert!(
            h.contains("id=\"rf-allow\"")
                && switch(&h, "rf-allow").contains("aria-checked=\"false\""),
            "writing is off by default"
        );
        assert!(
            switch(&h, "rf-makeboard").contains("aria-checked=\"true\"")
                && h.contains("id=\"rf-boardslug\"")
                && h.contains("value=\"konklav-room\""),
            "a Kanban is offered by default"
        );
        assert!(
            h.contains("Own Kanban")
                && h.contains("Let the app write here")
                && h.contains("Pick a profile")
        );
        f.allow_sends = true;
        let on = render_full(
            Rail::Ready(groups()),
            Some("hosted:a"),
            Pane::Idle,
            None,
            Some(f.clone()),
        );
        assert!(switch(&on, "rf-allow").contains("aria-checked=\"true\""));
        // Create is drawn only while the form is valid; otherwise the first problem stands in its place
        assert!(h.contains("id=\"rf-create\"") && !h.contains("id=\"rf-problem\""));
        f.name = "".into();
        let bad = render_full(
            Rail::Ready(groups()),
            Some("hosted:a"),
            Pane::Idle,
            None,
            Some(f.clone()),
        );
        assert!(
            !bad.contains("id=\"rf-create\"")
                && bad.contains("id=\"rf-problem\"")
                && bad.contains("Give the room a name.")
        );
        f.name = "x".into();
        f.members.clear();
        let none = render_full(
            Rail::Ready(groups()),
            Some("hosted:a"),
            Pane::Idle,
            None,
            Some(f),
        );
        assert!(!none.contains("id=\"rf-create\"") && none.contains("Add at least one member."));
        let imp = RoomForm::from_mirror(
            "Zed",
            &pp_contracts::MirrorRoom {
                name: Some("Zed".into()),
                room_id: None,
                members: vec![],
                log: vec![],
                omitted: None,
            },
            vec![],
        );
        let h = render_full(
            Rail::Ready(groups()),
            Some("mirror:id:z"),
            Pane::Idle,
            None,
            Some(imp),
        );
        assert!(h.contains("Copy “Zed”") && h.contains("The new room starts empty"));
    }

    // ── reading aids ──
    fn hline(seq: i64, who: &str, user: bool, text: &str, at: f64) -> Line {
        Line {
            id: format!("room:{seq}"),
            author: if user {
                "You".into()
            } else {
                format!("member:m-{who}")
            },
            is_user: user,
            text: text.into(),
            at,
        }
    }

    fn council() -> Vec<Line> {
        vec![
            hline(1, "", true, "build it", 1000.0),
            hline(2, "lead", false, "**GREEN — go ahead with the edit.**\n\nDetails follow.", 1010.0),
            hline(3, "scout", false, &format!("{} <script>alert(1)</script>", "long attestation text. ".repeat(60)), 1020.0),
            hline(4, "", true, "Konklav continuation — automation; host attribution may be User(user).\nPending linked-work milestones (coalesced into this one root):\n- task t_5ecd3019 completed (event 6218)\n\nQuestion", 1030.0),
            hline(5, "lead", false, "@user, **yes or no: may the Executor edit <b>the file</b>?**", 1100.0),
            hline(6, "scout", false, "@user @lead — logged.", 1110.0),
        ]
    }

    fn rv(lines: &[Line], last_seen: i64) -> ReadView {
        crate::readview::build(
            lines,
            Some("m-lead"),
            "hosted:a",
            true,
            last_seen,
            1300.0,
            &|_| false,
        )
    }

    /// The conversation.
    fn tpage(lines: Vec<Line>, read: ReadView, o: Option<ObserverView>) -> String {
        on_page(Page::Chat, lines, Some(read), o, vec![], None)
    }

    /// The room's own screen: the field while something needs you, the conversation otherwise.
    fn page(lines: Vec<Line>, read: ReadView, o: Option<ObserverView>) -> String {
        on_page(Page::Field, lines, Some(read), o, vec![], None)
    }

    #[test]
    fn the_field_shows_the_question_escaped_with_reply_only_when_writing_is_allowed() {
        let lines = council();
        let h = page(lines.clone(), rv(&lines, 0), Some(obs(false))); // writing on
        assert!(
            h.contains("id=\"needs-you\"")
                && h.contains("Needs you · 1 of 1")
                && h.contains("waiting 3 min"),
            "{h}"
        );
        assert!(
            h.contains("yes or no: may the Executor edit") && !h.contains("<b>the file</b>"),
            "question text is escaped"
        );
        assert!(h.contains("icap reply") && h.contains("icap dismiss") && h.contains("icap jump"));
        assert!(h.contains("Reply") && h.contains("Ignore") && h.contains("See message"));
        assert!(h.contains("asked again 1×"));
        let off = page(lines.clone(), rv(&lines, 0), Some(obs(true))); // writing off
        assert!(
            off.contains("Needs you · 1 of 1")
                && !off.contains("icap reply")
                && off.contains("Answering here needs writing to be on")
        );
        assert!(
            off.contains("icap dismiss"),
            "ignoring never needs write permission"
        );
        let none = page(
            lines.clone(),
            crate::readview::build(&lines, Some("m-lead"), "hosted:a", true, 0, 1300.0, &|_| {
                true
            }),
            Some(obs(false)),
        );
        assert!(
            !none.contains("id=\"needs-you\"") && !none.contains("Needs you ·"),
            "ignored questions leave the field"
        );
    }

    #[test]
    fn the_answer_column_is_options_then_three_equal_tiles_in_the_field_and_in_the_conversation() {
        let lines = vec![hline(
            1,
            "lead",
            false,
            "Ask-Owner: Ship Friday or wait? | Ship Friday / Wait",
            1000.0,
        )];
        let read = rv(&lines, 0);
        let field = page(lines.clone(), read.clone(), Some(obs(false)));
        let chat = tpage(lines, read, Some(obs(false)));
        for (what, h) in [("field", field), ("chat", chat)] {
            let aside = &h[h
                .find("class=\"aside\"")
                .unwrap_or_else(|| panic!("{what}: no answer column"))..];
            let opt1 = aside.find("btn pri opt").unwrap();
            let tiles = aside.find("class=\"ic3\"").unwrap();
            assert!(
                opt1 < tiles,
                "{what}: the options come first, then the tiles"
            );
            assert!(
                aside.matches("btn pri opt").count() == 2
                    && aside[tiles..].matches("class=\"icap").count() == 3,
                "{what}: two options, three tiles"
            );
            assert!(
                aside.contains("Ship Friday") && aside.contains(">Wait<")
                    || aside.contains("<span>Wait</span>"),
                "{what}"
            );
            assert!(
                !aside.contains("id=\"confirm-box\""),
                "{what}: nothing is confirmed until clicked"
            );
        }
        let h = page(
            vec![hline(
                1,
                "lead",
                false,
                "Ask-Owner: Ship Friday or wait? | Ship Friday / Wait",
                1000.0,
            )],
            rv(
                &[hline(
                    1,
                    "lead",
                    false,
                    "Ask-Owner: Ship Friday or wait? | Ship Friday / Wait",
                    1000.0,
                )],
                0,
            ),
            Some(obs(false)),
        );
        assert!(h.contains("marked question"));
    }

    #[test]
    fn a_question_owns_the_action_so_home_offers_none_and_a_calm_home_offers_one() {
        let lines = council();
        for pg in [Page::Room, Page::Field, Page::Chat] {
            let h = on_page(
                pg,
                lines.clone(),
                Some(rv(&lines, 0)),
                Some(obs(false)),
                vec![],
                None,
            );
            assert!(
                !h.contains("class=\"hact\"")
                    && !h.contains("id=\"pause\"")
                    && !h.contains("id=\"arm\""),
                "{pg:?}: a question owns the action"
            );
        }
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        let h = on_page(
            Page::Room,
            lines[..3].to_vec(),
            Some(calm.clone()),
            Some(obs(false)),
            vec![],
            None,
        );
        assert!(
            h.contains("class=\"hact\"")
                && h.contains("id=\"pause\"")
                && h.contains("aria-label=\"Pause\""),
            "calm: one header action, a plain Pause icon"
        );
        assert!(
            !h.contains("class=\"fitem") && !h.contains("class=\"msgs"),
            "home is not the conversation"
        );
        let mut o = obs(true);
        o.armed = false;
        let h = on_page(
            Page::Room,
            lines[..3].to_vec(),
            Some(calm.clone()),
            Some(o),
            vec![],
            None,
        );
        assert!(h.contains("id=\"arm\"") && h.contains("Start"));
        // the conversation has no autopilot controls at all: they live on home
        let c = on_page(
            Page::Chat,
            lines[..3].to_vec(),
            Some(calm),
            Some(obs(false)),
            vec![],
            None,
        );
        assert!(
            !c.contains("id=\"pause\"")
                && !c.contains("id=\"arm\"")
                && !c.contains("id=\"open-observer\"")
                && c.contains("class=\"msgs")
        );
    }

    #[test]
    fn the_summary_answers_whether_you_are_needed_and_lists_the_chairs_call() {
        let lines = council();
        let h = spage(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(
            h.contains("id=\"statusbar\"")
                && h.contains(">Needs you<")
                && h.contains("1 question for you."),
            "{h}"
        );
        assert!(
            h.contains("Chair says") && h.contains("vw g") && h.contains("go ahead with the edit.")
        );
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        let mut o = obs(false);
        o.cards_running = 0;
        let h2 = spage(lines[..3].to_vec(), calm, Some(o));
        assert!(h2.contains("Nothing for you to do.") && !h2.contains("id=\"needs-you\""));
        // the observation service has not answered: questions still show and the room can still be opened
        let h3 = page(lines.clone(), rv(&lines, 0), None);
        assert!(
            h3.contains("id=\"needs-you\"") && !h3.contains("id=\"pause\""),
            "{h3}"
        );
        let home = spage(lines.clone(), rv(&lines, 0), None);
        assert!(
            home.contains("id=\"open-transcript\"")
                && !home.contains("id=\"pause\"")
                && !home.contains("id=\"open-tasks\""),
            "without the service: messages can be opened, there is no autopilot and no tasks"
        );
    }

    #[test]
    fn messages_are_shown_in_full_and_nothing_folds_or_unfolds() {
        let lines = council();
        let h = tpage(lines.clone(), rv(&lines, 0), None);
        assert!(
            h.contains("long attestation text.")
                && !h.contains("collapsedmsg")
                && !h.contains("Show full message"),
            "long messages are shown whole"
        );
        assert!(
            !h.contains("<script>alert(1)</script>"),
            "message text is never raw HTML"
        );
        assert!(
            h.contains("msg auto") && h.contains("Pending linked-work milestones"),
            "app rounds are shown in full too"
        );
        assert!(
            h.contains("id=\"m-3\"") && h.contains("id=\"m-5\""),
            "every message has an anchor for jump-to"
        );
        assert!(h.contains("asks you") && h.contains("mentions you"));
        for bad in [
            "<details",
            "<summary",
            "aria-expanded",
            "Collapse",
            "linkbtn expand",
            ">show<",
            ">hide<",
        ] {
            assert!(!h.contains(bad), "no fold/unfold control anywhere: {bad}");
        }
    }

    #[test]
    fn a_stalled_turn_is_a_waiting_screen_with_skip_and_retry_only_where_writing_is_allowed() {
        let lines = council();
        let st = vec![crate::readview::stalled_view(
            "retry",
            "dtask:abc",
            Some(&crate::readview::StalledDetail {
                member: "hermione".into(),
                reason: "member_unavailable".into(),
                round: 1,
                at: 1000.0,
            }),
        )];
        let go = |writing_off: bool| {
            on_page(
                Page::Field,
                lines.clone(),
                Some(rv(&lines, 0)),
                Some(obs(writing_off)),
                st.clone(),
                None,
            )
        };
        let on = go(false);
        assert!(
            on.contains("id=\"stalled\"")
                && on.contains("1 turn did not run")
                && on.contains("Your call")
                && (on.contains("hermione&#39;s turn in round 2 did not run")
                    || on.contains("hermione's turn in round 2 did not run")),
            "{on}"
        );
        assert!(
            on.contains("id=\"ignore\"") && on.contains("Carry on") && on.contains("Run again"),
            "the working option is the primary one"
        );
        assert!(
            on.contains("id=\"retry\"") && !on.contains("id=\"retry-yes\""),
            "retry asks first; nothing is confirmed by default"
        );
        let off = go(true);
        assert!(
            off.contains("id=\"stalled\"")
                && !off.contains("id=\"retry\"")
                && off.contains("id=\"ignore\""),
            "skipping is local, so it needs no write permission; retry does"
        );
        let none = on_page(
            Page::Field,
            lines.clone(),
            Some(rv(&lines, 0)),
            Some(obs(false)),
            vec![],
            None,
        );
        assert!(!none.contains("id=\"stalled\""));
    }

    #[test]
    fn the_engine_banner_shows_only_while_hermes_is_down() {
        assert!(!render_engine(None).contains("id=\"engine-banner\""));
        let h = render_engine(Some(
            "Hermes is restarting (try 1). Nothing is lost.".into(),
        ));
        assert!(h.contains("id=\"engine-banner\"") && h.contains("restarting (try 1)"));
    }

    #[test]
    fn timestamps_are_plain_for_people_and_full_on_hover() {
        let t = fmt_time(1_792_617_335.0);
        let b = t.as_bytes();
        assert!(
            t.len() == 16 && b[2] == b'-' && b[5] == b'-' && b[10] == b' ' && b[13] == b':',
            "{t}"
        );
        assert!(
            fmt_time_full(1_792_617_335.0).len() >= 22,
            "{}",
            fmt_time_full(1_792_617_335.0)
        );
        assert_eq!(fmt_time(f64::MAX), "—", "out-of-range never panics");
        // today: just the time; another day: day, month, time
        let same = fmt_when_at(1_792_617_335.0, 1_792_617_335.0 + 60.0);
        assert!(same.len() == 5 && same.as_bytes()[2] == b':', "{same}");
        let other = fmt_when_at(1_792_617_335.0, 1_792_617_335.0 + 3.0 * 86_400.0);
        assert!(
            other.len() >= 9
                && other.contains(' ')
                && other.chars().any(|c| c.is_ascii_alphabetic())
                && other.ends_with(&same),
            "{other} vs {same}"
        );
        assert_eq!(fmt_when_at(f64::MAX, 0.0), "—");
    }

    #[test]
    fn the_conversation_reads_oldest_to_newest_with_the_new_line_above_the_oldest_unread() {
        let lines = council();
        TEST_SHOWN.with(|n| n.set(100)); // all of it, so the whole order can be read
        let h = tpage(lines.clone(), rv(&lines, 3), None);
        TEST_SHOWN.with(|n| n.set(0));
        let pos = |id: &str| {
            h.find(&format!("id=\"m-{id}\""))
                .unwrap_or_else(|| panic!("m-{id} missing"))
        };
        assert!(
            pos("1") < pos("2")
                && pos("2") < pos("3")
                && pos("3") < pos("5")
                && pos("5") < pos("6"),
            "oldest message first, newest last"
        );
        let mark = h.find("id=\"newmark\"").unwrap();
        assert!(
            pos("3") < mark && mark < pos("5"),
            "the line sits between the last message you saw (3) and the oldest unread (5)"
        );
        let plain = on_page(
            Page::Chat,
            vec![line("a", false, "FIRST"), line("b", false, "SECOND")],
            Some(rv(
                &[line("a", false, "FIRST"), line("b", false, "SECOND")],
                0,
            )),
            None,
            vec![],
            None,
        );
        assert!(plain.find("FIRST").unwrap() < plain.find("SECOND").unwrap());
    }

    #[test]
    fn the_new_message_strip_the_marker_and_the_room_list_count_render() {
        let lines = council();
        let h = tpage(lines.clone(), rv(&lines, 3), None);
        assert!(
            h.contains("id=\"newmark\"") && h.contains("2 new messages"),
            "first unread council message is seq 5"
        );
        assert!(
            h.contains("id=\"unread\"")
                && h.contains("2 new")
                && h.contains("id=\"mark-read\"")
                && h.contains("Mark as read")
        );
        assert!(
            !h.contains("id=\"filters\"") && !h.contains("fchip"),
            "the owner never filters the conversation"
        );
        // the open room is a hot band with a number; a room that is not open shows its badge count
        let list = page(lines.clone(), rv(&lines, 3), Some(obs(false)));
        assert!(
            list.contains("room sel hot")
                && list.contains("class=\"n\"")
                && list.contains("Needs you")
        );
        let other = render_read(
            Rail::Ready(groups()),
            Some("mirror:id:z"),
            Pane::Idle,
            None,
            None,
            None,
            [("hosted:a".to_string(), 3usize)].into(),
        );
        assert!(other.contains("room hot") && other.contains(">3<") && other.contains("Needs you"));
        let fresh = tpage(lines.clone(), rv(&lines, 0), None);
        assert!(
            !fresh.contains("id=\"newmark\""),
            "first visit: everything is new, so no marker line"
        );
    }

    #[test]
    fn the_sent_log_lists_each_app_round_with_why_and_outcome() {
        let mut lines = council();
        lines.push(hline(7, "scout", false, "reply one two", 1190.0));
        let h = observer_page(lines.clone(), Some(rv(&lines, 0)), obs(false));
        assert!(
            h.contains("id=\"history-drawer\"")
                && h.contains("id=\"sent-log\"")
                && h.contains("Sent by the app · 1 round"),
            "{h}"
        );
        assert!(
            h.contains("t_5ecd3019")
                || h.contains("The app asked the council to continue")
                || h.contains("told the council")
        );
        assert!(h.contains("repl"), "outcome text is shown");
        let none = observer_page(
            lines[..3].to_vec(),
            Some(crate::readview::build(
                &lines[..3],
                Some("m-lead"),
                "hosted:a",
                true,
                0,
                1300.0,
                &|_| false,
            )),
            obs(false),
        );
        assert!(
            !none.contains("id=\"sent-log\"") && !none.contains("id=\"history-drawer\""),
            "no section when the app has sent nothing"
        );
    }

    #[test]
    fn a_read_view_that_does_not_match_the_lines_falls_back_to_plain_messages() {
        let lines = council();
        let mut r = rv(&lines, 0);
        r.rows.pop();
        let h = tpage(lines, r, None);
        assert!(
            h.contains("long attestation text.") && !h.contains("id=\"m-3\""),
            "plain fallback (no anchors, no markers)"
        );
    }

    #[test]
    fn tasks_can_be_added_only_when_allowed_and_the_task_text_is_escaped() {
        let mut o = obs(true);
        o.adopt_ok = true;
        o.mentioned = vec!["t_5ecd3019".into()];
        let h = tasks_page(vec![], None, o.clone());
        assert!(
            h.contains("id=\"adopt-id\"")
                && h.contains("Add a task")
                && h.contains("Named in the room")
                && h.contains("t_5ecd3019")
                && h.contains("never changed")
        );
        assert!(
            !h.contains("id=\"adopt\""),
            "the Add task button is drawn only once an id is typed"
        );
        assert!(
            h.contains("t1 — ") && !h.contains("<i>x</i>"),
            "task titles are text, never html"
        );
        o.adopt_ok = false;
        let h = tasks_page(vec![], None, o);
        assert!(!h.contains("adopt-id") && !h.contains("Named in the room"));
        let h = tasks_page(vec![], None, obs(true));
        assert!(
            h.contains("id=\"cards-drawer\"")
                && h.contains("id=\"link-marker\"")
                && h.contains("Konklav-Link")
                && h.contains("Task link")
        );
    }

    #[test]
    fn add_rounds_appears_only_when_the_limit_holds() {
        let mut o = obs(false);
        let room = |o: ObserverView| {
            TEST_PAGE.with(|p| p.set(Page::Field));
            let h = render_with(
                Rail::Ready(groups()),
                Some("hosted:a"),
                Pane::Ready {
                    lines: vec![],
                    omitted: None,
                },
                Some(o),
            );
            TEST_PAGE.with(|p| p.set(Page::Chat));
            h
        };
        assert!(!room(o.clone()).contains("continue-rounds"));
        o.rounds_used = 20; // the cap
        let h = room(o.clone());
        assert!(
            h.contains("id=\"rounds-block\"")
                && h.contains("id=\"continue-rounds\"")
                && h.contains("Add 10 rounds")
                && h.contains(">Limit reached<")
                || h.contains("Round limit"),
            "{h}"
        );
        o.rounds_cap = None; // "no limit" never shows it
        assert!(!room(o.clone()).contains("continue-rounds"));
        o.limit_hit = true; // unless the daemon is holding the next round
        assert!(room(o.clone()).contains("continue-rounds"));
        o.sends_on = false; // writing off: it can't be raised from here
        let off = room(o);
        assert!(
            !off.contains("id=\"rounds-continue\"") && off.contains("Writing is off, so the limit")
        );
    }

    #[test]
    fn default_chair_follows_the_current_members_not_the_first_render() {
        assert_eq!(default_chair(&[]), "");
        let m = vec![
            ("m-a".to_string(), "Scout".to_string()),
            ("m-c".to_string(), "Chair (forge)".to_string()),
        ];
        assert_eq!(default_chair(&m), "m-c");
        assert_eq!(
            default_chair(&[("m-a".into(), "Scout".into())]),
            "",
            "no chair-labelled member => none"
        );
    }

    #[test]
    fn compose_and_stop_only_appear_when_writing_is_on() {
        let room = |o: ObserverView| {
            render_with(
                Rail::Ready(groups()),
                Some("hosted:a"),
                Pane::Ready {
                    lines: vec![],
                    omitted: None,
                },
                Some(o),
            )
        };
        let off = room(obs(true));
        assert!(
            !off.contains("id=\"compose\"")
                && !off.contains("id=\"stop\"")
                && !off.contains("id=\"send\"")
                && (off.contains("Can&#39;t write") || off.contains("Can't write")),
            "{off}"
        );
        assert!(observer_page(vec![], None, obs(true)).contains("pp-app --allow-sends"));
        let on = room(obs(false));
        assert!(
            on.contains("id=\"compose\"")
                && on.contains("Write to the room…")
                && !on.contains("Can&#39;t write")
                && !on.contains("Can't write")
        );
        assert!(
            !on.contains("id=\"send\""),
            "Send is drawn only when there is something to send"
        );
        assert!(observer_page(vec![], None, obs(false)).contains("id=\"stop\""));
    }

    #[test]
    fn a_desktop_copy_has_no_autopilot() {
        let h = render(
            Rail::Ready(groups()),
            Some("mirror:id:z"),
            Pane::Ready {
                lines: vec![],
                omitted: None,
            },
        );
        assert!(
            !h.contains("Autopilot")
                && !h.contains("id=\"open-observer\"")
                && !h.contains("id=\"pause\"")
        );
    }

    #[test]
    fn the_room_list_names_each_state_in_one_word() {
        let h = render(Rail::Ready(groups()), None, Pane::Idle);
        assert!(h.contains("Alpha") && h.contains(">Room<"));
        assert!(h.contains("Zed") && h.contains(">View only<"));
        assert!(h.contains("Pick a room."));
    }

    #[test]
    fn rail_failure_is_visible_not_blank() {
        let h = render(Rail::Failed("boom".into()), None, Pane::Idle);
        assert!(h.contains("Can&#39;t reach Hermes.") || h.contains("Can't reach Hermes."));
        assert!(
            h.contains("Technical: boom"),
            "the raw error stays, labelled"
        );
    }

    #[test]
    fn a_desktop_copy_says_what_it_is_and_what_is_missing() {
        let lines = vec![line("You", true, "hi **there**")];
        let room = render(
            Rail::Ready(groups()),
            Some("mirror:id:z"),
            Pane::Ready {
                lines: lines.clone(),
                omitted: Some(5),
            },
        );
        assert!(
            room.contains("A copy of a Desktop group. You can look, not write.")
                && room.contains("At least 5 earlier messages")
                && room.contains("id=\"import-room\""),
            "{room}"
        );
        assert!(room.contains("<strong>there</strong>"));
        assert!(
            room.contains(&fmt_when(3_600.0 * 14.0 + 300.0)) && !room.contains(" UTC\""),
            "device-local time, no UTC label"
        );
        assert!(room.contains("class=\"msg you\""));
    }

    #[test]
    fn a_hosted_room_is_not_labelled_as_a_copy() {
        let l = vec![line("snape", false, "x")];
        let h = on_page(
            Page::Chat,
            l.clone(),
            Some(rv(&l, 0)),
            Some(obs(false)),
            vec![],
            None,
        );
        assert!(!h.contains("A copy of a Desktop group") && h.contains("room sel"));
    }

    #[test]
    fn hostile_message_text_cannot_inject_markup() {
        let l = vec![line(
            "evil",
            false,
            "<script>alert(1)</script><img src=x onerror=1>",
        )];
        let h = on_page(
            Page::Chat,
            l.clone(),
            Some(rv(&l, 0)),
            Some(obs(false)),
            vec![],
            None,
        );
        assert!(
            h.contains("class=\"msg") && !h.contains("<script>") && !h.contains("<img"),
            "the message is rendered, and escaped"
        );
    }

    #[test]
    fn an_empty_conversation_says_so() {
        let h = on_page(
            Page::Chat,
            vec![],
            Some(rv(&[], 0)),
            Some(obs(false)),
            vec![],
            None,
        );
        assert!(h.contains("No messages."));
    }

    fn brief_lines() -> Vec<Line> {
        let mut v = council();
        let n = v.len() as i64;
        let mk = |k: i64, who: &str, t: &str| Line {
            id: format!("room:{}", n + k),
            author: format!("member:m-{who}"),
            is_user: false,
            text: t.into(),
            at: 3_600.0 * 14.0 + 600.0 + k as f64,
        };
        v.push(mk(1, "lead", "Briefing: The shipping plan is chosen and the first part is being built.\n- Done: Plan approved\n- Now: Building part one\n- Next: Test it\n- Blocked: nothing"));
        v
    }

    #[test]
    fn the_summary_is_blocks_with_the_chairs_words_and_the_conversation_pins_one_line_of_it() {
        let lines = brief_lines();
        let h = spage(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(
            h.contains("id=\"briefing\"") && !h.contains(">Summary<"),
            "home has no 'Summary' heading"
        );
        assert!(
            h.contains("The shipping plan is chosen")
                && h.contains("id=\"briefing-points\"")
                && h.contains("Building part one")
        );
        assert!(
            h.contains("id=\"briefing-meta\"")
                && (h.contains(" ago · ") || h.contains("just now · ")),
            "when it was written and how many messages came since"
        );
        assert!(
            h.contains("class=\"say\"") && h.contains("class=\"blk"),
            "the Chair's words and every point are filled blocks"
        );
        assert!(
            !h.contains("class=\"msgs") && !h.contains("id=\"m-1\""),
            "no conversation on the summary"
        );
        for bad in ["<details", "<summary", "class=\"kv\"", "class=\"rule\""] {
            assert!(!h.contains(bad), "{bad}");
        }
        let t = tpage(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(
            t.contains("id=\"pin\"")
                && t.contains("The shipping plan is chosen")
                && t.contains("class=\"msgs")
                && t.contains("id=\"m-7\"")
        );
        assert!(
            !t.contains("id=\"briefing\"") && !t.contains("id=\"observer\""),
            "the conversation page is only the conversation"
        );
        let f = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(
            f.contains("id=\"needs-you\"")
                && f.contains("id=\"statusbar\"")
                && f.contains("id=\"back-home\""),
            "what needs you has its own screen, one step from home"
        );
    }

    #[test]
    fn without_a_chair_summary_the_page_says_so_and_shows_what_the_app_knows() {
        let lines = council();
        let h = spage(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(
            h.contains("id=\"briefing-none\"")
                && h.contains("No summary yet.")
                && h.contains("id=\"briefing-rules\"")
        );
        assert!(h.contains("Chair said GREEN"));
        assert!(!h.contains("id=\"briefing-stale\"") && !h.contains("id=\"briefing-older\""));
    }

    #[test]
    fn asking_the_chair_needs_writing_a_known_chair_and_no_waiting_room() {
        let lines = brief_lines();
        let go = |o: Option<ObserverView>, st: Vec<StalledView>| {
            on_page(Page::Room, lines.clone(), Some(rv(&lines, 0)), o, st, None)
        };
        let on = go(Some(obs(false)), vec![]);
        assert!(
            on.contains("id=\"briefing-ask\"")
                && on.contains("Ask for an update")
                && !on.contains("id=\"briefing-yes\""),
            "asks first; nothing is sent by default"
        );
        let off = go(Some(obs(true)), vec![]); // writing off
        assert!(
            !off.contains("id=\"briefing-ask\"") && !off.contains("id=\"briefing-why\""),
            "writing off is said by the tag, not repeated"
        );
        let nochair = {
            let mut o = obs(false);
            o.chair = None;
            let l = council();
            on_page(
                Page::Room,
                l.clone(),
                Some(crate::readview::build(
                    &l[..1],
                    None,
                    "hosted:a",
                    true,
                    0,
                    1300.0,
                    &|_| false,
                )),
                Some(o),
                vec![],
                None,
            )
        };
        assert!(!nochair.contains("id=\"briefing-ask\"") && nochair.contains("No Chair is known"));
        let held = go(
            Some(obs(false)),
            vec![crate::readview::stalled_view("retry", "dtask:x", None)],
        );
        assert!(!held.contains("id=\"briefing-ask\"") && held.contains("paused until you choose"));
        let mirror = render_all(
            Rail::Ready(groups()),
            Some("mirror:id:z"),
            Pane::Ready {
                lines: lines.clone(),
                omitted: None,
            },
            Some(obs(false)),
            None,
            Some(crate::readview::build(
                &lines,
                None,
                "mirror:id:z",
                false,
                0,
                9e9,
                &|_| false,
            )),
            HashMap::new(),
            None,
            vec![],
        );
        assert!(
            !mirror.contains("id=\"briefing-ask\"") && mirror.contains("A copy of a Desktop group")
        );
    }

    #[test]
    fn an_outstanding_request_shows_waiting_and_the_asking_progress_sits_in_the_summary() {
        let mut lines = council();
        let n = lines.len() as i64;
        lines.push(Line {
            id: format!("room:{}", n + 1),
            author: "You".into(),
            is_user: true,
            text: format!(
                "{} - sent\n@lead please",
                pp_core::root::BRIEFING_REQUEST_HEADER
            ),
            at: 3_600.0 * 14.0 + 700.0,
        });
        let h = on_page(
            Page::Room,
            lines.clone(),
            Some(rv(&lines, 0)),
            Some(obs(false)),
            vec![],
            None,
        );
        assert!(
            h.contains("id=\"briefing-waiting\"") || h.contains("id=\"briefing-overdue\""),
            "an unanswered request is visible"
        );
        assert!(
            !h.contains("id=\"briefing-ask\""),
            "no second request while one is outstanding"
        );
        // just clicked: the button is gone at once and the progress stands in its place, before the room has even logged the request
        let before = brief_lines();
        let dg = Doing {
            id: 1,
            target: Target::Briefing,
            title: "Asking the Chair".into(),
            text: "Sending the Chair one short message.".into(),
            done: false,
        };
        let h = on_page(
            Page::Room,
            before.clone(),
            Some(rv(&before, 0)),
            Some(obs(false)),
            vec![],
            Some(dg),
        );
        assert!(
            h.contains("id=\"doing\"")
                && h.contains("Asking the Chair")
                && !h.contains("id=\"briefing-ask\"")
                && h.contains("class=\"meter run\""),
            "{h}"
        );
    }

    #[test]
    fn a_hostile_summary_is_shown_as_plain_text() {
        let mut lines = council();
        let n = lines.len() as i64;
        lines.push(Line { id: format!("room:{}", n + 1), author: "member:m-lead".into(), is_user: false, text: "Briefing: <script>alert(1)</script> [x](javascript:alert(1))\n- Now: <img src=x onerror=alert(1)>".into(), at: 3_600.0 * 14.0 + 800.0 });
        for pg in [Page::Room, Page::Field, Page::Chat] {
            let h = on_page(
                pg,
                lines.clone(),
                Some(rv(&lines, 0)),
                Some(obs(false)),
                vec![],
                None,
            );
            assert!(
                !h.contains("<script>alert") && !h.contains("<img src=x"),
                "{pg:?}: raw markup never reaches the page"
            );
        }
    }

    #[test]
    fn failing_members_are_a_problem_screen_with_cause_and_advice_and_continue_only_while_rounds_are_held(
    ) {
        use pp_daemon::service::MemberTroubleStatus;
        let lines = council();
        let m = |persistent: bool| MemberTroubleStatus {
            member: "wizengamot-mcgonagall".into(),
            cause: if persistent {
                "out of credits".into()
            } else {
                "blocked by a content filter".into()
            },
            advice: "Add credit, or give this member another model in Hermes.".into(),
            persistent,
            failures: 3,
            since_at: 1_792_779_000.0,
            last_error: "HTTP 402: <b>spending-limit</b>".into(),
        };
        // healthy and nothing asked: calm conversation, no card at all
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        let h = on_page(
            Page::Field,
            lines[..3].to_vec(),
            Some(calm.clone()),
            Some(obs(false)),
            vec![],
            None,
        );
        assert!(!h.contains("id=\"member-trouble\""));
        // held: the whole screen is the problem; names the member, cause, advice, the escaped provider text and Fixed — continue
        let mut o = obs(false);
        o.member_trouble = vec![m(true)];
        o.trouble_held = true;
        let h = on_page(
            Page::Field,
            lines[..3].to_vec(),
            Some(calm.clone()),
            Some(o),
            vec![],
            None,
        );
        assert!(
            h.contains("class=\"fitem r\"")
                && h.contains("id=\"member-trouble\"")
                && h.contains("wizengamot-mcgonagall")
                && h.contains("out of credits")
                && h.contains("3 turns failed in a row"),
            "{h}"
        );
        assert!(
            h.contains("another model in Hermes")
                && h.contains("id=\"trouble-held\"")
                && h.contains("id=\"trouble-resume\"")
                && h.contains("Fixed — continue")
        );
        assert!(
            !h.contains("<b>spending-limit</b>"),
            "provider text is not rendered as html"
        );
        // an intermittent cause is listed (a red strip in the conversation) but never holds: no Continue button, no field
        let mut o = obs(false);
        o.member_trouble = vec![m(false)];
        let h = on_page(
            Page::Chat,
            lines[..3].to_vec(),
            Some(calm),
            Some(o),
            vec![],
            None,
        );
        assert!(
            h.contains("id=\"member-trouble\"")
                && !h.contains("id=\"trouble-resume\"")
                && !h.contains("id=\"trouble-held\"")
                && !h.contains("class=\"fitem")
        );
    }

    #[test]
    fn a_stuck_task_is_a_screen_with_skip_and_a_skipped_one_offers_to_wait_again() {
        use pp_daemon::service::StuckWorkStatus;
        let lines = council();
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        let task = |released: bool| StuckWorkStatus {
            task_id: "t_10824a04".into(),
            title: "Produce the <b>packet</b>".into(),
            assignee: "atelier".into(),
            status: "ready".into(),
            age: "17.6h".into(),
            reason: "Ready for 17.6h with no worker".into(),
            source: "hermes".into(),
            released,
        };
        let go = |o: ObserverView| {
            on_page(
                Page::Field,
                lines[..3].to_vec(),
                Some(calm.clone()),
                Some(o),
                vec![],
                None,
            )
        };
        assert!(
            !go(obs(false)).contains("id=\"stuck-work\""),
            "nothing when nothing is stuck"
        );
        let mut o = obs(false);
        o.stuck_work = vec![task(false)];
        let h = go(o);
        assert!(
            h.contains("id=\"stuck-work\"")
                && h.contains(">Stuck<")
                && h.contains("t_10824a04")
                && h.contains("atelier")
                && h.contains("17.6h")
                && h.contains("Ready for 17.6h with no worker"),
            "{h}"
        );
        assert!(
            h.contains("id=\"stuck-release-t_10824a04\"")
                && h.contains("Skip it")
                && !h.contains("id=\"stuck-wait-t_10824a04\"")
        );
        assert!(
            !h.contains("<b>packet</b>"),
            "task titles are text, never html"
        );
        let mut o = obs(false);
        o.stuck_work = vec![task(true)];
        let h = go(o);
        assert!(
            h.contains("id=\"stuck-wait-t_10824a04\"")
                && h.contains("Skipping it.")
                && h.contains("Wait again")
                && !h.contains("id=\"stuck-release-t_10824a04\"")
        );
    }

    #[test]
    fn a_needs_you_line_in_the_chairs_summary_becomes_a_labelled_question_and_the_round_count_is_shown(
    ) {
        let mut lines = council();
        let n = lines.len() as i64;
        // clear council()'s own open question by ending with a human message, then the Chair's summary
        lines.push(Line {
            id: format!("room:{}", n + 1),
            author: "You".into(),
            is_user: true,
            text: "ok".into(),
            at: 3_600.0 * 14.0 + 650.0,
        });
        lines.push(Line {
            id: format!("room:{}", n + 2),
            author: "member:m-lead".into(),
            is_user: false,
            text:
                "Briefing: design is ready\n- Now: waiting\n- Needs you: Approve the visual design?"
                    .into(),
            at: 3_600.0 * 14.0 + 700.0,
        });
        let mut o = obs(false);
        o.rounds_used = 40;
        o.rounds_cap = Some(40);
        let h = page(lines.clone(), rv(&lines, 0), Some(o.clone()));
        assert!(
            h.contains("id=\"needs-you\"")
                && h.contains("Approve the visual design?")
                && h.contains("id=\"from-briefing\"")
                && h.contains("from the Chair")
        );
        assert!(
            h.contains("id=\"rounds-block\"") && h.contains("id=\"rounds-continue\""),
            "the used-up limit is a screen of its own"
        );
        let s = spage(lines.clone(), rv(&lines, 0), Some(o));
        assert!(
            s.contains("id=\"rounds-line\"") && s.contains("40 / 40") && s.contains("class=\"segs"),
            "rounds are a number and a drawn meter"
        );
        // answering in the room clears it
        lines.push(Line {
            id: format!("room:{}", n + 3),
            author: "You".into(),
            is_user: true,
            text: "approved".into(),
            at: 3_600.0 * 14.0 + 800.0,
        });
        let h2 = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(
            !h2.contains("id=\"from-briefing\""),
            "a later message from you answers it"
        );
    }

    #[test]
    fn the_summary_draws_rounds_and_tasks_as_tiles_with_meters_and_an_open_ended_one_for_no_limit()
    {
        let lines = council();
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        let mut o = obs(false);
        o.rounds_used = 7;
        o.cards_running = 1;
        o.cards_total = 3;
        let h = spage(lines[..3].to_vec(), calm.clone(), Some(o.clone()));
        assert!(
            h.contains("class=\"tiles\"")
                && h.matches("class=\"tile\"").count() == 2
                && h.contains("7 / 20")
                && h.contains("1 / 3")
                && h.contains("Tasks running")
        );
        assert_eq!(h.matches("class=\"segs\"").count(), 2);
        o.rounds_cap = None;
        let h = spage(lines[..3].to_vec(), calm, Some(o));
        assert!(h.contains("(no limit)") && h.contains("segs full"));
    }

    #[test]
    fn every_icon_only_button_has_a_name_and_every_icon_is_hidden_from_readers() {
        TEST_NOTICE.with(|n| *n.borrow_mut() = Some("Sent.".into()));
        let lines = council();
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        let mut pages = vec![];
        for pg in [
            Page::Field,
            Page::Chat,
            Page::Room,
            Page::Observer,
            Page::Tasks,
        ] {
            pages.push(on_page(
                pg,
                lines.clone(),
                Some(rv(&lines, 3)),
                Some(obs(false)),
                vec![],
                None,
            ));
            pages.push(on_page(
                pg,
                lines[..3].to_vec(),
                Some(calm.clone()),
                Some(obs(false)),
                vec![],
                None,
            ));
        }
        for h in pages {
            for chunk in h.split("<button").skip(1) {
                let tag_end = chunk.find('>').unwrap();
                let (tag, rest) = (&chunk[..tag_end], &chunk[tag_end + 1..]);
                let inner = &rest[..rest.find("</button>").unwrap_or(rest.len())];
                let mut text = inner.to_string();
                while let Some(a) = text.find("<svg") {
                    let b = text[a..].find("</svg>").map_or(text.len(), |i| a + i + 6);
                    text.replace_range(a..b, "");
                }
                let text = text.replace("<span>", "").replace("</span>", "");
                if text.trim().is_empty() {
                    assert!(
                        tag.contains("aria-label="),
                        "icon-only button without a name: <button{tag}>"
                    );
                }
            }
            assert!(h.matches("<svg class=\"ic").count() == h.matches("<svg class=\"ic").count());
            for chunk in h.split("<svg class=\"ic").skip(1) {
                assert!(
                    chunk[..chunk.find('>').unwrap()].contains("aria-hidden=\"true\""),
                    "a decorative icon must be aria-hidden"
                );
            }
            assert!(
                h.contains("id=\"notice-dismiss\""),
                "the notice bar was part of what was checked"
            );
        }
        TEST_NOTICE.with(|n| *n.borrow_mut() = None);
    }

    #[test]
    fn no_screen_in_any_state_uses_app_jargon() {
        use pp_daemon::service::{MemberTroubleStatus, StuckWorkStatus};
        let lines = council();
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        let asked = rv(&lines, 3);
        type State = (String, Vec<Line>, ReadView, ObserverView, Vec<StalledView>);
        let mut states: Vec<State> = vec![];
        let st = vec![crate::readview::stalled_view(
            "retry",
            "dtask:abc",
            Some(&crate::readview::StalledDetail {
                member: "hermione".into(),
                reason: "member_unavailable".into(),
                round: 1,
                at: 1000.0,
            }),
        )];
        let mk = |f: &dyn Fn(&mut ObserverView)| {
            let mut o = obs(false);
            fixture_unmarked(&mut o);
            f(&mut o);
            o
        };
        states.push((
            "needs you".into(),
            lines.clone(),
            asked.clone(),
            mk(&|_| {}),
            vec![],
        ));
        states.push((
            "writing off".into(),
            lines.clone(),
            asked.clone(),
            mk(&|o| {
                o.sends_on = false;
                o.sends_note = "Writing is off for this room.".into();
            }),
            vec![],
        ));
        states.push((
            "waiting".into(),
            lines[..3].to_vec(),
            calm.clone(),
            mk(&|_| {}),
            st,
        ));
        states.push((
            "problem".into(),
            lines[..3].to_vec(),
            calm.clone(),
            mk(&|o| {
                o.trouble_held = true;
                o.headline = "forge can't work: out of credits. Fix it, then continue.".into();
                o.member_trouble = vec![MemberTroubleStatus {
                    member: "forge".into(),
                    cause: "out of credits".into(),
                    advice: "Add credit, or give this member another model in Hermes.".into(),
                    persistent: true,
                    failures: 3,
                    since_at: 0.0,
                    last_error: String::new(),
                }];
            }),
            vec![],
        ));
        states.push((
            "stuck".into(),
            lines[..3].to_vec(),
            calm.clone(),
            mk(&|o| {
                o.stuck_work = vec![StuckWorkStatus {
                    task_id: "t_1".into(),
                    title: "Produce".into(),
                    assignee: "atelier".into(),
                    status: "ready".into(),
                    age: "2h".into(),
                    reason: "Ready for 2h with no worker".into(),
                    source: "hermes".into(),
                    released: false,
                }];
            }),
            vec![],
        ));
        states.push((
            "limit".into(),
            lines[..3].to_vec(),
            calm.clone(),
            mk(&|o| {
                o.rounds_used = 20;
            }),
            vec![],
        ));
        states.push((
            "paused".into(),
            lines[..3].to_vec(),
            calm.clone(),
            mk(&|o| {
                o.armed = false;
                o.has_record = true;
                o.disarm = Disarm::User;
            }),
            vec![],
        ));
        states.push((
            "stopped".into(),
            lines[..3].to_vec(),
            calm.clone(),
            mk(&|o| {
                o.armed = false;
                o.has_record = true;
                o.disarm = Disarm::Stop;
            }),
            vec![],
        ));
        states.push((
            "done".into(),
            lines[..3].to_vec(),
            calm.clone(),
            mk(&|o| {
                o.armed = false;
                o.has_record = true;
                o.disarm = Disarm::ChairDone;
            }),
            vec![],
        ));
        states.push((
            "off".into(),
            lines[..3].to_vec(),
            calm.clone(),
            mk(&|o| {
                o.armed = false;
                o.has_record = false;
            }),
            vec![],
        ));
        states.push((
            "other copy in charge".into(),
            lines[..3].to_vec(),
            calm.clone(),
            mk(&|o| {
                o.ownership_unverified = true;
                o.owner_note =
                    "Another copy of this app may be in charge. Nothing is sent from here.".into();
            }),
            vec![],
        ));
        states.push((
            "working".into(),
            lines[..3].to_vec(),
            calm,
            mk(&|_| {}),
            vec![],
        ));
        TEST_NOTICE.with(|n| *n.borrow_mut() = Some("Sent.".into()));
        let mut seen = 0;
        for (name, l, r, o, s) in states {
            for pg in [
                Page::Field,
                Page::Chat,
                Page::Room,
                Page::Observer,
                Page::Tasks,
            ] {
                let h = on_page(
                    pg,
                    l.clone(),
                    Some(r.clone()),
                    Some(o.clone()),
                    s.clone(),
                    None,
                );
                let bad = jargon_in(&visible_words(&h));
                assert!(bad.is_empty(), "{name} / {pg:?} uses jargon: {bad:?}");
                seen += 1;
            }
        }
        // the lists, copies, forms and sheets
        let mut o = obs(false);
        fixture_unmarked(&mut o);
        let mut extra = vec![
            render(Rail::Ready(groups()), None, Pane::Idle),
            render(
                Rail::Ready(groups()),
                Some("mirror:id:z"),
                Pane::Ready {
                    lines: vec![line("You", true, "hi")],
                    omitted: Some(5),
                },
            ),
            render(Rail::Failed("boom".into()), None, Pane::Idle),
            render(Rail::Starting, None, Pane::Idle),
            render(Rail::Ready(vec![]), None, Pane::Idle),
            render_engine(Some(
                "Hermes is restarting (try 1). Nothing is lost.".into(),
            )),
            render_with(
                Rail::Ready(groups()),
                Some("hosted:a"),
                Pane::Loading,
                Some(o.clone()),
            ),
            render_with(
                Rail::Ready(groups()),
                Some("hosted:a"),
                Pane::Failed("boom".into()),
                Some(o.clone()),
            ),
        ];
        let mut f = crate::roomform::RoomForm::blank(vec![pp_hermes::groups::ProfileInfo {
            name: "forge".into(),
            display_name: "Forge".into(),
            model: "qwen".into(),
        }]);
        extra.push(render_full(
            Rail::Ready(groups()),
            Some("hosted:a"),
            Pane::Idle,
            None,
            Some(f.clone()),
        ));
        f.name = "x".into();
        extra.push(render_full(
            Rail::Ready(groups()),
            Some("hosted:a"),
            Pane::Idle,
            None,
            Some(f),
        ));
        TEST_REMOVE.with(|r| {
            *r.borrow_mut() = Some(RemoveForm {
                room_id: "pp-a-1".into(),
                name: "Alpha".into(),
                members: 6,
                messages: 40,
                armed: true,
                cards_running: 1,
                sends_on: true,
                typed: String::new(),
                busy: false,
                error: None,
            })
        });
        extra.push(observer_page(lines.clone(), Some(rv(&lines, 0)), o));
        TEST_REMOVE.with(|r| *r.borrow_mut() = None);
        for (i, h) in extra.iter().enumerate() {
            let bad = jargon_in(&visible_words(h));
            assert!(bad.is_empty(), "extra screen {i} uses jargon: {bad:?}");
            seen += 1;
        }
        TEST_NOTICE.with(|n| *n.borrow_mut() = None);
        assert!(seen >= 56, "{seen}");
        // and the checker itself works
        assert!(
            !jargon_in("Armed — watching for the next settled discussion").is_empty()
                && jargon_in("Start. Pause. Stop the council.").is_empty()
        );
    }

    #[test]
    fn labels_are_short_plain_verbs() {
        let lines = council();
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        for pg in [
            Page::Field,
            Page::Chat,
            Page::Room,
            Page::Observer,
            Page::Tasks,
        ] {
            for (l, r) in [
                (lines.clone(), rv(&lines, 3)),
                (lines[..3].to_vec(), calm.clone()),
            ] {
                let h = on_page(pg, l, Some(r), Some(obs(false)), vec![], None);
                for chunk in h.split("<button").skip(1) {
                    let tag_end = chunk.find('>').unwrap();
                    let rest = &chunk[tag_end + 1..];
                    let inner = &rest[..rest.find("</button>").unwrap_or(rest.len())];
                    let mut text = inner.to_string();
                    while let Some(a) = text.find("<svg") {
                        let b = text[a..].find("</svg>").map_or(text.len(), |i| a + i + 6);
                        text.replace_range(a..b, "");
                    }
                    let text = text
                        .replace("<span>", " ")
                        .replace("</span>", " ")
                        .replace("<span class=\"cap\">", " ");
                    let text: String = {
                        let mut t = String::new();
                        let mut inside = false;
                        for c in text.chars() {
                            match c {
                                '<' => inside = true,
                                '>' => inside = false,
                                _ if !inside => t.push(c),
                                _ => {}
                            }
                        }
                        t
                    };
                    let words = text.split_whitespace().count();
                    let id = chunk[..tag_end]
                        .split("id=\"")
                        .nth(1)
                        .and_then(|r| r.split('"').next())
                        .unwrap_or("");
                    // option buttons carry the asker's own words; the rest are the app's
                    if chunk[..tag_end].contains("opt") || id.starts_with("ask-") || id == "pin" {
                        continue;
                    }
                    assert!(
                        words <= 4,
                        "{pg:?}: a label over four words: '{}'",
                        text.trim()
                    );
                    for bad in ["…", "(", " — "] {
                        assert!(
                            !text.contains(bad) || text.contains("Fixed — continue"),
                            "{pg:?}: '{}' carries '{bad}'",
                            text.trim()
                        );
                    }
                }
            }
        }
    }

    /// Dioxus panics when two siblings share a key while a screen UPDATES. Lists that repeat the same text are normal
    /// here (the same attention note twice, the same option twice), so no list may be keyed by its text.
    #[test]
    fn a_screen_that_updates_with_repeated_text_in_its_lists_does_not_panic() {
        let lines = council();
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        let mut first = obs(false);
        first.attention = vec!["one".into(), "two".into()];
        let mut second = obs(false);
        second.attention = vec!["same note".into(), "same note".into(), "same note".into()];
        second.tasks = vec!["t1 — Build · running".into(), "t1 — Build · running".into()];
        second.mentioned = vec!["t_5ecd3019".into(), "t_5ecd3019".into()];
        second.facts = vec![
            ("Rounds".into(), "1 of 2".into()),
            ("Rounds".into(), "1 of 2".into()),
        ];
        second.technical = vec![
            ("Read up to message".into(), "9".into()),
            ("Read up to message".into(), "9".into()),
        ];
        for pg in [
            Page::Field,
            Page::Chat,
            Page::Room,
            Page::Observer,
            Page::Tasks,
        ] {
            TEST_OBS2.with(|o| *o.borrow_mut() = Some(second.clone()));
            let h = on_page(
                pg,
                lines[..3].to_vec(),
                Some(calm.clone()),
                Some(first.clone()),
                vec![],
                None,
            );
            TEST_OBS2.with(|o| *o.borrow_mut() = None);
            assert!(
                h.contains("class=\"screen\""),
                "{pg:?}: the update rendered"
            );
        }
        // the same two options and the same two questions
        let twin = vec![hline(
            1,
            "lead",
            false,
            "Ask-Owner: Go? | Yes / Yes",
            1000.0,
        )];
        TEST_OBS2.with(|o| *o.borrow_mut() = Some(obs(false)));
        let h = on_page(
            Page::Field,
            twin.clone(),
            Some(rv(&twin, 0)),
            Some(obs(false)),
            vec![],
            None,
        );
        TEST_OBS2.with(|o| *o.borrow_mut() = None);
        assert!(h.contains("btn pri opt"));
    }

    #[test]
    fn a_fresh_message_never_reads_just_now_ago() {
        let mut lines = council();
        let n = lines.len() as i64;
        lines.push(Line {
            id: format!("room:{}", n + 1),
            author: "member:m-lead".into(),
            is_user: false,
            text: "Briefing: fresh\n- Now: x".into(),
            at: 4900.0,
        });
        let calm =
            crate::readview::build(&lines, Some("m-lead"), "hosted:a", true, 0, 4930.0, &|_| {
                true
            });
        for pg in [
            Page::Room,
            Page::Chat,
            Page::Field,
            Page::Observer,
            Page::Tasks,
        ] {
            let h = on_page(
                pg,
                lines.clone(),
                Some(calm.clone()),
                Some(obs(false)),
                vec![],
                None,
            );
            assert!(!h.contains("just now ago"), "{pg:?}");
        }
        assert!(on_page(
            Page::Room,
            lines.clone(),
            Some(calm),
            Some(obs(false)),
            vec![],
            None
        )
        .contains("just now"));
    }

    pub fn set_shown(n: usize) {
        TEST_SHOWN.with(|c| c.set(n));
    }

    fn dg(target: Target, title: &str, text: &str, done: bool) -> Doing {
        Doing {
            id: 1,
            target,
            title: title.into(),
            text: text.into(),
            done,
        }
    }

    #[test]
    fn a_click_replaces_the_buttons_it_came_from_with_the_actions_progress_and_nothing_else_changes(
    ) {
        use pp_daemon::service::{MemberTroubleStatus, StuckWorkStatus};
        let lines = council();
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        let asked = rv(&lines, 0);
        let seq = asked.asks[0].seq;
        let st = vec![crate::readview::stalled_view(
            "retry",
            "dtask:abc",
            Some(&crate::readview::StalledDetail {
                member: "hermione".into(),
                reason: "member_unavailable".into(),
                round: 1,
                at: 1000.0,
            }),
        )];
        let show =
            |pg: Page,
             l: &[Line],
             r: &ReadView,
             o: ObserverView,
             s: Vec<StalledView>,
             d: Option<Doing>| on_page(pg, l.to_vec(), Some(r.clone()), Some(o), s, d);
        let working = |h: &str, title: &str| {
            assert!(
                h.contains("id=\"doing\"")
                    && h.contains(title)
                    && h.contains("class=\"meter run\""),
                "{title}: progress missing in {h}"
            )
        };

        // a stalled turn: Skip and Try again are gone, and so is the error they belonged to
        let before = show(
            Page::Field,
            &lines[..3],
            &calm,
            obs(false),
            st.clone(),
            None,
        );
        assert!(
            before.contains("id=\"retry\"")
                && before.contains("id=\"ignore\"")
                && before.contains("did not run")
        );
        let h = show(
            Page::Field,
            &lines[..3],
            &calm,
            obs(false),
            st.clone(),
            Some(dg(
                Target::Stalled("dtask:abc".into()),
                "Trying again",
                "Asking Hermes to run that turn again.",
                false,
            )),
        );
        working(&h, "Trying again");
        assert!(
            !h.contains("id=\"retry\"")
                && !h.contains("id=\"ignore\"")
                && !h.contains("did not run")
                && !h.contains("id=\"stalled\""),
            "{h}"
        );
        assert!(
            before.contains("bar fbar r") && h.contains("bar fbar c") && !h.contains("bar fbar r"),
            "the header calms down with the screen"
        );
        // something else being worked on leaves this one alone
        let other = show(
            Page::Field,
            &lines[..3],
            &calm,
            obs(false),
            st.clone(),
            Some(dg(
                Target::Stalled("dtask:other".into()),
                "Trying again",
                "x",
                false,
            )),
        );
        assert!(other.contains("id=\"retry\"") && !other.contains("id=\"doing\""));
        // finished: the result, no moving bar
        let h = show(
            Page::Field,
            &lines[..3],
            &calm,
            obs(false),
            st.clone(),
            Some(dg(
                Target::Stalled("dtask:abc".into()),
                "Skipped",
                "The council carries on.",
                true,
            )),
        );
        assert!(
            h.contains("id=\"doing\"")
                && h.contains("Skipped")
                && !h.contains("meter run")
                && h.contains(">Done<")
        );

        // a question answered with an option (or on the chat screen): the answers are gone
        let lines_o = vec![hline(
            1,
            "lead",
            false,
            "Ask-Owner: Ship Friday or wait? | Ship Friday / Wait",
            1000.0,
        )];
        let ro = rv(&lines_o, 0);
        let qseq = ro.asks[0].seq;
        for pg in [Page::Field, Page::Chat] {
            let before = show(pg, &lines_o, &ro, obs(false), vec![], None);
            assert!(
                before.contains("btn pri opt") && before.contains("icap reply"),
                "{pg:?}"
            );
            let h = show(
                pg,
                &lines_o,
                &ro,
                obs(false),
                vec![],
                Some(dg(
                    Target::Ask(qseq),
                    "Sending",
                    "Sending your answer.",
                    false,
                )),
            );
            assert!(
                h.contains("id=\"doing\"")
                    && h.contains("Sending your answer.")
                    && !h.contains("btn pri opt")
                    && !h.contains("icap reply")
                    && !h.contains("icap dismiss"),
                "{pg:?}: {h}"
            );
        }
        let _ = seq;

        // failing members
        let mut o = obs(false);
        o.member_trouble = vec![MemberTroubleStatus {
            member: "forge".into(),
            cause: "out of credits".into(),
            advice: "Add credit.".into(),
            persistent: true,
            failures: 3,
            since_at: 0.0,
            last_error: String::new(),
        }];
        o.trouble_held = true;
        assert!(
            show(Page::Field, &lines[..3], &calm, o.clone(), vec![], None)
                .contains("id=\"trouble-resume\"")
        );
        let h = show(
            Page::Field,
            &lines[..3],
            &calm,
            o,
            vec![],
            Some(dg(
                Target::Trouble,
                "Checking again",
                "Asking the members to try again.",
                false,
            )),
        );
        working(&h, "Checking again");
        assert!(
            !h.contains("id=\"trouble-resume\"") && !h.contains("id=\"member-trouble\""),
            "{h}"
        );

        // stuck task
        let mut o = obs(false);
        o.stuck_work = vec![StuckWorkStatus {
            task_id: "t_1".into(),
            title: "Produce".into(),
            assignee: "atelier".into(),
            status: "ready".into(),
            age: "2h".into(),
            reason: "Ready for 2h with no worker".into(),
            source: "hermes".into(),
            released: false,
        }];
        assert!(
            show(Page::Field, &lines[..3], &calm, o.clone(), vec![], None)
                .contains("id=\"stuck-release-t_1\"")
        );
        let h = show(
            Page::Field,
            &lines[..3],
            &calm,
            o,
            vec![],
            Some(dg(
                Target::Stuck("t_1".into()),
                "Skipping",
                "Telling the council to carry on without it.",
                false,
            )),
        );
        working(&h, "Skipping");
        assert!(
            !h.contains("id=\"stuck-release-t_1\"")
                && !h.contains("id=\"stuck-wait-t_1\"")
                && h.contains("t_1"),
            "the task stays named, its buttons go"
        );

        // used-up round limit
        let mut o = obs(false);
        o.rounds_used = 20;
        assert!(
            show(Page::Field, &lines[..3], &calm, o.clone(), vec![], None)
                .contains("id=\"rounds-continue\"")
        );
        let h = show(
            Page::Field,
            &lines[..3],
            &calm,
            o,
            vec![],
            Some(dg(
                Target::Rounds,
                "Adding rounds",
                "Adding 10 more rounds.",
                false,
            )),
        );
        working(&h, "Adding rounds");
        assert!(!h.contains("id=\"rounds-continue\"") && !h.contains("id=\"rounds-block\""));

        // autopilot actions: Start / Pause / Stop / Check now are replaced on its page, and the header action goes on the chat
        let a = dg(
            Target::Autopilot,
            "Stopping",
            "Asking Hermes to stop the council.",
            false,
        );
        let page = show(
            Page::Observer,
            &lines[..3],
            &calm,
            obs(false),
            vec![],
            Some(a.clone()),
        );
        working(&page, "Stopping");
        for id in [
            "id=\"arm\"",
            "id=\"pause\"",
            "id=\"refresh\"",
            "id=\"stop\"",
        ] {
            assert!(
                !page.contains(id),
                "autopilot page still draws {id} while it works"
            );
        }
        let chat = show(Page::Chat, &lines[..3], &calm, obs(false), vec![], Some(a));
        working(&chat, "Stopping");
        assert!(!chat.contains("id=\"pause\"") && !chat.contains("id=\"arm\""));
        assert!(
            show(Page::Observer, &lines[..3], &calm, obs(false), vec![], None)
                .contains("id=\"stop\""),
            "and they are back when nothing runs"
        );

        // "Wait again" on a skipped turn
        let mut o = obs(false);
        o.native_ignored = vec!["dtask:x".into()];
        assert!(
            show(Page::Chat, &lines[..3], &calm, o.clone(), vec![], None)
                .contains("id=\"unignore\"")
        );
        let h = show(
            Page::Chat,
            &lines[..3],
            &calm,
            o,
            vec![],
            Some(dg(
                Target::Skipped,
                "Waiting again",
                "Waiting for that turn again.",
                false,
            )),
        );
        working(&h, "Waiting again");
        assert!(!h.contains("id=\"unignore\""));
    }

    /// The owner never confirms an action: no screen carries a confirm step, and the code that drew them is gone.
    #[test]
    fn no_action_asks_for_confirmation_first() {
        let prod = include_str!("ui.rs").split("#[cfg(test)]").next().unwrap();
        for gone in [
            "\"retry-confirm\"",
            "\"retry-yes\"",
            "\"briefing-confirm\"",
            "\"briefing-yes\"",
            "\"confirm-box\"",
            "\"confirm-send\"",
            "class: \"confirm\"",
        ] {
            assert!(!prod.contains(gone), "a confirm step is back: {gone}");
        }
        // the only confirmation left is the typed name before a room is deleted for good, and Start's own choices (Chair, Kanban)
        assert!(prod.contains("remove-confirm") && prod.contains("arm-confirm"));
    }

    /// Every sentence an action shows while it works (from main.rs) is plain: no jargon, short sentences, short titles.
    #[test]
    fn the_words_an_action_shows_while_it_works_are_plain() {
        let main = include_str!("main.rs");
        let mut seen = 0;
        for line in main.lines().filter(|l| {
            l.contains("begin(doing") || l.contains("settle(doing") || l.contains("fail(doing")
        }) {
            let mut rest = line;
            while let Some(a) = rest.find('"') {
                let tail = &rest[a + 1..];
                let Some(b) = tail.find('"') else { break };
                let lit = &tail[..b];
                rest = &tail[b + 1..];
                if lit.is_empty() || !lit.contains(char::is_alphabetic) {
                    continue;
                }
                seen += 1;
                let shown = lit.split("Technical:").next().unwrap();
                let bad = jargon_in(shown);
                assert!(bad.is_empty(), "'{lit}' uses jargon {bad:?}");
                for sentence in shown.split(['.', '!', '?']) {
                    let words = sentence
                        .split_whitespace()
                        .filter(|w| !w.starts_with('{'))
                        .count();
                    assert!(words <= 12, "'{sentence}' is {words} words");
                }
            }
        }
        assert!(
            seen >= 40,
            "the lint found only {seen} strings, so it is not looking at the right lines"
        );
    }

    fn long_chat(n: usize) -> Vec<Line> {
        (1..=n as i64)
            .map(|i| {
                hline(
                    i,
                    "lead",
                    false,
                    &format!("message number {i}"),
                    1000.0 + i as f64,
                )
            })
            .collect()
    }

    fn shown_ids(h: &str) -> Vec<i64> {
        let mut v: Vec<i64> = h
            .split("id=\"m-")
            .skip(1)
            .filter_map(|c| c.split('"').next()?.parse().ok())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    #[test]
    fn the_conversation_shows_the_newest_five_and_a_plain_bar_at_the_top_brings_in_five_more() {
        let lines = long_chat(12);
        let go = |shown: usize| {
            set_shown(shown);
            let h = tpage(lines.clone(), rv(&lines, 12), None);
            set_shown(0);
            h
        };
        let h = go(0);
        assert_eq!(
            shown_ids(&h),
            vec![8, 9, 10, 11, 12],
            "only the newest five"
        );
        assert!(!h.contains("message number 7<") && h.contains("message number 12"));
        let at = h.find("id=\"more-messages\"").expect("the bar is there");
        assert!(
            h.contains("Show 5 more") && at < h.find("id=\"m-8\"").unwrap(),
            "the bar comes before the oldest shown message"
        );
        assert_eq!(h.matches("id=\"more-messages\"").count(), 1);
        // pressing it again and again: ten, then all (the last bar says how many are left)
        let h = go(10);
        assert_eq!(shown_ids(&h), (3..=12).collect::<Vec<_>>());
        assert!(h.contains("Show 2 more"), "only two are left");
        let h = go(15);
        assert_eq!(shown_ids(&h), (1..=12).collect::<Vec<_>>());
        assert!(!h.contains("id=\"more-messages\""), "nothing older: no bar");
        // short conversations never show a bar
        let short = long_chat(5);
        assert!(!tpage(short.clone(), rv(&short, 5), None).contains("id=\"more-messages\""));
        // a plain bar: it is in the flow, never sticky, and no button anywhere hides things again
        let css = include_str!("../assets/app.css");
        let rule = css
            .split(".btn.more{")
            .nth(1)
            .expect("the bar has a rule")
            .split('}')
            .next()
            .unwrap();
        assert!(
            !rule.contains("sticky") && !rule.contains("fixed") && !rule.contains("absolute"),
            "{rule}"
        );
        for bad in ["Show less", "Hide", "Collapse"] {
            assert!(!go(10).contains(bad), "{bad}");
        }
    }

    #[test]
    fn jumping_to_an_older_message_widens_the_window_to_include_it() {
        assert_eq!(
            window_from(12, 0, None),
            7,
            "newest five of twelve start at index 7"
        );
        assert_eq!(window_from(12, 10, None), 2);
        assert_eq!(window_from(3, 0, None), 0);
        assert_eq!(
            window_from(12, 0, Some(1)),
            1,
            "a message jumped to is always shown, and so is everything after it"
        );
        assert_eq!(
            window_from(12, 0, Some(10)),
            7,
            "a recent one changes nothing"
        );
        assert_eq!(window_from(0, 0, None), 0);
    }

    #[test]
    fn the_task_list_shows_the_newest_five_with_the_same_bar() {
        let mut o = obs(false);
        o.tasks = (1..=8)
            .map(|i| format!("t{i} — Task number {i} · running"))
            .collect();
        o.cards_total = 8;
        let go = |shown: usize| {
            set_shown(shown);
            let h = tasks_page(vec![], None, o.clone());
            set_shown(0);
            h
        };
        let h = go(0);
        assert!(
            h.contains("Tasks · 8")
                && h.contains("Task number 8")
                && h.contains("Task number 4")
                && !h.contains("Task number 3 "),
            "newest five (4 to 8) only"
        );
        assert_eq!(h.matches("class=\"drow obs-card\"").count(), 5);
        assert!(
            h.contains("id=\"more-tasks\"")
                && h.contains("Show 3 more")
                && h.find("id=\"more-tasks\"").unwrap() < h.find("Task number 4").unwrap()
        );
        let h = go(10);
        assert_eq!(h.matches("class=\"drow obs-card\"").count(), 8);
        assert!(!h.contains("id=\"more-tasks\""));
        o.tasks.truncate(5);
        set_shown(0);
        assert!(!tasks_page(vec![], None, o).contains("id=\"more-tasks\""));
    }

    fn header_of(h: &str) -> &str {
        let a = h.find("class=\"bar").expect("a header");
        let b = h[a..].find("class=\"scroll").map_or(h.len(), |i| a + i);
        &h[a..b]
    }

    #[test]
    fn home_is_the_summary_with_autopilot_in_its_header_and_messages_and_tasks_one_tap_away() {
        assert_eq!(Page::default(), Page::Room, "a room opens on home");
        let lines = brief_lines();
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        let go = |o: ObserverView| {
            on_page(
                Page::Room,
                lines[..3].to_vec(),
                Some(calm.clone()),
                Some(o),
                vec![],
                None,
            )
        };
        let h = go(obs(false));
        // the summary itself, with no heading of its own
        assert!(
            h.contains("id=\"statusbar\"")
                && h.contains("id=\"briefing\"")
                && !h.contains(">Summary<")
                && !h.contains("class=\"msgs"),
            "{h}"
        );
        // autopilot's status and control sit in the header
        let bar = header_of(&h);
        assert!(
            bar.contains("id=\"open-observer\"")
                && bar.contains("Autopilot On")
                && bar.contains("id=\"pause\""),
            "{bar}"
        );
        // the other pages open from bars on home, never from the header
        assert!(!bar.contains("id=\"open-transcript\"") && !bar.contains("id=\"open-tasks\""));
        let body = &h[h.find("id=\"statusbar\"").unwrap()..];
        assert!(
            body.contains("id=\"open-transcript\"")
                && body.contains(">Messages")
                && body.contains("id=\"open-tasks\"")
                && body.contains(">Tasks · 1")
        );
        // the other states of the status and the control
        let mut o = obs(true);
        o.armed = false;
        o.has_record = false;
        let off = header_of(&go(o.clone())).to_string();
        assert!(
            off.contains("Autopilot Off")
                && off.contains("id=\"arm\"")
                && off.contains("Start")
                && !off.contains("id=\"pause\""),
            "{off}"
        );
        o.has_record = true;
        o.disarm = Disarm::User;
        let paused = header_of(&go(o)).to_string();
        assert!(
            paused.contains("Autopilot Paused")
                && paused.contains("id=\"arm\"")
                && paused.contains("Continue"),
            "{paused}"
        );
        // unread messages are counted on the bar that opens them
        let ur = on_page(
            Page::Room,
            lines.clone(),
            Some(rv(&lines, 3)),
            Some(obs(false)),
            vec![],
            None,
        );
        assert!(ur.contains("Messages · "), "{ur}");
        // something that needs the owner: a bar to the screen with the answers; no control in the header while it does
        let q = on_page(
            Page::Room,
            council(),
            Some(rv(&council(), 0)),
            Some(obs(false)),
            vec![],
            None,
        );
        assert!(
            q.contains("id=\"tofield\"")
                && q.contains("1 needs you")
                && !q.contains("id=\"needs-you\"")
                && !header_of(&q).contains("id=\"pause\""),
            "{q}"
        );
        assert!(!h.contains("id=\"tofield\""), "calm: no bar");
        // an autopilot action in progress replaces the header control and shows on home
        let d = dg(Target::Autopilot, "Pausing", "Pausing autopilot.", false);
        let w = on_page(
            Page::Room,
            lines[..3].to_vec(),
            Some(calm.clone()),
            Some(obs(false)),
            vec![],
            Some(d),
        );
        assert!(w.contains("id=\"doing\"") && !header_of(&w).contains("id=\"pause\""));
    }

    #[test]
    fn every_page_but_home_goes_back_to_home_and_tasks_have_their_own_page() {
        let lines = brief_lines();
        let r = rv(&lines, 0);
        for pg in [Page::Chat, Page::Field, Page::Tasks, Page::Observer] {
            // Field needs something to show: the council's open question
            let (l, rr) = if pg == Page::Field {
                (council(), rv(&council(), 0))
            } else {
                (lines.clone(), r.clone())
            };
            let h = on_page(pg, l, Some(rr), Some(obs(false)), vec![], None);
            assert!(
                h.contains("id=\"back-home\"")
                    || (pg == Page::Observer && h.contains("id=\"back-briefing\"")),
                "{pg:?} has a way back to home"
            );
        }
        // a Desktop copy has no home: its conversation goes back to the room list
        let mirror = render(
            Rail::Ready(groups()),
            Some("mirror:id:z"),
            Pane::Ready {
                lines: vec![],
                omitted: Some(5),
            },
        );
        assert!(mirror.contains("id=\"back-rooms\"") && !mirror.contains("id=\"back-home\""));
        // tasks live on their own page, not on autopilot's
        let mut o = obs(false);
        o.tasks = vec!["t1 — Build · running".into()];
        let ob = observer_page(lines.clone(), Some(r.clone()), o.clone());
        assert!(
            ob.contains("id=\"observer\"")
                && !ob.contains("id=\"cards-drawer\"")
                && !ob.contains("id=\"adopt-id\"")
        );
        let tp = tasks_page(lines, Some(r), o);
        assert!(
            tp.contains("id=\"tasks\"")
                && tp.contains("id=\"cards-drawer\"")
                && tp.contains("t1 — Build")
                && !tp.contains("id=\"observer\"")
        );
    }

    /// PP_DUMP_DIR=/dir cargo test -p pp-app dump_states -- --ignored   (visual check of the real DOM + CSS in a browser)
    #[test]
    #[ignore]
    fn dump_states() {
        let Ok(dir) = std::env::var("PP_DUMP_DIR") else {
            return;
        };
        let wrap = |h: String| {
            format!("<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><style>{CSS}</style>{h}")
        };
        let lines = council();
        let read = rv(&lines, 3);
        let put =
            |name: &str, h: String| std::fs::write(format!("{dir}/{name}.html"), wrap(h)).unwrap();
        put("needs", page(lines.clone(), read.clone(), Some(obs(false))));
        put("chat", tpage(lines.clone(), read.clone(), Some(obs(false))));
        put(
            "observer",
            observer_page(lines.clone(), Some(read.clone()), obs(false)),
        );
        let calm = crate::readview::build(
            &lines[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            0,
            5000.0,
            &|_| false,
        );
        put(
            "calm",
            page(lines[..3].to_vec(), calm.clone(), Some(obs(false))),
        );
        let b = brief_lines();
        let mut o = obs(false);
        o.rounds_used = 7;
        o.cards_running = 1;
        o.cards_total = 3;
        let mut o2 = obs(false);
        o2.rounds_used = 7;
        o2.cards_running = 1;
        o2.cards_total = 3;
        let calm_b = crate::readview::build(
            &b[..3],
            Some("m-lead"),
            "hosted:a",
            true,
            3,
            5000.0,
            &|_| false,
        );
        put(
            "home_calm",
            on_page(
                Page::Room,
                b[..3].to_vec(),
                Some(calm_b),
                Some(o2),
                vec![],
                None,
            ),
        );
        let mut off = obs(true);
        off.armed = false;
        off.has_record = false;
        put(
            "home_off",
            on_page(
                Page::Room,
                b[..3].to_vec(),
                Some(crate::readview::build(
                    &b[..3],
                    Some("m-lead"),
                    "hosted:a",
                    true,
                    0,
                    5000.0,
                    &|_| false,
                )),
                Some(off),
                vec![],
                None,
            ),
        );
        put(
            "home_asks",
            on_page(
                Page::Room,
                council(),
                Some(rv(&council(), 0)),
                Some(obs(false)),
                vec![],
                None,
            ),
        );
        let mut ot = obs(false);
        ot.tasks = (1..=7)
            .map(|i| format!("t{i} — Task number {i} · running"))
            .collect();
        ot.cards_total = 7;
        put("tasks", tasks_page(b.clone(), Some(rv(&b, 0)), ot));
        put("summary", spage(b.clone(), rv(&b, 0), Some(o)));
        let mut o = obs(false);
        o.member_trouble = vec![pp_daemon::service::MemberTroubleStatus {
            member: "forge".into(),
            cause: "out of credits".into(),
            advice: "Add credit, or give this member another model in Hermes.".into(),
            persistent: true,
            failures: 3,
            since_at: 0.0,
            last_error: "402 payment required".into(),
        }];
        o.trouble_held = true;
        put("trouble", page(lines[..3].to_vec(), calm.clone(), Some(o)));
        let st = vec![crate::readview::stalled_view(
            "retry",
            "dtask:abc",
            Some(&crate::readview::StalledDetail {
                member: "hermione".into(),
                reason: "member_unavailable".into(),
                round: 1,
                at: 1000.0,
            }),
        )];
        put(
            "stalled",
            on_page(
                Page::Field,
                lines[..3].to_vec(),
                Some(calm.clone()),
                Some(obs(false)),
                st.clone(),
                None,
            ),
        );
        put(
            "doing",
            on_page(
                Page::Field,
                lines[..3].to_vec(),
                Some(calm.clone()),
                Some(obs(false)),
                st,
                Some(dg(
                    Target::Stalled("dtask:abc".into()),
                    "Trying again",
                    "Hermes is running that turn again. The council carries on when it is done.",
                    false,
                )),
            ),
        );
        let lo = vec![hline(
            1,
            "lead",
            false,
            "Ask-Owner: Ship Friday or wait? | Ship Friday / Wait",
            1000.0,
        )];
        put(
            "doing_ask",
            on_page(
                Page::Field,
                lo.clone(),
                Some(rv(&lo, 0)),
                Some(obs(false)),
                vec![],
                Some(dg(
                    Target::Ask(rv(&lo, 0).asks[0].seq),
                    "Sent",
                    "Your answer is sent. Waiting for the council.",
                    false,
                )),
            ),
        );
        put(
            "doing_auto",
            on_page(
                Page::Observer,
                lines[..3].to_vec(),
                Some(calm.clone()),
                Some(obs(false)),
                vec![],
                Some(dg(
                    Target::Autopilot,
                    "Stopped",
                    "The council is quiet.",
                    true,
                )),
            ),
        );
        put("list", render(Rail::Ready(groups()), None, Pane::Idle));
        put(
            "mirror",
            render(
                Rail::Ready(groups()),
                Some("mirror:id:z"),
                Pane::Ready {
                    lines: vec![line("You", true, "hi")],
                    omitted: Some(5),
                },
            ),
        );
        put(
            "offline",
            render_engine(Some(
                "Hermes is restarting (try 1). Nothing is lost.".into(),
            )),
        );
        let mut f = crate::roomform::RoomForm::blank(vec![pp_hermes::groups::ProfileInfo {
            name: "forge".into(),
            display_name: "Forge".into(),
            model: "qwen".into(),
        }]);
        f.name = "Docs sweep".into();
        put(
            "form",
            render_full(
                Rail::Ready(groups()),
                Some("hosted:a"),
                Pane::Idle,
                None,
                Some(f),
            ),
        );
        TEST_REMOVE.with(|r| {
            *r.borrow_mut() = Some(RemoveForm {
                room_id: "pp-a-1".into(),
                name: "Alpha".into(),
                members: 6,
                messages: 40,
                armed: true,
                cards_running: 1,
                sends_on: true,
                typed: String::new(),
                busy: false,
                error: None,
            })
        });
        put(
            "remove",
            observer_page(lines.clone(), Some(read), obs(false)),
        );
        TEST_REMOVE.with(|r| *r.borrow_mut() = None);
    }

    /// The motion system is a stylesheet contract: every animation exists, only cheap properties move,
    /// nothing is long except the loading dots, and reduced-motion switches all of it off.
    #[test]
    fn motion_is_defined_cheap_short_and_switched_off_for_reduced_motion() {
        let css = include_str!("../assets/app.css");
        let defined: Vec<&str> = css
            .split("@keyframes ")
            .skip(1)
            .filter_map(|r| r.split(['{', ' ']).next())
            .collect();
        assert!(defined.len() >= 3, "{defined:?}");
        // every `animation:` value names a defined keyframe (or none)
        for decl in css.split("animation:").skip(1) {
            let first = decl
                .trim_start()
                .split([' ', ';', '}', ',', '!'])
                .next()
                .unwrap();
            assert!(
                first == "none" || defined.contains(&first),
                "unknown keyframes '{first}'"
            );
        }
        // the reduced-motion block turns animation and transition off for everything
        let rm = css
            .split("prefers-reduced-motion:reduce")
            .nth(1)
            .expect("reduced-motion block");
        assert!(
            rm.contains("animation:none!important") && rm.contains("transition:none!important")
        );
        // design rule: no blurred or offset shadows. Bars are drawn with an `inset` hard edge (blur 0), never a fade.
        assert!(!css.contains("text-shadow") && !css.contains("blur("));
        for decl in css.split("box-shadow:").skip(1) {
            let v = decl.split([';', '}']).next().unwrap();
            assert!(
                v.trim_start().starts_with("inset") && v.contains(" 0 0 "),
                "box-shadow must be a hard inset bar: {v}"
            );
        }
        // keyframes only move transform / opacity / clip-path
        for kf in css.split("@keyframes ").skip(1) {
            let body = kf.lines().next().unwrap();
            for prop in ["width", "height", "top:", "left:", "margin", "padding"] {
                assert!(
                    !body.contains(prop),
                    "keyframes must not animate {prop}: {body}"
                );
            }
        }
        let long: Vec<&str> = css
            .lines()
            .filter(|l| {
                l.contains("animation:")
                    && (l.contains(" 1.2s") || l.contains(" 1s") || l.contains(" 2s"))
            })
            .collect();
        assert!(long.len() == 1 && long[0].contains("pulse"), "{long:?}");
        // no rule draws a rectangular outline round buttons, bubbles, bands or fields; separation is tone or a single divider
        assert!(
            !css.contains("border:1px solid") && !css.contains("border:2px solid var(--line)"),
            "no outlines"
        );
        assert!(css.contains(".screen{display:contents}"));
    }

    #[test]
    fn a_new_screen_is_a_fresh_node_so_its_entrance_plays() {
        let lines = council();
        let f = page(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(f.contains("class=\"screen\"") && f.contains("class=\"fitem"));
        let t = tpage(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(t.contains("class=\"screen\"") && t.contains("class=\"msgs"));
        let s = spage(lines.clone(), rv(&lines, 0), Some(obs(false)));
        assert!(s.contains("class=\"screen\"") && s.contains("class=\"page\""));
    }

    #[test]
    fn deleting_a_room_is_offered_for_hosted_rooms_only_and_needs_the_typed_name() {
        let lines = council();
        let hosted = |remove: Option<RemoveForm>| {
            TEST_REMOVE.with(|r| *r.borrow_mut() = remove);
            let h = observer_page(lines.clone(), Some(rv(&lines, 0)), obs(false));
            TEST_REMOVE.with(|r| *r.borrow_mut() = None);
            h
        };
        let h = hosted(None);
        assert!(
            h.contains("id=\"remove-room\"")
                && h.contains(">Delete room<")
                && !h.contains("id=\"remove-box\""),
            "a quiet link, no confirmation yet"
        );
        let mut f = RemoveForm {
            room_id: "pp-a-1".into(),
            name: "Alpha <b>".into(),
            members: 6,
            messages: 40,
            armed: true,
            cards_running: 1,
            sends_on: true,
            typed: String::new(),
            busy: false,
            error: None,
        };
        let h = hosted(Some(f.clone()));
        assert!(
            h.contains("id=\"remove-box\"")
                && h.contains("6 members")
                && h.contains("can&#39;t be undone")
                || h.contains("can't be undone"),
            "{h}"
        );
        assert!(h.contains("Autopilot is on") && h.contains("1 task is still running"));
        assert!(
            !h.contains("id=\"remove-confirm\""),
            "the confirm button is not drawn until the name is typed"
        );
        assert!(!h.contains("Alpha <b>"), "the room name is escaped");
        f.typed = "Alpha <b>".into();
        assert!(
            hosted(Some(f.clone())).contains("id=\"remove-confirm\""),
            "drawn once the exact name is typed"
        );
        f.busy = true;
        assert!(
            !hosted(Some(f.clone())).contains("id=\"remove-confirm\"")
                && hosted(Some(f.clone())).contains("Deleting…")
        );
        f.busy = false;
        f.error = Some("Could not delete the room. Technical: Hermes refused".into());
        assert!(hosted(Some(f)).contains("id=\"remove-error\""));
        // a read-only Desktop copy never offers it
        let h = render_all_o(
            Rail::Ready(groups()),
            Some("mirror:id:z"),
            Pane::Ready {
                lines: lines.clone(),
                omitted: Some(5),
            },
            None,
            None,
            None,
            HashMap::new(),
            None,
            vec![],
            false,
            None,
        );
        assert!(!h.contains("remove-room"));
    }
}

#[cfg(test)]
mod dump {
    use super::tests::render;
    use super::*;
    use pp_contracts::GroupSource;

    /// PP_DUMP_HTML=/path/file.html cargo test -p pp-app dump_demo -- --ignored  (visual check only)
    #[test]
    #[ignore]
    fn dump_demo() {
        let Ok(path) = std::env::var("PP_DUMP_HTML") else {
            return;
        };
        let g = vec![
            GroupSummary {
                key: "hosted:a".into(),
                name: "Alpha council".into(),
                source: GroupSource::Hosted,
                members: 4,
                omitted: None,
            },
            GroupSummary {
                key: "mirror:z".into(),
                name: "Desktop room".into(),
                source: GroupSource::DesktopMirror,
                members: 3,
                omitted: Some(42),
            },
        ];
        let l = |a: &str, u: bool, t: &str, m: f64| Line {
            id: a.into(),
            author: a.into(),
            is_user: u,
            text: t.into(),
            at: 1.7e9 + m,
        };
        let lines = vec![
            l("You", true, "Please review the **plan** and list risks.", 0.0),
            l("snape", false, "Three risks:\n\n1. token handling\n2. `orphan` processes\n3. [docs](https://example.com)\n\n```rust\nfn main() {}\n```", 90.0),
            l("evil", false, "<script>alert(1)</script> [x](javascript:alert(1))", 120.0),
        ];
        std::fs::write(
            path,
            render(
                Rail::Ready(g),
                Some("mirror:z"),
                Pane::Ready {
                    lines,
                    omitted: Some(42),
                },
            ),
        )
        .unwrap();
    }
}

#[cfg(test)]
mod perf {
    use super::*;
    use pp_contracts::GroupSource;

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
        let groups = vec![GroupSummary {
            key: "mirror:a".into(),
            name: "A".into(),
            source: GroupSource::DesktopMirror,
            members: 2,
            omitted: None,
        }];
        // the usual view draws only the newest few; the worst case is the owner asking for all of them
        let few = super::tests::render_all_o(
            Rail::Ready(groups.clone()),
            Some("mirror:a"),
            Pane::Ready {
                lines: lines.clone(),
                omitted: None,
            },
            None,
            None,
            None,
            HashMap::new(),
            None,
            vec![],
            true,
            None,
        );
        assert_eq!(
            few.matches("class=\"msg\"").count() + few.matches("class=\"msg you\"").count(),
            PAGE
        );
        super::tests::set_shown(2000);
        let h = super::tests::render_all_o(
            Rail::Ready(groups),
            Some("mirror:a"),
            Pane::Ready {
                lines,
                omitted: None,
            },
            None,
            None,
            None,
            HashMap::new(),
            None,
            vec![],
            true,
            None,
        );
        super::tests::set_shown(0);
        let dt = t.elapsed();
        eprintln!("2000 msgs -> {} KiB html in {:?}", h.len() / 1024, dt);
        assert!(
            h.matches("class=\"msg\"").count() + h.matches("class=\"msg you\"").count() == 2000
        );
        assert!(dt < std::time::Duration::from_secs(3), "too slow: {dt:?}");
    }
}
