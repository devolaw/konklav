use pulldown_cmark::{html, CowStr, Event, Options, Parser, Tag, TagEnd};

fn safe_url(u: &str) -> bool {
    let l = u.trim().to_ascii_lowercase();
    l.starts_with("https://") || l.starts_with("http://") || l.starts_with("mailto:")
}

/// Markdown -> HTML for UNTRUSTED room text:
/// raw HTML is shown as text, links keep only http(s)/mailto targets, images become their alt text
/// (no remote loads).
pub fn render(md: &str) -> String {
    let mut in_image = 0usize;
    let parser = Parser::new_ext(md, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES)
        .filter_map(move |e| match e {
            Event::Html(s) | Event::InlineHtml(s) => Some(Event::Text(s)),
            Event::Start(Tag::Image { .. }) => {
                in_image += 1;
                None
            }
            Event::End(TagEnd::Image) => {
                in_image = in_image.saturating_sub(1);
                None
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let dest = if safe_url(&dest_url) {
                    dest_url
                } else {
                    CowStr::from("#")
                };
                Some(Event::Start(Tag::Link {
                    link_type,
                    dest_url: dest,
                    title,
                    id,
                }))
            }
            other => Some(other),
        });
    let mut out = String::new();
    html::push_html(&mut out, parser);
    out
}

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    fn renders_basic_markdown() {
        assert!(render("**hi**").contains("<strong>hi</strong>"));
    }

    #[test]
    fn raw_html_is_escaped_not_executed() {
        let h = render("<script>alert(1)</script> and <img src=x onerror=alert(1)>");
        assert!(!h.contains("<script>"));
        assert!(!h.contains("<img"));
        assert!(h.contains("&lt;script&gt;"));
    }

    #[test]
    fn javascript_and_data_links_are_neutralised() {
        for u in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "data:text/html,<b>x</b>",
            "file:///etc/passwd",
        ] {
            let h = render(&format!("[x]({u})"));
            assert!(h.contains("href=\"#\""), "{u} -> {h}");
        }
        assert!(render("[x](https://example.com)").contains("href=\"https://example.com\""));
    }

    #[test]
    fn images_never_load() {
        let h = render("![alt](https://evil.example/p.png)");
        assert!(!h.contains("<img"), "{h}");
    }
}
