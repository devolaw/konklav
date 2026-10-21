//! New-room / import form: pure state + reducer + validation (no UI, no I/O) so every rule is unit-tested.
//! Import = the same form, prefilled from a Desktop group. History is never copied.
use pp_contracts::MirrorRoom;
use pp_hermes::groups::{ProfileInfo, RoomMemberSpec};

pub const MAX_NAME: usize = 200;
pub const MAX_MEMBERS: usize = 128;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MemberRow {
    pub profile: String,
    pub handle: String,
    pub display: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    New,
    /// Prefilled from this Desktop group (display name only; the group itself is never touched).
    Import(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoomForm {
    pub source: Source,
    pub name: String,
    pub members: Vec<MemberRow>,
    pub allow_sends: bool,
    pub profiles: Vec<ProfileInfo>,
    pub notes: Vec<String>,
    pub error: Option<String>,
    pub busy: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FormEvent {
    Name(String),
    Profile(usize, String),
    Handle(usize, String),
    Display(usize, String),
    Add,
    Remove(usize),
    Allow(bool),
}

/// Hermes identifiers: `^[A-Za-z0-9][A-Za-z0-9._:-]*$`. We emit lowercase `[a-z0-9._-]`.
pub fn sanitize_handle(s: &str) -> String {
    let mut out: String = s
        .trim()
        .trim_start_matches('@')
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' { c.to_ascii_lowercase() } else { '-' })
        .collect();
    while out.starts_with(['.', '_', '-']) {
        out.remove(0);
    }
    out.truncate(48);
    out
}

pub fn valid_handle(h: &str) -> bool {
    let mut c = h.chars();
    c.next().is_some_and(|f| f.is_ascii_alphanumeric())
        && h.len() <= 128
        && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

pub fn room_slug(name: &str) -> String {
    let s = sanitize_handle(name);
    let s: String = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "room".into() } else { s.chars().take(40).collect() }
}

impl RoomForm {
    pub fn blank(profiles: Vec<ProfileInfo>) -> Self {
        Self { source: Source::New, name: String::new(), members: vec![], allow_sends: false, profiles, notes: vec![], error: None, busy: false }
    }

    /// Prefill from a Desktop group. Members whose profile is unknown locally get an empty profile + a note.
    pub fn from_mirror(group_name: &str, room: &MirrorRoom, profiles: Vec<ProfileInfo>) -> Self {
        let known = |p: &str| profiles.iter().any(|x| x.name == p);
        let mut notes = vec![
            "Chat history is not copied: the new room starts empty. The Desktop group is left unchanged.".to_string(),
            "The Desktop keeps running its own rounds for the original group; this hosted room is a separate room.".to_string(),
        ];
        let mut members: Vec<MemberRow> = vec![];
        for (i, m) in room.members.iter().enumerate() {
            let label = m.name.clone().or_else(|| m.handle.clone()).unwrap_or_else(|| "unnamed".into());
            let remote = m.connection_kind.as_deref().is_some_and(|k| k != "local");
            // Desktop members usually carry no `profile`; for local members the handle/name IS the profile name.
            let profile = if remote {
                String::new()
            } else {
                [m.profile.as_deref(), m.handle.as_deref(), m.name.as_deref()]
                    .into_iter()
                    .flatten()
                    .find(|c| known(c))
                    .map(str::to_string)
                    .unwrap_or_default()
            };
            if remote {
                notes.push(format!("Member {} ({label}) runs on another device and cannot join a local hosted room — remove it or pick a local profile.", i + 1));
            } else if profile.is_empty() {
                notes.push(format!("Member {} ({label}): no matching local profile — choose one.", i + 1));
            }
            let handle = m.handle.as_deref().map(sanitize_handle).filter(|h| !h.is_empty()).unwrap_or_else(|| sanitize_handle(&profile));
            members.push(MemberRow { profile, handle, display: m.name.clone().unwrap_or_default() });
        }
        Self { source: Source::Import(group_name.to_string()), name: group_name.to_string(), members, allow_sends: false, profiles, notes, error: None, busy: false }
    }

    pub fn apply(&mut self, ev: &FormEvent) {
        self.error = None;
        match ev {
            FormEvent::Name(n) => self.name = n.clone(),
            FormEvent::Profile(i, p) => {
                if let Some(m) = self.members.get_mut(*i) {
                    // keep handle/display in step with the profile until the user edits them
                    if m.handle.is_empty() || m.handle == sanitize_handle(&m.profile) {
                        m.handle = sanitize_handle(p);
                    }
                    if m.display.is_empty() {
                        m.display = self.profiles.iter().find(|x| &x.name == p).map(|x| x.display_name.clone()).filter(|d| !d.is_empty()).unwrap_or_default();
                    }
                    m.profile = p.clone();
                }
            }
            FormEvent::Handle(i, h) => {
                if let Some(m) = self.members.get_mut(*i) {
                    m.handle = h.clone();
                }
            }
            FormEvent::Display(i, d) => {
                if let Some(m) = self.members.get_mut(*i) {
                    m.display = d.clone();
                }
            }
            FormEvent::Add => {
                if self.members.len() < MAX_MEMBERS {
                    self.members.push(MemberRow::default());
                }
            }
            FormEvent::Remove(i) => {
                if *i < self.members.len() {
                    self.members.remove(*i);
                }
            }
            FormEvent::Allow(a) => self.allow_sends = *a,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub room_id: String,
    pub name: String,
    pub members: Vec<RoomMemberSpec>,
    pub allow_sends: bool,
}

/// Validate everything the gateway would reject, with messages a person can act on. `suffix` makes the room id unique.
pub fn plan(f: &RoomForm, suffix: &str) -> Result<Plan, Vec<String>> {
    let mut errs: Vec<String> = vec![];
    let name = f.name.trim();
    if name.is_empty() {
        errs.push("Give the room a name.".into());
    }
    if name.chars().count() > MAX_NAME {
        errs.push(format!("The room name is longer than {MAX_NAME} characters."));
    }
    if f.members.is_empty() {
        errs.push("Add at least one member.".into());
    }
    let mut specs = vec![];
    let mut seen: Vec<String> = vec![];
    for (i, m) in f.members.iter().enumerate() {
        let n = i + 1;
        let handle = m.handle.trim().to_string();
        if !f.profiles.iter().any(|p| p.name == m.profile) {
            errs.push(format!("Member {n}: pick a profile."));
        }
        if handle.is_empty() {
            errs.push(format!("Member {n}: enter a handle."));
        } else if !valid_handle(&handle) {
            errs.push(format!("Member {n}: the handle must start with a letter or digit and use only letters, digits, . _ : -"));
        } else if seen.contains(&handle.to_ascii_lowercase()) {
            errs.push(format!("Member {n}: the handle '{handle}' is already used by another member."));
        }
        if m.display.trim().chars().count() > MAX_NAME {
            errs.push(format!("Member {n}: the display name is too long."));
        }
        seen.push(handle.to_ascii_lowercase());
        specs.push(RoomMemberSpec { member_id: format!("m-{handle}"), profile: m.profile.clone(), handle: handle.clone(), display_name: m.display.trim().to_string() });
    }
    if !errs.is_empty() {
        return Err(errs);
    }
    let suffix: String = suffix.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
    Ok(Plan { room_id: format!("pp-{}-{}", room_slug(name), suffix), name: name.to_string(), members: specs, allow_sends: f.allow_sends })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pp_contracts::MirrorMember;

    fn profiles() -> Vec<ProfileInfo> {
        ["forge", "scout", "scribe"].iter().map(|n| ProfileInfo { name: n.to_string(), display_name: n.to_uppercase(), model: "m".into() }).collect()
    }

    fn filled() -> RoomForm {
        let mut f = RoomForm::blank(profiles());
        f.apply(&FormEvent::Name("  My Council  ".into()));
        f.apply(&FormEvent::Add);
        f.apply(&FormEvent::Add);
        f.apply(&FormEvent::Profile(0, "forge".into()));
        f.apply(&FormEvent::Profile(1, "scout".into()));
        f
    }

    #[test]
    fn picking_a_profile_fills_handle_and_display_until_edited() {
        let f = filled();
        assert_eq!((f.members[0].handle.as_str(), f.members[0].display.as_str()), ("forge", "FORGE"));
        let mut f = f;
        f.apply(&FormEvent::Handle(0, "chair".into()));
        f.apply(&FormEvent::Profile(0, "scribe".into()));
        assert_eq!(f.members[0].handle, "chair", "an edited handle is kept");
    }

    #[test]
    fn a_complete_form_plans_a_valid_unique_room() {
        let p = plan(&filled(), "ab12cd34ef").unwrap();
        assert_eq!(p.name, "My Council");
        assert_eq!(p.room_id, "pp-my-council-ab12cd34");
        assert_eq!(p.members.iter().map(|m| (m.member_id.as_str(), m.profile.as_str(), m.handle.as_str())).collect::<Vec<_>>(), vec![("m-forge", "forge", "forge"), ("m-scout", "scout", "scout")]);
        assert!(!p.allow_sends, "sending is off unless the owner ticks the box");
    }

    #[test]
    fn every_gateway_rule_is_caught_before_the_call() {
        let mut f = RoomForm::blank(profiles());
        let e = plan(&f, "x").unwrap_err();
        assert!(e.iter().any(|m| m.contains("name")) && e.iter().any(|m| m.contains("at least one member")));
        f.apply(&FormEvent::Name("n".into()));
        f.apply(&FormEvent::Add);
        f.apply(&FormEvent::Add);
        f.apply(&FormEvent::Profile(0, "forge".into()));
        f.apply(&FormEvent::Handle(1, "forge".into()));
        f.apply(&FormEvent::Profile(1, "nope".into()));
        f.apply(&FormEvent::Handle(1, "forge".into()));
        let e = plan(&f, "x").unwrap_err();
        assert!(e.iter().any(|m| m.contains("Member 2") && m.contains("profile")), "{e:?}");
        assert!(e.iter().any(|m| m.contains("already used")), "{e:?}");
        f.apply(&FormEvent::Handle(0, "-bad handle!".into()));
        assert!(plan(&f, "x").unwrap_err().iter().any(|m| m.contains("Member 1") && m.contains("handle")));
        f.apply(&FormEvent::Name("x".repeat(201)));
        assert!(plan(&f, "x").unwrap_err().iter().any(|m| m.contains("longer than 200")));
    }

    #[test]
    fn handles_are_sanitised_to_the_gateway_identifier_shape() {
        assert_eq!(sanitize_handle("@Chair Person!"), "chair-person-");
        assert_eq!(sanitize_handle("  --x"), "x");
        assert!(valid_handle("scout") && valid_handle("a.b_c-d:e") && !valid_handle("") && !valid_handle("-a") && !valid_handle("a b"));
        assert_eq!(room_slug("  ¡Hola!  Mundo "), "hola-mundo");
        assert_eq!(room_slug("???"), "room");
    }

    #[test]
    fn import_prefills_from_the_desktop_group_and_flags_unusable_members_instead_of_guessing() {
        let room = MirrorRoom {
            name: Some("Absolute Dev".into()),
            room_id: None,
            members: vec![
                MirrorMember { name: Some("Forge".into()), profile: Some("forge".into()), handle: Some("@forge".into()), connection_kind: Some("local".into()) },
                MirrorMember { name: Some("Ghost".into()), profile: Some("deleted-profile".into()), handle: Some("ghost".into()), connection_kind: Some("local".into()) },
                MirrorMember { name: None, profile: None, handle: None, connection_kind: None },
                MirrorMember { name: Some("Far".into()), profile: None, handle: Some("scout".into()), connection_kind: Some("peer".into()) },
            ],
            log: vec![],
            omitted: Some(5),
        };
        let f = RoomForm::from_mirror("Absolute Dev", &room, profiles());
        assert_eq!(f.name, "Absolute Dev");
        assert_eq!(f.members[0], MemberRow { profile: "forge".into(), handle: "forge".into(), display: "Forge".into() });
        assert_eq!(f.members[1].profile, "", "unknown profile is not silently replaced");
        assert!(f.notes.iter().any(|n| n.contains("history is not copied") || n.contains("Chat history is not copied")));
        assert!(f.notes.iter().filter(|n| n.contains("no matching local profile")).count() == 2, "ghost + unnamed: {:?}", f.notes);
        assert_eq!(f.members[3].profile, "", "a remote member never silently becomes a local one");
        assert!(f.notes.iter().any(|n| n.contains("runs on another device")));
        assert!(plan(&f, "x").is_err(), "cannot create until the unusable members are fixed");
        assert!(!f.allow_sends);
    }

    #[test]
    fn real_desktop_members_have_no_profile_field_so_the_handle_or_name_is_matched_to_a_local_profile() {
        let m = |h: &str| MirrorMember { name: Some(h.into()), profile: None, handle: Some(h.into()), connection_kind: Some("local".into()) };
        let room = MirrorRoom { name: Some("Real".into()), room_id: None, members: vec![m("forge"), m("scout"), m("scribe")], log: vec![], omitted: None };
        let f = RoomForm::from_mirror("Real", &room, profiles());
        assert_eq!(f.members.iter().map(|x| x.profile.as_str()).collect::<Vec<_>>(), vec!["forge", "scout", "scribe"]);
        assert!(plan(&f, "x").is_ok(), "an all-local group imports without any manual fixing");
    }

    #[test]
    fn remove_and_add_are_bounded() {
        let mut f = filled();
        f.apply(&FormEvent::Remove(0));
        f.apply(&FormEvent::Remove(9));
        assert_eq!(f.members.len(), 1);
        for _ in 0..200 {
            f.apply(&FormEvent::Add);
        }
        assert_eq!(f.members.len(), MAX_MEMBERS);
    }
}
