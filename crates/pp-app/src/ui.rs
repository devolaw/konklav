use crate::markdown;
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
    pub on_select: EventHandler<String>,
}

#[component]
pub fn View(props: ViewProps) -> Element {
    let is_mirror = props.selected.as_deref().is_some_and(|k| k.starts_with("mirror:"));
    rsx! {
        style { "{CSS}" }
        div { class: "shell",
            nav { class: "rail",
                h1 { "Patch Parliament" }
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
                match &props.pane {
                    Pane::Idle => rsx! { p { class: "muted", "Select a group." } },
                    Pane::Loading => rsx! { p { class: "muted", "Loading…" } },
                    Pane::Failed(e) => rsx! { p { class: "err", "{e}" } },
                    Pane::Ready { lines, omitted } => rsx! {
                        if is_mirror {
                            div { class: "banner",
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

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn render(rail: Rail, selected: Option<&str>, pane: Pane) -> String {
        #[derive(Clone, Props, PartialEq)]
        struct W {
            rail: Rail,
            selected: Option<String>,
            pane: Pane,
        }
        fn wrap(p: W) -> Element {
            rsx! { View { rail: p.rail, selected: p.selected, pane: p.pane, on_select: |_| {} } }
        }
        let mut vd = VirtualDom::new_with_props(wrap, W { rail, selected: selected.map(Into::into), pane });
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
