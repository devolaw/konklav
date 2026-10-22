use rand::Rng;
use std::{net::TcpListener, path::{Path, PathBuf}, process::Stdio, sync::{Arc, Mutex}, time::Duration};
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
    child: Mutex<Option<Child>>,
    pub port: u16,
    token: String,
    /// Current child pid (changes on restart); shared with the signal handler.
    pid: Arc<Mutex<Option<u32>>>,
    pid_file: Option<PathBuf>,
    bin: String,
    profile: Option<String>,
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
        let s = Self {
            child: Mutex::new(None),
            port: free_port()?,
            token: mint_token(),
            pid: Arc::new(Mutex::new(None)),
            pid_file: pid_file.map(Path::to_path_buf),
            bin: hermes_bin.to_string(),
            profile: profile.map(str::to_string),
        };
        s.launch()?;
        s.wait_ready(Duration::from_secs(60)).await?;
        Ok(s)
    }

    /// Start a child on OUR port with OUR token (a restart keeps both, so every client/port that captured them stays valid).
    fn launch(&self) -> std::io::Result<()> {
        let mut cmd = Command::new(&self.bin);
        if let Some(p) = &self.profile {
            cmd.args(["--profile", p]);
        }
        cmd.args(["serve", "--host", "127.0.0.1", "--port", &self.port.to_string(), "--isolated", "--skip-build"])
            .env("HERMES_DASHBOARD_SESSION_TOKEN", &self.token)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let child = cmd.spawn()?;
        let pid = child.id();
        if let (Some(pf), Some(pid)) = (&self.pid_file, pid) {
            record_pid(pf, pid);
        }
        *self.pid.lock().unwrap() = pid;
        *self.child.lock().unwrap() = Some(child);
        Ok(())
    }

    pub fn child_pid(&self) -> Option<u32> {
        *self.pid.lock().unwrap()
    }

    /// `Some(description)` once the child has exited (also reaps a defunct one) or is missing; `None` while it runs.
    pub fn exited(&self) -> Option<String> {
        let mut g = self.child.lock().unwrap();
        match g.as_mut() {
            None => Some("no server process".into()),
            Some(c) => match c.try_wait() {
                Ok(Some(st)) => Some(format!("exited ({st})")),
                Ok(None) => None,
                Err(e) => Some(format!("unknown: {e}")),
            },
        }
    }

    /// Replace the child: make sure the old one is gone, start a new one on the same port/token, wait until it listens.
    pub async fn restart(&self) -> Result<(), ServerError> {
        if let Some(mut old) = self.child.lock().unwrap().take() {
            let _ = old.start_kill();
            let _ = old.try_wait();
        }
        *self.pid.lock().unwrap() = None;
        self.launch()?;
        self.wait_ready(Duration::from_secs(60)).await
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

    pub async fn shutdown(self) {
        let child = self.child.lock().unwrap().take();
        if let Some(mut c) = child {
            let _ = c.kill().await;
        }
        if let Some(pf) = &self.pid_file {
            let _ = std::fs::remove_file(pf);
        }
    }

    /// Synchronous best-effort stop (for exit paths that cannot await and never run destructors,
    /// e.g. statics + `process::exit`).
    pub fn kill_now(&self) {
        if let Some(pid) = *self.pid.lock().unwrap() {
            let _ = std::process::Command::new("kill").arg(pid.to_string()).status();
        }
        if let Some(pf) = &self.pid_file {
            let _ = std::fs::remove_file(pf);
        }
    }

    /// On SIGINT/SIGTERM kill the child, clear the pid file, then exit. `kill_on_drop` alone does
    /// not run when the app is signalled.
    pub fn install_signal_cleanup(&self) {
        let (pid_cell, pf) = (self.pid.clone(), self.pid_file.clone());
        tokio::spawn(async move {
            use tokio::signal::unix::{signal, SignalKind};
            let (Ok(mut t), Ok(mut i)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else { return };
            tokio::select! { _ = t.recv() => {}, _ = i.recv() => {} }
            let pid = *pid_cell.lock().unwrap();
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
