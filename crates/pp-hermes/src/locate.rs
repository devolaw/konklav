//! Find the `hermes` executable. A GUI app launched from Finder/launchd does NOT inherit the shell
//! PATH, so `Command::new("hermes")` fails there; search explicitly.
use std::path::{Path, PathBuf};

fn is_exec(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Order: explicit override (env) → owner config → PATH → well-known install locations.
/// All inputs are injected so the search is testable.
pub fn resolve_hermes_bin(
    env_override: Option<&str>,
    configured: Option<&str>,
    path_var: Option<&str>,
    home: Option<&Path>,
) -> Result<PathBuf, String> {
    let mut tried: Vec<PathBuf> = vec![];
    let mut cands: Vec<PathBuf> = vec![];
    for x in [env_override, configured]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
    {
        cands.push(PathBuf::from(x));
    }
    if let Some(pv) = path_var {
        cands.extend(std::env::split_paths(pv).map(|d| d.join("hermes")));
    }
    if let Some(h) = home {
        cands.push(h.join(".local/bin/hermes"));
        cands.push(h.join(".hermes/hermes-agent/.hermes/bin/hermes"));
    }
    cands.push("/opt/homebrew/bin/hermes".into());
    cands.push("/usr/local/bin/hermes".into());
    for c in cands {
        if is_exec(&c) {
            return Ok(c);
        }
        tried.push(c);
    }
    Err(format!(
        "could not find the `hermes` executable. Set PP_HERMES_BIN or \"hermes_bin\" in config.json. Looked in: {}",
        tried.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
    ))
}

pub fn resolve_from_env(configured: Option<&str>) -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    resolve_hermes_bin(
        std::env::var("PP_HERMES_BIN").ok().as_deref(),
        configured,
        std::env::var("PATH").ok().as_deref(),
        home.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fake(dir: &Path, rel: &str, exec: bool) -> PathBuf {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(
            &p,
            std::fs::Permissions::from_mode(if exec { 0o755 } else { 0o644 }),
        )
        .unwrap();
        p
    }

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pp-loc-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finder_like_environment_finds_the_home_install() {
        let h = tmp("home");
        let want = fake(&h, ".local/bin/hermes", true);
        // PATH contains neither; exactly the launchd/Finder situation
        assert_eq!(
            resolve_hermes_bin(None, None, Some("/usr/bin:/bin"), Some(&h)).unwrap(),
            want
        );
    }

    #[test]
    fn override_beats_config_beats_path() {
        let d = tmp("order");
        let a = fake(&d, "a/hermes", true);
        let b = fake(&d, "b/hermes", true);
        let c = fake(&d, "c/hermes", true);
        let path = format!("{}", d.join("c").display());
        assert_eq!(
            resolve_hermes_bin(
                Some(a.to_str().unwrap()),
                Some(b.to_str().unwrap()),
                Some(&path),
                None
            )
            .unwrap(),
            a
        );
        assert_eq!(
            resolve_hermes_bin(None, Some(b.to_str().unwrap()), Some(&path), None).unwrap(),
            b
        );
        assert_eq!(
            resolve_hermes_bin(None, None, Some(&path), None).unwrap(),
            c
        );
    }

    #[test]
    fn non_executable_files_are_skipped_and_failure_lists_what_was_tried() {
        let d = tmp("noexec");
        let bad = fake(&d, "bin/hermes", false);
        let path = d.join("bin").display().to_string();
        let e = resolve_hermes_bin(Some(bad.to_str().unwrap()), None, Some(&path), Some(&d))
            .unwrap_err();
        assert!(
            e.contains("PP_HERMES_BIN") && e.contains(bad.to_str().unwrap()),
            "{e}"
        );
    }
}
