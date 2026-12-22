//! Start-at-login via a user LaunchAgent. Installed ONLY by an explicit owner command
//! (`pp-app --install-autostart`); nothing in the app installs it on its own.
use std::path::{Path, PathBuf};

pub const LABEL: &str = "com.konklav.app";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `exe` is the absolute path of the binary to start (inside the .app bundle when bundled).
pub fn plist(exe: &Path, log_dir: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{exe}</string><string>--background</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><false/>
  <key>ProcessType</key><string>Interactive</string>
  <key>StandardOutPath</key><string>{log}/app.log</string>
  <key>StandardErrorPath</key><string>{log}/app.log</string>
</dict>
</plist>
"#,
        exe = esc(&exe.to_string_lossy()),
        log = esc(&log_dir.to_string_lossy()),
    )
}

pub fn agents_dir() -> PathBuf {
    std::env::var_os("PP_LAUNCH_AGENTS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/LaunchAgents")
        })
}

pub fn plist_path(dir: &Path) -> PathBuf {
    dir.join(format!("{LABEL}.plist"))
}

/// Writes the plist (does not call launchctl: it takes effect at next login, or the owner can `launchctl bootstrap`).
pub fn install(dir: &Path, exe: &Path, log_dir: &Path) -> Result<PathBuf, String> {
    if !exe.is_absolute() || !exe.exists() {
        return Err(format!(
            "executable path must be absolute and exist: {}",
            exe.display()
        ));
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(log_dir).map_err(|e| e.to_string())?;
    let p = plist_path(dir);
    std::fs::write(&p, plist(exe, log_dir)).map_err(|e| e.to_string())?;
    Ok(p)
}

pub fn remove(dir: &Path) -> Result<bool, String> {
    let p = plist_path(dir);
    match std::fs::remove_file(&p) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pp-auto-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn plist_is_well_formed_and_escapes_paths() {
        let p = plist(Path::new("/Apps/A&B <x>/pp-app"), Path::new("/logs"));
        assert!(p.contains("<string>/Apps/A&amp;B &lt;x&gt;/pp-app</string>"));
        assert!(
            p.contains("--background")
                && p.contains("<key>RunAtLoad</key><true/>")
                && p.contains("<key>KeepAlive</key><false/>")
        );
    }

    #[test]
    fn install_and_remove_roundtrip_in_a_throwaway_dir() {
        let d = tmp("rt");
        let exe = d.join("pp-app");
        std::fs::write(&exe, "x").unwrap();
        let p = install(&d.join("agents"), &exe, &d.join("logs")).unwrap();
        assert!(
            p.exists()
                && std::fs::read_to_string(&p)
                    .unwrap()
                    .contains(&exe.to_string_lossy().to_string())
        );
        assert!(remove(&d.join("agents")).unwrap());
        assert!(
            !remove(&d.join("agents")).unwrap(),
            "second remove is a no-op"
        );
    }

    #[test]
    fn relative_or_missing_exe_is_refused() {
        let d = tmp("bad");
        assert!(install(&d, Path::new("pp-app"), &d).is_err());
        assert!(install(&d, &d.join("nope"), &d).is_err());
    }
}
