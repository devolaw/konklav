use rand::Rng;
use std::{net::TcpListener, path::{Path, PathBuf}, process::Stdio, time::Duration};
use tokio::process::{Child, Command};

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("spawn failed: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("hermes serve did not become ready within {0:?}")]
    NotReady(Duration),
}

/// An app-owned `hermes serve` with a token we minted (never the Desktop's).
pub struct HermesServer {
    child: Child,
    pub port: u16,
    token: String,
    pid: Option<u32>,
    pid_file: Option<PathBuf>,
}

fn lstart(pid: u32) -> Option<String> {
    let o = std::process::Command::new("ps").args(["-o", "lstart=", "-p", &pid.to_string()]).output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Remember the child so a crashed/killed app can reap it next start.
pub fn record_pid(pid_file: &Path, pid: u32) {
    if let Some(ls) = lstart(pid) {
        if let Some(parent) = pid_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(pid_file, format!("{pid}\n{ls}\n"));
    }
}

/// Kill a leftover server from a previous run, ONLY if pid and process start time both still match
/// (never kills a recycled pid). Returns true if something was killed.
pub fn reap_stale(pid_file: &Path) -> bool {
    let Ok(txt) = std::fs::read_to_string(pid_file) else { return false };
    let mut it = txt.lines();
    let (Some(pid), Some(ls)) = (it.next().and_then(|p| p.parse::<u32>().ok()), it.next()) else {
        let _ = std::fs::remove_file(pid_file);
        return false;
    };
    let killed = lstart(pid).as_deref() == Some(ls)
        && std::process::Command::new("kill").arg(pid.to_string()).status().map(|s| s.success()).unwrap_or(false);
    let _ = std::fs::remove_file(pid_file);
    killed
}

fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

fn mint_token() -> String {
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut r = rand::rng();
    (0..43).map(|_| A[r.random_range(0..A.len())] as char).collect()
}

impl HermesServer {
    /// `hermes_bin` e.g. "hermes"; `profile` optional.
    pub async fn spawn(hermes_bin: &str, profile: Option<&str>, pid_file: Option<&Path>) -> Result<Self, ServerError> {
        if let Some(pf) = pid_file {
            reap_stale(pf);
        }
        let port = free_port()?;
        let token = mint_token();
        let mut cmd = Command::new(hermes_bin);
        if let Some(p) = profile {
            cmd.args(["--profile", p]);
        }
        cmd.args(["serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--isolated", "--skip-build"])
            .env("HERMES_DASHBOARD_SESSION_TOKEN", &token)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let child = cmd.spawn()?;
        let pid = child.id();
        if let (Some(pf), Some(pid)) = (pid_file, pid) {
            record_pid(pf, pid);
        }
        let s = Self { child, port, token, pid, pid_file: pid_file.map(Path::to_path_buf) };
        s.wait_ready(Duration::from_secs(60)).await?;
        Ok(s)
    }

    async fn wait_ready(&self, total: Duration) -> Result<(), ServerError> {
        let deadline = tokio::time::Instant::now() + total;
        while tokio::time::Instant::now() < deadline {
            if tokio::net::TcpStream::connect(("127.0.0.1", self.port)).await.is_ok() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Err(ServerError::NotReady(total))
    }

    /// Base URL for HTTP routes of the app-owned server (loopback only).
    pub fn http_base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The session token we minted for this server (never the Desktop's).
    pub fn session_token(&self) -> &str {
        &self.token
    }

    pub fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}/api/ws?token={}", self.port, self.token)
    }

    pub async fn shutdown(mut self) {
        let _ = self.child.kill().await;
        if let Some(pf) = &self.pid_file {
            let _ = std::fs::remove_file(pf);
        }
    }

    /// Synchronous best-effort stop (for exit paths that cannot await and never run destructors,
    /// e.g. statics + `process::exit`).
    pub fn kill_now(&self) {
        if let Some(pid) = self.pid {
            let _ = std::process::Command::new("kill").arg(pid.to_string()).status();
        }
        if let Some(pf) = &self.pid_file {
            let _ = std::fs::remove_file(pf);
        }
    }

    /// On SIGINT/SIGTERM kill the child, clear the pid file, then exit. `kill_on_drop` alone does
    /// not run when the app is signalled.
    pub fn install_signal_cleanup(&self) {
        let (pid, pf) = (self.pid, self.pid_file.clone());
        tokio::spawn(async move {
            use tokio::signal::unix::{signal, SignalKind};
            let (Ok(mut t), Ok(mut i)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else { return };
            tokio::select! { _ = t.recv() => {}, _ = i.recv() => {} }
            if let Some(pid) = pid {
                let _ = std::process::Command::new("kill").arg(pid.to_string()).status();
            }
            if let Some(pf) = pf {
                let _ = std::fs::remove_file(pf);
            }
            std::process::exit(143);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reap_kills_matching_process_and_clears_file() {
        let mut c = std::process::Command::new("sleep").arg("300").spawn().unwrap();
        let pf = std::env::temp_dir().join(format!("pp-reap-{}.pid", c.id()));
        record_pid(&pf, c.id());
        assert!(reap_stale(&pf));
        assert!(!pf.exists());
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(c.try_wait().unwrap().is_some(), "child should have exited");
    }

    #[test]
    fn reap_ignores_recycled_pid() {
        let mut c = std::process::Command::new("sleep").arg("300").spawn().unwrap();
        let pf = std::env::temp_dir().join(format!("pp-recycle-{}.pid", c.id()));
        std::fs::write(&pf, format!("{}\nMon Jan  1 00:00:00 1990\n", c.id())).unwrap();
        assert!(!reap_stale(&pf));
        assert!(c.try_wait().unwrap().is_none(), "unrelated process must survive");
        let _ = c.kill();
    }
}
