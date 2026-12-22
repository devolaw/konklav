//! Reading aid for a room: what is being decided, and when the OWNER is needed. Pure (no IO), deterministic, no model calls.
//!
//! Everything here is a *heuristic over untrusted text*; it only decides what to highlight. It never sends, never closes a
//! question on the owner's behalf (the owner dismisses), and a wrong guess is always recoverable (the full message is one click away).
//!
//! Rules (derived from a real 55-message council room, see docs/ROUND2_READING.md):
//! - **Ask** = the Chair (given, or inferred as the member who opens most messages with GREEN/BLOCK) tags the owner (`@user`) and
//!   asks (a `?`, "yes or no", authorize/approve/confirm) — or ANY member writes an explicit `Ask-Owner: question | option / option` line.
//! - **Reminder** = another member tags the owner while an ask is open ("logged, still unanswered"). It is attached to the ask
//!   (count), never shown as a new question.
//! - A new ask by the same asker replaces their older open one (repeat). A genuine human message closes every older ask.
//!   A Chair verdict does NOT close an ask (it often is not an answer).
//! - **Verdict** = a Chair message opening with GREEN/BLOCK/YELLOW/RED (optionally in `**bold**`); its headline is the bold span.
use crate::model::RootReason;
use crate::root::{continuation_question, ROOT_HEADER};
use pp_contracts::Line;

/// Handles that address the human owner in a hosted room (`@user` is Hermes' own).
pub const OWNER_HANDLES: [&str; 2] = ["user", "owner"];
/// Messages longer than this are shown collapsed to their headline.
pub const LONG_CHARS: usize = 600;
const VERDICTS: [&str; 4] = ["GREEN", "BLOCK", "YELLOW", "RED"];

/// One transcript message, source-neutral (hosted log or Desktop mirror).
#[derive(Debug, Clone, PartialEq)]
pub struct DLine {
    pub seq: i64,
    /// `member:m-…` for hosted members, a display name for mirrors; the human is `is_user`.
    pub author: String,
    pub is_user: bool,
    pub text: String,
    pub at: f64,
}

/// Hosted lines carry `room:seq` ids; mirror lines do not (position + 1 is used so order and uniqueness hold).
pub fn dlines(lines: &[Line]) -> Vec<DLine> {
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let seq =
                l.id.rsplit(':')
                    .next()
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(i as i64 + 1);
            DLine {
                seq,
                author: l.author.clone(),
                is_user: l.is_user,
                text: l.text.clone(),
                at: l.at,
            }
        })
        .collect()
}

pub fn short_author(a: &str) -> String {
    let a = a.strip_prefix("member:").unwrap_or(a);
    a.strip_prefix("m-").unwrap_or(a).to_string()
}

fn same_member(author: &str, id: &str) -> bool {
    let a = author.strip_prefix("member:").unwrap_or(author);
    a == id || short_author(author) == short_author(id)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub seq: i64,
    pub asker: String,
    pub question: String,
    /// From an `Ask-Owner: q | a / b` line.
    pub options: Vec<String>,
    pub at: f64,
    /// Reminders from other members + repeats by the asker, since this ask was posted.
    pub reminders: u32,
    /// Written with the explicit `Ask-Owner:` convention (high confidence) vs inferred.
    pub explicit: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub seq: i64,
    pub author: String,
    /// GREEN / BLOCK / YELLOW / RED
    pub kind: String,
    pub headline: String,
    pub at: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Digest {
    pub chair: Option<String>,
    pub chair_inferred: bool,
    pub open_asks: Vec<Ask>,
    pub answered_or_superseded: usize,
    /// Owner tagged outside any ask (after the last human message), newest last.
    pub mentions: Vec<i64>,
    pub verdicts: Vec<Verdict>,
    /// The Chair's own briefings, oldest first.
    pub briefings: Vec<Briefing>,
    pub last_seq: i64,
    pub last_human_seq: i64,
}

impl Verdict {
    /// The headline without its leading GREEN/BLOCK word ("GREEN — proceed." → "proceed.").
    pub fn detail(&self) -> String {
        let h = self.headline.trim();
        let rest = h.strip_prefix(self.kind.as_str()).unwrap_or(h);
        let rest = rest.trim_start_matches([' ', '—', '-', ':', '–']).trim();
        if rest.is_empty() {
            h.to_string()
        } else {
            rest.to_string()
        }
    }
}

impl Digest {
    pub fn latest_verdict(&self) -> Option<&Verdict> {
        self.verdicts.last()
    }
}

/// The app's on-demand request to the Chair (a `message.user` that is neither the owner's input nor a continuation round).
pub fn is_briefing_request(l: &DLine) -> bool {
    l.is_user && crate::root::is_briefing_request_text(&l.text)
}

/// A status briefing the Chair wrote with the `Briefing:` convention. Display-only: the owner is never asked to act on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Briefing {
    pub seq: i64,
    pub author: String,
    pub at: f64,
    /// The one-sentence state of play (may be empty when only bullets were written).
    pub summary: String,
    /// `(label, text)`, label empty for an unlabelled bullet. At most [`MAX_BRIEFING_POINTS`].
    pub points: Vec<(String, String)>,
}

impl Briefing {
    /// What the Chair says only the owner can decide (the `Needs you:` line), if anything.
    pub fn needs_you(&self) -> Option<&str> {
        self.points
            .iter()
            .find(|(l, t)| {
                l == "Needs you"
                    && !t.trim().is_empty()
                    && !t.trim().eq_ignore_ascii_case("nothing")
            })
            .map(|(_, t)| t.as_str())
    }
}

pub const MAX_BRIEFING_POINTS: usize = 6;
const BRIEFING_LABELS: [&str; 6] = ["done", "now", "next", "blocked", "needs you", "goal"];

fn bullet_body(line: &str) -> Option<&str> {
    let t = line.trim();
    ['-', '*', '\u{2022}']
        .iter()
        .find_map(|b| t.strip_prefix(*b))
        .filter(|r| r.starts_with(' ') || r.starts_with('\t'))
        .map(str::trim)
}

fn label_split(body: &str) -> (String, String) {
    let b = body.trim().trim_start_matches("**");
    if let Some((l, rest)) = b.split_once(':') {
        let label = l.trim().trim_end_matches("**").trim();
        if BRIEFING_LABELS.contains(&label.to_ascii_lowercase().as_str()) {
            let mut lab = label.to_string();
            if let Some(c) = lab.get_mut(0..1) {
                c.make_ascii_uppercase();
            }
            return (
                lab,
                clip(&strip_md(rest.trim_start_matches("**").trim()), 240),
            );
        }
    }
    (String::new(), clip(&strip_md(body), 240))
}

/// The first `Briefing:` block in a message: the line that starts with it (plain, bold or bulleted; a quoted `>` line does not count),
/// then the bullet lines straight after it.
pub fn parse_briefing(text: &str) -> Option<(String, Vec<(String, String)>)> {
    let lines: Vec<&str> = text.lines().collect();
    for (i, raw) in lines.iter().enumerate() {
        let t = raw.trim();
        if t.starts_with('>') {
            continue;
        }
        let l = t
            .trim_start_matches(['-', '*', ' '])
            .trim_start_matches("**");
        if !l.to_ascii_lowercase().starts_with("briefing:") {
            continue;
        }
        let summary = clip(
            &strip_md(
                l["briefing:".len()..]
                    .trim()
                    .trim_start_matches("**")
                    .trim(),
            ),
            280,
        );
        let mut points = vec![];
        for next in &lines[i + 1..] {
            if next.trim().is_empty() {
                if points.is_empty() {
                    continue;
                } else {
                    break;
                }
            }
            match bullet_body(next) {
                Some(b) if points.len() < MAX_BRIEFING_POINTS => points.push(label_split(b)),
                Some(_) => break,
                None => break,
            }
        }
        if summary.is_empty() && points.is_empty() {
            continue;
        }
        return Some((summary, points));
    }
    None
}

pub fn is_auto_round(l: &DLine) -> bool {
    l.is_user
        && (l.text.starts_with(ROOT_HEADER_PREFIX)
            || l.text.starts_with(crate::root::LEGACY_ROOT_HEADER_PREFIX))
}
const ROOT_HEADER_PREFIX: &str = "Konklav continuation";

/// `@handle` tokens, same shape Hermes scans.
fn mentions_owner(text: &str) -> bool {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'@' && (i == 0 || !b[i - 1].is_ascii_alphanumeric()) {
            let rest = &text[i + 1..];
            let h: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
                .collect();
            let h = h
                .trim_end_matches(['.', ':', '-', '_'])
                .to_ascii_lowercase();
            if OWNER_HANDLES.contains(&h.as_str()) {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn strip_md(s: &str) -> String {
    s.replace("**", "").replace('`', "").replace(['\r'], "")
}

fn clip(s: &str, n: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!(
            "{}…",
            s.chars()
                .take(n.saturating_sub(1))
                .collect::<String>()
                .trim_end()
        )
    }
}

/// Opening verdict word (GREEN/BLOCK/…) of a message, if it opens with one (plain or `**bold**`).
pub fn verdict_kind(text: &str) -> Option<&'static str> {
    let t = text.trim_start().trim_start_matches('*').trim_start();
    VERDICTS.iter().copied().find(|v| {
        t.starts_with(v)
            && t[v.len()..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric())
    })
}

/// First bold span at the very start (the headline members use for decisions); else the first sentence/line.
pub fn headline(text: &str) -> String {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix("**") {
        if let Some(end) = rest.find("**") {
            let h = rest[..end].trim();
            if !h.is_empty() {
                return clip(&strip_md(h), 220);
            }
        }
    }
    let flat = strip_md(t);
    let first_line = flat
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let cut = first_line
        .char_indices()
        .find(|(i, c)| {
            matches!(c, '.' | '?' | '!')
                && first_line[*i + 1..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace)
        })
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(first_line.len());
    clip(&first_line[..cut], 180)
}

fn sentences(text: &str) -> Vec<String> {
    let flat = strip_md(text);
    let mut out = vec![];
    for line in flat.lines() {
        let mut cur = String::new();
        let chars: Vec<char> = line.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            cur.push(*c);
            if matches!(c, '.' | '?' | '!') && chars.get(i + 1).is_none_or(|n| n.is_whitespace()) {
                out.push(std::mem::take(&mut cur));
            }
        }
        if !cur.trim().is_empty() {
            out.push(cur);
        }
    }
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn strip_owner_mentions(s: &str) -> String {
    let mut out = s.to_string();
    for h in OWNER_HANDLES {
        for pat in [
            format!("@{h},"),
            format!("@{h} —"),
            format!("@{h}:"),
            format!("@{h}"),
        ] {
            out = out.replace(&pat, "");
        }
    }
    out.trim()
        .trim_start_matches([',', '—', '-', ':'])
        .trim()
        .to_string()
}

/// The question part of an inferred ask: sentences with `?`, else the yes/no/authorize sentence, else the headline.
pub fn extract_question(text: &str) -> String {
    let ss = sentences(text);
    let q: Vec<&String> = ss.iter().filter(|s| s.contains('?')).collect();
    let picked: Vec<&String> = if !q.is_empty() {
        q.into_iter().take(2).collect()
    } else {
        let alt: Vec<&String> = ss
            .iter()
            .filter(|s| {
                let l = s.to_ascii_lowercase();
                l.contains("yes or no")
                    || l.contains("authorize")
                    || l.contains("approve")
                    || l.contains("confirm")
            })
            .take(1)
            .collect();
        alt
    };
    let joined = if picked.is_empty() {
        headline(text)
    } else {
        picked
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    clip(&strip_owner_mentions(&joined), 360)
}

/// Explicit convention line: `Ask-Owner: question | option A / option B` (optionally bold / bulleted).
pub fn explicit_ask(text: &str) -> Option<(String, Vec<String>)> {
    for line in text.lines() {
        let l = line.trim().trim_start_matches(['-', '*', '>', ' ']).trim();
        let l = l.trim_start_matches("**");
        let lower = l.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("ask-owner:") {
            let _ = rest;
            let body = l["ask-owner:".len()..].trim().trim_end_matches("**").trim();
            if body.is_empty() {
                continue;
            }
            let (q, opts) = match body.split_once('|') {
                Some((q, o)) => (
                    q.trim(),
                    o.split('/')
                        .map(|x| strip_md(x).trim().to_string())
                        .filter(|x| !x.is_empty())
                        .take(6)
                        .collect::<Vec<_>>(),
                ),
                None => (body, vec![]),
            };
            let q = strip_md(q);
            if q.trim().is_empty() {
                continue;
            }
            return Some((
                clip(q.trim(), 360),
                opts.into_iter().map(|o| clip(&o, 80)).collect(),
            ));
        }
    }
    None
}

fn looks_like_question(text: &str) -> bool {
    let l = text.to_ascii_lowercase();
    l.contains('?')
        || l.contains("yes or no")
        || l.contains("authorize")
        || l.contains("approve")
        || l.contains("confirm")
}

/// Chair given, else the member with the most verdict-opening messages (None when nobody has one).
pub fn infer_chair(lines: &[DLine]) -> Option<String> {
    let mut counts: Vec<(String, usize)> = vec![];
    for l in lines
        .iter()
        .filter(|l| !l.is_user && verdict_kind(&l.text).is_some())
    {
        match counts.iter_mut().find(|(a, _)| *a == l.author) {
            Some(c) => c.1 += 1,
            None => counts.push((l.author.clone(), 1)),
        }
    }
    counts.into_iter().max_by_key(|(_, n)| *n).map(|(a, _)| a)
}

pub fn analyze(lines: &[DLine], chair: Option<&str>) -> Digest {
    let (chair_author, inferred): (Option<String>, bool) = match chair.filter(|c| !c.is_empty()) {
        Some(c) => (Some(c.to_string()), false),
        None => (infer_chair(lines), true),
    };
    let is_chair = |a: &str| chair_author.as_deref().is_some_and(|c| same_member(a, c));
    let mut d = Digest {
        chair: chair_author.clone(),
        chair_inferred: inferred && chair_author.is_some(),
        ..Default::default()
    };
    for l in lines {
        d.last_seq = d.last_seq.max(l.seq);
        if l.is_user {
            if !is_auto_round(l) && !is_briefing_request(l) {
                // a genuine human message answers (or at least engages with) every older question
                d.answered_or_superseded += d.open_asks.iter().filter(|a| a.seq < l.seq).count();
                d.open_asks.retain(|a| a.seq > l.seq);
                d.mentions.clear();
                d.last_human_seq = l.seq;
            }
            continue;
        }
        if let Some(k) = verdict_kind(&l.text) {
            if chair_author.is_none() || is_chair(&l.author) {
                d.verdicts.push(Verdict {
                    seq: l.seq,
                    author: l.author.clone(),
                    kind: k.to_string(),
                    headline: headline(&l.text),
                    at: l.at,
                });
            }
        }
        if is_chair(&l.author) && chair_author.is_some() {
            if let Some((summary, points)) = parse_briefing(&l.text) {
                d.briefings.push(Briefing {
                    seq: l.seq,
                    author: l.author.clone(),
                    at: l.at,
                    summary,
                    points,
                });
            }
        }
        let explicit = explicit_ask(&l.text);
        let tagged = mentions_owner(&l.text);
        let inferred_ask = tagged && is_chair(&l.author) && looks_like_question(&l.text);
        if explicit.is_some() || inferred_ask {
            let (question, options, ex) = match explicit {
                Some((q, o)) => (q, o, true),
                None => (extract_question(&l.text), vec![], false),
            };
            let mut reminders = 0;
            if let Some(i) = d.open_asks.iter().position(|a| a.asker == l.author) {
                // the asker repeats themselves: one open ask, carrying the count
                let old = d.open_asks.remove(i);
                reminders = old.reminders + 1;
                d.answered_or_superseded += 1;
            }
            d.mentions.clear(); // earlier tags were part of the lead-up to this question
            d.open_asks.push(Ask {
                seq: l.seq,
                asker: l.author.clone(),
                question,
                options,
                at: l.at,
                reminders,
                explicit: ex,
            });
        } else if tagged {
            // somebody else tags the owner: a reminder of the open ask(s) if there are any, else just a mention
            if let Some(a) = d.open_asks.last_mut() {
                a.reminders += 1;
            } else {
                d.mentions.push(l.seq);
            }
        }
    }
    d
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Human,
    AutoRound,
    Member,
}

/// Per-message facts the transcript uses to collapse, highlight and filter.
#[derive(Debug, Clone, PartialEq)]
pub struct RowMeta {
    pub seq: i64,
    pub kind: RowKind,
    pub headline: String,
    pub long: bool,
    pub verdict: Option<String>,
    pub chair: bool,
    pub asks_you: bool,
    pub mentions_you: bool,
    pub cards: Vec<String>,
    pub author: String,
    pub words: usize,
}

pub fn card_ids(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let mut out: Vec<String> = vec![];
    let mut i = 0;
    while i + 10 <= b.len() {
        if b[i] == b't'
            && b[i + 1] == b'_'
            && (i == 0 || (!b[i - 1].is_ascii_alphanumeric() && b[i - 1] != b'_'))
            && text.is_char_boundary(i + 10)
        {
            let cand = &text[i..i + 10];
            let hex = cand[2..]
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
            if hex
                && b.get(i + 10)
                    .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'_')
            {
                if !out.iter().any(|x| x == cand) {
                    out.push(cand.to_string());
                }
                i += 10;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// "App round · t_5ecd3019 completed" — the one line an automatic round is collapsed to.
/// `["t_5ecd3019 completed", …]` from the round's "Pending linked-work milestones" block.
pub fn milestone_items(text: &str) -> Vec<String> {
    let mut items: Vec<String> = vec![];
    let mut in_block = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("Pending linked-work milestones") {
            in_block = true;
            continue;
        }
        if in_block {
            if let Some(rest) = t.strip_prefix("- task ") {
                let mut it = rest.split_whitespace();
                if let (Some(id), Some(kind)) = (it.next(), it.next()) {
                    items.push(format!("{id} {kind}"));
                }
                continue;
            }
            if !t.is_empty() {
                in_block = false;
            }
        }
    }
    items
}

pub fn autoround_summary(text: &str) -> String {
    let items = milestone_items(text);
    if items.is_empty() {
        "App round · asked the council to continue".to_string()
    } else {
        let more = items.len().saturating_sub(3);
        let mut s = format!(
            "App round · {}",
            items.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        );
        if more > 0 {
            s.push_str(&format!(" +{more} more"));
        }
        s
    }
}

pub fn row_metas(lines: &[DLine], d: &Digest) -> Vec<RowMeta> {
    lines
        .iter()
        .map(|l| {
            let kind = if is_auto_round(l) || is_briefing_request(l) {
                RowKind::AutoRound
            } else if l.is_user {
                RowKind::Human
            } else {
                RowKind::Member
            };
            let chair = !l.is_user
                && d.chair
                    .as_deref()
                    .is_some_and(|c| same_member(&l.author, c));
            let verdict = if chair || d.chair.is_none() {
                verdict_kind(&l.text).map(str::to_string)
            } else {
                None
            };
            RowMeta {
                seq: l.seq,
                kind,
                headline: if is_briefing_request(l) {
                    "The app asked the Chair for a status briefing.".to_string()
                } else if kind == RowKind::AutoRound {
                    autoround_summary(&l.text)
                } else {
                    headline(&l.text)
                },
                long: kind == RowKind::AutoRound || l.text.chars().count() > LONG_CHARS,
                verdict,
                chair,
                asks_you: d.open_asks.iter().any(|a| a.seq == l.seq),
                mentions_you: !l.is_user && mentions_owner(&l.text),
                cards: if kind == RowKind::AutoRound {
                    vec![]
                } else {
                    card_ids(&l.text)
                },
                author: short_author(&l.author),
                words: l.text.split_whitespace().count(),
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Unread {
    pub messages: usize,
    pub words: usize,
}

/// Council messages after `last_seen_seq` (the owner's own and automatic rounds do not count as "new to read").
pub fn unread(lines: &[DLine], last_seen_seq: i64) -> Unread {
    let mut u = Unread::default();
    for l in lines.iter().filter(|l| l.seq > last_seen_seq && !l.is_user) {
        u.messages += 1;
        u.words += l.text.split_whitespace().count();
    }
    u
}

/// First line that is new since `last_seen_seq` (where the "new since you last looked" marker goes).
pub fn first_unread_seq(lines: &[DLine], last_seen_seq: i64) -> Option<i64> {
    lines
        .iter()
        .find(|l| l.seq > last_seen_seq && !l.is_user)
        .map(|l| l.seq)
}

#[allow(dead_code)]
const _: &str = ROOT_HEADER; // keep the two header definitions tied together

// ───────────────────────── sent-log: what the app posted into the room, and why ─────────────────────────

/// One automatic round the app posted (read back from the room log, so it is exactly what the council saw).
#[derive(Debug, Clone, PartialEq)]
pub struct AppRound {
    pub seq: i64,
    pub at: f64,
    /// 1-based position among the app's rounds in this transcript.
    pub n: usize,
    pub reason: RootReason,
    /// A sentence a person can read.
    pub why: String,
    /// Linked-card milestones carried by this round ("t_5ecd3019 completed").
    pub cards: Vec<String>,
    /// Council messages written after it, before the next app round or a message from you.
    pub replies: usize,
    pub repliers: Vec<String>,
    /// Words in those replies (rough cost of the round).
    pub reply_words: usize,
    /// Seconds between this round and the first reply, when there was one.
    pub first_reply_secs: Option<i64>,
}

fn reason_of(text: &str) -> Option<RootReason> {
    let marks = [
        (
            RootReason::Combined,
            continuation_question(RootReason::Combined, false),
        ),
        (
            RootReason::EpisodeSettledDecision,
            continuation_question(RootReason::EpisodeSettledDecision, false),
        ),
        (
            RootReason::EpisodeBoundedContinuation,
            continuation_question(RootReason::EpisodeBoundedContinuation, false),
        ),
        (
            RootReason::BoardResult,
            "A linked result arrived".to_string(),
        ),
        (
            RootReason::StuckWork,
            continuation_question(RootReason::StuckWork, false),
        ),
    ];
    marks
        .into_iter()
        .find(|(_, q)| text.contains(&q.chars().take(40).collect::<String>()))
        .map(|(r, _)| r)
}

fn why_text(reason: Option<RootReason>, cards: &[String]) -> String {
    let c = if cards.is_empty() {
        String::new()
    } else {
        format!(" ({})", cards.join(", "))
    };
    match reason {
        Some(RootReason::EpisodeSettledDecision) => "The council had gone quiet without a decision, so the app asked the Chair to choose the next move.".into(),
        Some(RootReason::EpisodeBoundedContinuation) => "The last discussion ended with the goal still open, so the app asked the council to keep going.".into(),
        Some(RootReason::BoardResult) => format!("A linked card finished{c}, so the app told the council about the result."),
        Some(RootReason::StuckWork) => format!("A card the room was waiting on is stuck{c}, so the app told the council and asked the Execution Manager to unblock it."),
        Some(RootReason::Combined) => format!("The council had gone quiet and a linked card finished{c}, so the app asked for the next move in one message."),
        None => "The app asked the council to continue.".into(),
    }
}

/// Every automatic round in the transcript, oldest first.
pub fn app_rounds(lines: &[DLine]) -> Vec<AppRound> {
    let mut out: Vec<AppRound> = vec![];
    let mut cur: Option<usize> = None;
    for l in lines {
        if is_auto_round(l) {
            let cards = milestone_items(&l.text);
            let reason = reason_of(&l.text);
            out.push(AppRound {
                seq: l.seq,
                at: l.at,
                n: out.len() + 1,
                reason: reason.unwrap_or(RootReason::EpisodeBoundedContinuation),
                why: why_text(reason, &cards),
                cards,
                replies: 0,
                repliers: vec![],
                reply_words: 0,
                first_reply_secs: None,
            });
            cur = Some(out.len() - 1);
        } else if is_briefing_request(l) {
            // the app's side request: not a round, and it does not end the replies counted for the previous one
        } else if l.is_user {
            cur = None;
        } else if let Some(i) = cur {
            let r = &mut out[i];
            r.replies += 1;
            r.reply_words += l.text.split_whitespace().count();
            let who = short_author(&l.author);
            if !r.repliers.contains(&who) {
                r.repliers.push(who);
            }
            r.first_reply_secs
                .get_or_insert(((l.at - r.at).max(0.0)) as i64);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(seq: i64, who: &str, text: &str) -> DLine {
        DLine {
            seq,
            author: format!("member:m-{who}"),
            is_user: false,
            text: text.into(),
            at: seq as f64,
        }
    }
    fn h(seq: i64, text: &str) -> DLine {
        DLine {
            seq,
            author: "You".into(),
            is_user: true,
            text: text.into(),
            at: seq as f64,
        }
    }
    fn round(seq: i64, body: &str) -> DLine {
        DLine {
            seq,
            author: "You".into(),
            is_user: true,
            text: format!("{ROOT_HEADER_PREFIX} — automation.\n{body}"),
            at: seq as f64,
        }
    }

    /// Shapes copied from a real room, with fictional content.
    fn room() -> Vec<DLine> {
        vec![
            h(1, "Let's continue the build"),
            m(4, "router", "@lead @a @b @user — \"continue\" does not release a build. Is anything ready? Nothing is running."),
            m(15, "lead", "**BLOCK — capture remains unauthorized under the standing rule.**\n\n@router, keep three distinctions explicit."),
            m(17, "router", "@lead @a — logged. The BLOCK stands."),
            m(29, "router", "@user @lead — logged. This continue is the same resume, not an authorization."),
            m(32, "lead", "@user, let's make the decision concrete:\n\n**Do you authorize @router to route an Executor to edit the policy file?** One word is enough."),
            h(46, "I authorize @router to route an Executor to edit the policy file"),
            m(52, "router", "@lead @user — logged. That sentence is a resume, not an answer to the question."),
            m(56, "lead", "@user, **yes or no: may the Executor edit the policy file so this slice can use hashed frames?** Answer in one word."),
            m(75, "router", "@user @lead @a — logged, and not routed. It does not answer the operative yes-or-no."),
            round(97, "Pending linked-work milestones (coalesced into this one root):\n- task t_5ecd3019 completed (event 6218)\n- task t_aaaaaaaa blocked (event 6219)\n\nQuestion"),
            m(80, "lead", "**GREEN — configuration edit only: the owner has explicitly authorized the update.**\n\nThe rest."),
        ]
    }

    #[test]
    fn the_chairs_question_is_the_only_open_ask_and_the_router_logs_are_reminders() {
        let mut lines = room();
        lines.sort_by_key(|l| l.seq);
        let d = analyze(&lines, Some("m-lead"));
        assert_eq!(d.open_asks.len(), 1, "{:?}", d.open_asks);
        let a = &d.open_asks[0];
        assert_eq!(
            (a.seq, a.asker.as_str(), a.explicit),
            (56, "member:m-lead", false)
        );
        assert!(
            a.question
                .starts_with("yes or no: may the Executor edit the policy file"),
            "{}",
            a.question
        );
        assert!(!a.question.contains("@user") && !a.question.contains("**"));
        // the router's later log line (75) is a reminder; earlier ones (4, 29, 52) were lead-up. None created a question.
        assert_eq!(a.reminders, 1, "{a:?}");
        assert!(
            d.answered_or_superseded >= 1,
            "the human reply at 46 closed the first ask"
        );
        assert!(
            d.mentions.is_empty(),
            "mentions after an open ask are reminders"
        );
    }

    #[test]
    fn a_human_message_closes_every_older_ask_and_dismissal_is_the_owners_alone() {
        let mut lines = room();
        lines.push(h(90, "Yes."));
        lines.sort_by_key(|l| l.seq);
        let d = analyze(&lines, Some("m-lead"));
        assert!(d.open_asks.is_empty());
        assert_eq!(d.last_human_seq, 90);
        // an automatic round is NOT a human answer
        let mut l2 = room();
        l2.push(round(95, "x"));
        l2.sort_by_key(|l| l.seq);
        assert_eq!(analyze(&l2, Some("m-lead")).open_asks.len(), 1);
    }

    #[test]
    fn a_chair_verdict_does_not_close_an_ask() {
        let mut lines = room();
        lines.sort_by_key(|l| l.seq);
        let d = analyze(&lines, Some("m-lead"));
        assert_eq!(
            d.latest_verdict().map(|v| (v.seq, v.kind.as_str())),
            Some((80, "GREEN"))
        );
        assert_eq!(
            d.open_asks.len(),
            1,
            "seq 80 GREEN is later than the ask at 56 and the ask is still open"
        );
    }

    #[test]
    fn verdict_headlines_are_the_bold_span_and_only_the_chairs_count() {
        let lines = vec![
            m(
                1,
                "lead",
                "**BLOCK — capture remains unauthorized.**\n\nbody",
            ),
            m(2, "other", "**GREEN — I think this is fine.**"),
            m(3, "lead", "GREEN: ship it\nmore"),
        ];
        let d = analyze(&lines, Some("m-lead"));
        assert_eq!(
            d.verdicts
                .iter()
                .map(|v| (v.seq, v.kind.as_str()))
                .collect::<Vec<_>>(),
            vec![(1, "BLOCK"), (3, "GREEN")]
        );
        assert_eq!(
            d.verdicts[0].headline,
            "BLOCK — capture remains unauthorized."
        );
        assert_eq!(verdict_kind("GREENHOUSE is not a verdict"), None);
        assert_eq!(verdict_kind("  **RED**"), Some("RED"));
    }

    #[test]
    fn verdict_detail_drops_the_repeated_leading_word() {
        let v = |h: &str| Verdict {
            seq: 1,
            author: "a".into(),
            kind: "BLOCK".into(),
            headline: h.into(),
            at: 0.0,
        };
        assert_eq!(
            v("BLOCK — BLOCK on acceptance remains.").detail(),
            "BLOCK on acceptance remains."
        );
        assert_eq!(
            v("BLOCK — capture unauthorized.").detail(),
            "capture unauthorized."
        );
        assert_eq!(v("BLOCK").detail(), "BLOCK");
    }

    #[test]
    fn the_chair_is_inferred_from_verdicts_when_not_bound() {
        let mut lines = room();
        lines.sort_by_key(|l| l.seq);
        let d = analyze(&lines, None);
        assert_eq!(d.chair.as_deref(), Some("member:m-lead"));
        assert!(d.chair_inferred);
        assert_eq!(d.open_asks.len(), 1);
        let none = analyze(&[m(1, "a", "hello @user, ok?")], None);
        assert!(
            none.chair.is_none() && none.open_asks.is_empty() && none.mentions == vec![1],
            "no chair, no verdicts: a tag is only a mention"
        );
    }

    #[test]
    fn the_explicit_ask_owner_line_works_for_any_member_with_options() {
        let lines = vec![m(3, "scout", "I checked it.\n\n**Ask-Owner:** Ship on Friday or wait for the audit? | Ship Friday / Wait for audit / Neither")];
        let d = analyze(&lines, Some("m-lead"));
        assert_eq!(d.open_asks.len(), 1);
        let a = &d.open_asks[0];
        assert!(a.explicit);
        assert_eq!(a.question, "Ship on Friday or wait for the audit?");
        assert_eq!(a.options, vec!["Ship Friday", "Wait for audit", "Neither"]);
        assert_eq!(
            explicit_ask("- Ask-Owner: plain question").unwrap().0,
            "plain question"
        );
        assert!(explicit_ask("no ask here").is_none() && explicit_ask("Ask-Owner:   ").is_none());
    }

    #[test]
    fn repeats_by_the_same_asker_collapse_into_one_open_ask() {
        let lines = vec![
            m(1, "lead", "@user, may we ship? Please answer."),
            m(2, "lead", "@user, may we ship the build? Still waiting."),
            m(3, "other", "@user ping"),
        ];
        let d = analyze(&lines, Some("m-lead"));
        assert_eq!(d.open_asks.len(), 1);
        assert_eq!((d.open_asks[0].seq, d.open_asks[0].reminders), (2, 2));
    }

    #[test]
    fn owner_mentions_need_a_word_boundary_and_a_known_handle() {
        assert!(
            mentions_owner("hey @user, ok")
                && mentions_owner("(@user)")
                && mentions_owner("@User:")
                && mentions_owner("@owner.")
        );
        assert!(
            !mentions_owner("mail me@user.example")
                && !mentions_owner("@username")
                && !mentions_owner("@lead hello")
                && !mentions_owner("")
        );
    }

    #[test]
    fn headlines_prefer_the_bold_opening_then_the_first_sentence() {
        assert_eq!(
            headline("**GREEN — proceed.** More text"),
            "GREEN — proceed."
        );
        assert_eq!(
            headline("Good chain, and it holds: this is fine. Second sentence."),
            "Good chain, and it holds: this is fine."
        );
        assert_eq!(
            headline("   \n\nFirst line only\nsecond"),
            "First line only"
        );
        assert_eq!(
            headline("é".repeat(400).as_str()).chars().count(),
            180,
            "clipped on a char boundary"
        );
        assert_eq!(headline(""), "");
    }

    #[test]
    fn automatic_rounds_collapse_to_what_changed() {
        let r = round(1, "Pending linked-work milestones (coalesced into this one root):\n- task t_5ecd3019 completed (event 6218)\n\nLinked");
        assert_eq!(
            autoround_summary(&r.text),
            "App round · t_5ecd3019 completed"
        );
        let many = round(2, "Pending linked-work milestones:\n- task t_00000001 completed (event 1)\n- task t_00000002 blocked (event 2)\n- task t_00000003 completed (event 3)\n- task t_00000004 completed (event 4)\n\nx");
        assert_eq!(
            autoround_summary(&many.text),
            "App round · t_00000001 completed, t_00000002 blocked, t_00000003 completed +1 more"
        );
        assert_eq!(
            autoround_summary(&round(3, "nothing pending").text),
            "App round · asked the council to continue"
        );
    }

    #[test]
    fn row_metadata_marks_the_things_the_transcript_collapses_and_highlights() {
        let mut lines = room();
        lines.push(m(99, "x", &"long text. ".repeat(100)));
        lines.sort_by_key(|l| l.seq);
        let d = analyze(&lines, Some("m-lead"));
        let rows = row_metas(&lines, &d);
        let by = |s: i64| rows.iter().find(|r| r.seq == s).unwrap();
        assert_eq!(by(97).kind, RowKind::AutoRound);
        assert!(
            by(97).long
                && by(97).headline.contains("t_5ecd3019 completed")
                && by(97).cards.is_empty()
        );
        assert!(by(56).asks_you && by(56).chair && !by(52).asks_you && by(52).mentions_you);
        assert_eq!(by(80).verdict.as_deref(), Some("GREEN"));
        assert!(by(99).long && !by(4).long);
        assert_eq!(by(1).kind, RowKind::Human);
        assert_eq!(by(15).author, "lead");
    }

    #[test]
    fn card_ids_are_found_only_when_they_stand_alone() {
        assert_eq!(
            card_ids(
                "see `t_5ecd3019`, (t_eaf90711) and t_5ecd3019 again; x_t_aaaaaaaa; t_bbbbbbbbb"
            ),
            vec!["t_5ecd3019", "t_eaf90711"]
        );
    }

    #[test]
    fn unread_counts_council_messages_after_the_last_seen_seq() {
        let mut lines = room();
        lines.sort_by_key(|l| l.seq);
        let u = unread(&lines, 52);
        assert_eq!(
            u.messages, 3,
            "56, 75, 80 — not the human message or the app round"
        );
        assert!(u.words > 10);
        assert_eq!(first_unread_seq(&lines, 52), Some(56));
        assert_eq!(first_unread_seq(&lines, 999), None);
        assert_eq!(
            unread(&lines, 0).messages,
            lines.iter().filter(|l| !l.is_user).count()
        );
    }

    #[test]
    fn mirror_lines_without_seq_ids_still_get_ordered_unique_seqs() {
        let l = |id: &str, a: &str, u: bool| Line {
            id: id.into(),
            author: a.into(),
            is_user: u,
            text: "t".into(),
            at: 1.0,
        };
        let d = dlines(&[
            l("room:7", "member:m-a", false),
            l("m1", "Snape", false),
            l("abc", "You", true),
        ]);
        assert_eq!(d.iter().map(|x| x.seq).collect::<Vec<_>>(), vec![7, 2, 3]);
    }

    #[test]
    fn hostile_text_cannot_break_extraction() {
        let lines = vec![m(
            1,
            "lead",
            "@user, <script>alert(1)</script> **yes or no?** ```` \u{202e}",
        )];
        let d = analyze(&lines, Some("m-lead"));
        assert_eq!(d.open_asks.len(), 1);
        assert!(d.open_asks[0].question.contains("yes or no?"));
        let _ = row_metas(&lines, &d);
    }

    #[test]
    fn the_sent_log_recovers_reason_cards_and_how_the_council_answered() {
        use crate::model::RootReason::*;
        let root = |reason: crate::model::RootReason, cards: &[&str]| {
            let mut t = String::from("Konklav continuation — automation; host attribution may be User(user).\nGoal: g.\n\n");
            if !cards.is_empty() {
                t.push_str("Pending linked-work milestones (coalesced into this one root):\n");
                for c in cards {
                    t.push_str(&format!("- task {c} (event 1)\n"));
                }
                t.push('\n');
            }
            t.push_str(&continuation_question(reason, false));
            t
        };
        let l = |seq: i64, who: &str, user: bool, text: &str, at: f64| DLine {
            seq,
            author: if user {
                "You".into()
            } else {
                format!("member:m-{who}")
            },
            is_user: user,
            text: text.into(),
            at,
        };
        let lines = vec![
            l(1, "", true, "build it", 0.0),
            l(2, "", true, &root(EpisodeSettledDecision, &[]), 100.0),
            l(3, "lead", false, "one two three", 130.0),
            l(4, "scout", false, "four five", 150.0),
            l(5, "lead", false, "six", 160.0),
            l(
                6,
                "",
                true,
                &root(BoardResult, &["t_aaaa1111 completed", "t_bbbb2222 blocked"]),
                400.0,
            ),
            l(7, "", true, "thanks", 500.0),
            l(8, "scout", false, "after the human", 510.0),
            l(
                9,
                "",
                true,
                &root(Combined, &["t_cccc3333 completed"]),
                900.0,
            ),
            l(10, "", true, &root(EpisodeBoundedContinuation, &[]), 1000.0),
        ];
        let r = app_rounds(&lines);
        assert_eq!(r.len(), 4);
        assert_eq!(
            (
                r[0].n,
                r[0].reason,
                r[0].replies,
                r[0].reply_words,
                r[0].first_reply_secs
            ),
            (1, EpisodeSettledDecision, 3, 6, Some(30))
        );
        assert_eq!(r[0].repliers, vec!["lead", "scout"]);
        assert!(r[0].why.contains("gone quiet") && r[0].why.contains("Chair"));
        assert_eq!(
            (r[1].reason, r[1].cards.clone(), r[1].replies),
            (
                BoardResult,
                vec![
                    "t_aaaa1111 completed".to_string(),
                    "t_bbbb2222 blocked".to_string()
                ],
                0
            ),
            "a message from you ends the round's reply window"
        );
        assert!(r[1]
            .why
            .contains("t_aaaa1111 completed, t_bbbb2222 blocked"));
        assert_eq!(
            (r[2].reason, r[2].replies, r[2].first_reply_secs),
            (Combined, 0, None),
            "a root answered by nobody before the next root"
        );
        assert_eq!(r[3].reason, EpisodeBoundedContinuation);
        assert!(app_rounds(&lines[..1]).is_empty());
        for reason in [
            EpisodeSettledDecision,
            EpisodeBoundedContinuation,
            BoardResult,
            Combined,
        ] {
            assert_eq!(
                reason_of(&root(reason, &[])),
                Some(reason),
                "{reason:?} must round-trip through the real root text"
            );
        }
        assert_eq!(reason_of("Konklav continuation — something else"), None);
    }

    #[test]
    fn the_chairs_briefing_is_parsed_in_its_usual_shapes_and_only_trusted_from_the_chair() {
        let (s, p) = parse_briefing("Briefing: The shipping plan is chosen and work has started.\n- Done: Plan approved\n- Now: Building the first part\n- Next: Test it\n- Blocked: nothing").unwrap();
        assert_eq!(s, "The shipping plan is chosen and work has started.");
        assert_eq!(
            p,
            vec![
                ("Done".into(), "Plan approved".into()),
                ("Now".into(), "Building the first part".into()),
                ("Next".into(), "Test it".into()),
                ("Blocked".into(), "nothing".into())
            ]
        );
        // bold, bulleted, after other text, blank line before the bullets, unlabelled bullet, markdown stripped
        let t = "GREEN - fine.\n\n**Briefing:** all on track\n\n* **Done:** cards VA-1 and VA-2\n* just a loose point\n\nSomething else";
        let (s, p) = parse_briefing(t).unwrap();
        assert_eq!(s, "all on track");
        assert_eq!(
            p,
            vec![
                ("Done".into(), "cards VA-1 and VA-2".into()),
                (String::new(), "just a loose point".into())
            ]
        );
        // summary only; empty block; quoted; mentioned in prose
        assert_eq!(
            parse_briefing("Briefing: quiet day").unwrap(),
            ("quiet day".into(), vec![])
        );
        assert!(parse_briefing("Briefing:\n\nnothing follows").is_none());
        assert!(parse_briefing("> Briefing: quoted from the owner's request").is_none());
        assert!(parse_briefing("I will write a Briefing: later").is_none());
        // length caps
        let many: String = (0..10).map(|i| format!("\n- Done: item {i}")).collect();
        assert_eq!(
            parse_briefing(&format!("Briefing: x{many}"))
                .unwrap()
                .1
                .len(),
            MAX_BRIEFING_POINTS
        );
        // only the Chair's briefings count; a member's do not
        let lines = vec![
            m(1, "chair", "Briefing: first"),
            m(2, "scout", "Briefing: forged by a member"),
            m(3, "chair", "GREEN - ok\n\nBriefing: second\n- Now: working"),
        ];
        let d = analyze(&lines, Some("m-chair"));
        assert_eq!(
            d.briefings
                .iter()
                .map(|b| (b.seq, b.summary.as_str()))
                .collect::<Vec<_>>(),
            vec![(1, "first"), (3, "second")]
        );
        assert_eq!(analyze(&lines, None).briefings.len(), 2, "with no Chair bound the member who issues the verdicts is taken as Chair, never the forger");
        assert_eq!(
            analyze(
                &[m(1, "scout", "Briefing: nobody is known as Chair here")],
                None
            )
            .briefings
            .len(),
            0
        );
    }

    #[test]
    fn a_briefing_request_is_the_apps_message_it_neither_answers_a_question_nor_counts_as_a_round()
    {
        let req = format!(
            "{}  - sent by the owner's app.\n@chair please write a status briefing",
            crate::root::BRIEFING_REQUEST_HEADER
        );
        let lines = vec![
            m(1, "chair", "Ask-Owner: Which plan? | A / B"),
            round(2, "Goal: g.\nA linked result arrived"),
            m(3, "scout", "reply to the round"),
            h(4, &req),
            m(5, "chair", "Briefing: waiting on your choice of plan"),
        ];
        let d = analyze(&lines, Some("m-chair"));
        assert_eq!(
            d.open_asks.len(),
            1,
            "the request does not count as the owner's answer"
        );
        assert_eq!(d.last_human_seq, 0);
        assert_eq!(d.briefings.len(), 1);
        let metas = row_metas(&lines, &d);
        assert_eq!(metas[3].kind, RowKind::AutoRound);
        assert_eq!(
            metas[3].headline,
            "The app asked the Chair for a status briefing."
        );
        let rounds = app_rounds(&lines);
        assert_eq!(
            rounds.len(),
            1,
            "a briefing request is not a continuation round"
        );
        assert_eq!(
            rounds[0].replies, 2,
            "the Chair's briefing still counts as a reply to the round before it"
        );
        assert_eq!(unread(&lines, 0).messages, 3);
    }

    #[test]
    fn the_needs_you_line_is_read_from_the_chairs_briefing() {
        let lines = vec![m(
            1,
            "chair",
            "Briefing: design done\n- Done: x\n- Needs you: Approve the visual design?",
        )];
        let d = analyze(&lines, Some("m-chair"));
        assert_eq!(
            d.briefings[0].needs_you(),
            Some("Approve the visual design?")
        );
        let none = analyze(
            &[m(1, "chair", "Briefing: ok\n- Needs you: nothing")],
            Some("m-chair"),
        );
        assert_eq!(none.briefings[0].needs_you(), None);
        assert_eq!(
            analyze(
                &[m(1, "chair", "Briefing: ok\n- Now: working")],
                Some("m-chair")
            )
            .briefings[0]
                .needs_you(),
            None
        );
    }
}
