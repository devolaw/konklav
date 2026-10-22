use crate::markdown;
use crate::observer_view::ObserverView;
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

pub fn fmt_time(secs: f64) -> String {
    let s = secs as i64;
    format!("{:02}:{:02}", (s / 3600) % 24, (s / 60) % 60)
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
    pub on_draft: EventHandler<String>,
    pub on_send: EventHandler<String>,
    pub on_stop: EventHandler<()>,
    pub on_select: EventHandler<String>,
    pub boards: Vec<String>,
    pub on_arm: EventHandler<(String, String)>,
    pub on_continue: EventHandler<()>,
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
    let mut board = use_signal(String::new);
    // The user's explicit pick (None = never touched). The default is derived from the CURRENT members on every
    // render: the first render happens before a room is selected, so a value computed once would stay empty.
    let mut chair_pick = use_signal(|| None::<String>);
    let mut adopt_text = use_signal(String::new);
    let chair = chair_pick().unwrap_or_else(|| default_chair(&props.members));
    let is_mirror = props.selected.as_deref().is_some_and(|k| k.starts_with("mirror:"));
    rsx! {
        style { "{CSS}" }
        div { class: "shell",
            nav { class: "rail",
                h1 { "Patch Parliament" }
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
                                    div { class: "name", "{g.name}" }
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
                    Pane::Idle => rsx! { p { class: "muted", "Select a group." } },
                    Pane::Loading => rsx! { p { class: "muted", "Loading…" } },
                    Pane::Failed(e) => rsx! { p { class: "err", "{e}" } },
                    Pane::Ready { lines, omitted } => rsx! {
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
                                        select { id: "board", value: "{board}", onchange: move |e| board.set(e.value()),
                                            option { value: "", "(no board — cards are not tracked)" }
                                            for b in props.boards.clone() {
                                                option { value: "{b}", selected: *board.read() == b, "{b}" }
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
                                    if o.can_arm { button { id: "arm", onclick: move |_| props.on_arm.call((chair.clone(), board.read().clone())), "Arm on latest request (read-only)" } }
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
                            }
                        }
                        if is_mirror {
                            div { class: "banner",
                                button { id: "import-room", class: "importbtn", onclick: move |_| props.on_import.call(()), "Import as hosted room…" }
                                "Read-only view of a Desktop bot group (synced mirror; may lag the Desktop)."
                                if let Some(n) = omitted { " At least {n} earlier messages are not in the mirror." }
                            }
                        }
                        div { class: "log",
                            if lines.is_empty() { p { class: "muted", "No messages." } }
                            for (i, l) in lines.iter().enumerate() {
                                div { key: "{l.id}-{i}", class: if l.is_user { "msg user" } else { "msg" },
                                    div { class: "who", "{l.author}" span { class: "time", " {fmt_time(l.at)} UTC" } }
                                    div { class: "body", dangerous_inner_html: markdown::render(&l.text) }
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
        #[derive(Clone, Props, PartialEq)]
        struct W {
            rail: Rail,
            selected: Option<String>,
            pane: Pane,
            observer: Option<ObserverView>,
            form: Option<RoomForm>,
        }
        fn wrap(p: W) -> Element {
            rsx! { View { rail: p.rail, selected: p.selected, pane: p.pane, observer: p.observer, draft: String::new(), notice: None, boards: vec![], on_continue: |_| {}, on_adopt: |_| {}, on_draft: |_| {}, on_send: |_| {}, on_stop: |_| {}, members: vec![("m-chair".into(), "Chair".into()), ("m2".into(), "EM".into())], on_select: |_| {}, on_arm: |_| {}, on_pause: |_| {}, on_refresh: |_| {}, form: p.form, on_new_room: |_| {}, on_import: |_| {}, on_form: |_| {}, on_form_submit: |_| {}, on_form_cancel: |_| {} } }
        }
        let mut vd = VirtualDom::new_with_props(wrap, W { rail, selected: selected.map(Into::into), pane, observer, form });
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
            continue_by: 10,
            adopt_ok: true,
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
        assert!(h.contains("id=\"rf-allow\"") && !h.contains("checked"), "sending is unticked by default");
        f.allow_sends = true;
        let on = render_full(Rail::Ready(groups()), Some("hosted:a"), Pane::Idle, None, Some(f));
        assert!(on.contains("checked"));
        let imp = RoomForm::from_mirror("Zed", &pp_contracts::MirrorRoom { name: Some("Zed".into()), room_id: None, members: vec![], log: vec![], omitted: None }, vec![]);
        let h = render_full(Rail::Ready(groups()), Some("mirror:id:z"), Pane::Idle, None, Some(imp));
        assert!(h.contains("Import “Zed” as a hosted room") && h.contains("Chat history is not copied"));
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
        assert!(h.contains("14:05 UTC"));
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
