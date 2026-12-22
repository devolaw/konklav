use rand::Rng;
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::process::{Child, Command};

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("spawn failed: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("hermes serve did not become ready within {0:?}")]
    NotReady(Duration),
}

/// How long a start waits for Hermes' gateway runtime to serve room calls after the port opens (see `wait_ready`).
const GATEWAY_GRACE: Duration = Duration::from_secs(90);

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
    /// Set the moment the app starts shutting the server down: nothing may start a replacement after that.
    stopping: Arc<AtomicBool>,
    /// The SIGTERM/SIGINT handler is installed once.
    signals: AtomicBool,
}

fn lstart(pid: u32) -> Option<String> {
    let o = std::process::Command::new("ps")
        .args(["-o", "lstart=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Send `sig` to `pid` with the kill(2) syscall itself. Spawning `kill`/`ps` needs a fork, which fails on a machine under heavy load
/// (load average > 100 was seen): a failed fork used to read as "already gone", skipped the SIGKILL and leaked the server.
fn send_signal(pid: u32, sig: i32) -> Result<(), i32> {
    let Ok(p) = i32::try_from(pid) else {
        return Err(libc::ESRCH);
    };
    if p <= 1 {
        return Err(libc::EPERM); // never signal init or a process group
    }
    // SAFETY: kill(2) takes plain integers and has no memory effects.
    if unsafe { libc::kill(p, sig) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::EPERM))
    }
}

/// Is `pid` a live process (a defunct zombie does not count)? When it cannot be determined the answer is "alive": the caller then
/// escalates, which is safe, whereas assuming "gone" leaks a server.
pub fn process_alive(pid: u32) -> bool {
    match send_signal(pid, 0) {
        Err(e) if e == libc::ESRCH => return false,
        Err(_) | Ok(()) => {}
    }
    match std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
    {
        Ok(o) => {
            let s = String::from_utf8_lossy(&o.stdout);
            let st = s.trim();
            // an empty answer is only trusted when ps itself succeeded
            if st.is_empty() {
                !o.status.success()
            } else {
                !st.starts_with('Z')
            }
        }
        Err(_) => true,
    }
}

/// Ask `pid` to stop (SIGTERM), wait up to `grace`, then force it (SIGKILL). Returns true once it is gone.
/// A server that ignores SIGTERM used to survive the app and keep working on the shared room database.
pub fn terminate(pid: u32, grace: Duration) -> bool {
    let _ = send_signal(pid, libc::SIGTERM);
    let deadline = std::time::Instant::now() + grace;
    while std::time::Instant::now() < deadline {
        if !process_alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = send_signal(pid, libc::SIGKILL);
    std::thread::sleep(Duration::from_millis(300));
    !process_alive(pid)
}

const STOP_GRACE: Duration = Duration::from_secs(3);

/// Remember the child so a crashed/killed app can reap it next start.
pub fn record_pid(pid_file: &Path, pid: u32) {
    // `ps` needs a fork, which can fail for a moment on an overloaded machine: without the record a SIGKILLed app leaves a server nobody can reap
    let mut ls = None;
    for _ in 0..10 {
        ls = lstart(pid);
        if ls.is_some() || !process_alive(pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if let Some(ls) = ls {
        if let Some(parent) = pid_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(pid_file, format!("{pid}\n{ls}\n"));
    }
}

/// Kill a leftover server from a previous run, ONLY if pid and process start time both still match
/// (never kills a recycled pid). Returns true if something was killed.
pub fn reap_stale(pid_file: &Path) -> bool {
    let Ok(txt) = std::fs::read_to_string(pid_file) else {
        return false;
    };
    let mut it = txt.lines();
    let (Some(pid), Some(ls)) = (it.next().and_then(|p| p.parse::<u32>().ok()), it.next()) else {
        let _ = std::fs::remove_file(pid_file);
        return false;
    };
    let killed = lstart(pid).as_deref() == Some(ls) && terminate(pid, STOP_GRACE);
    let _ = std::fs::remove_file(pid_file);
    killed
}

fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

fn mint_token() -> String {
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut r = rand::rng();
    (0..43)
        .map(|_| A[r.random_range(0..A.len())] as char)
        .collect()
}

impl HermesServer {
    /// `hermes_bin` e.g. "hermes"; `profile` optional.
    pub async fn spawn(
        hermes_bin: &str,
        profile: Option<&str>,
        pid_file: Option<&Path>,
    ) -> Result<Self, ServerError> {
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
            stopping: Arc::new(AtomicBool::new(false)),
            signals: AtomicBool::new(false),
        };
        s.launch()?;
        // from here on a SIGTERM must stop the child: waiting for readiness can take a long time on a loaded machine
        s.install_signal_cleanup();
        s.wait_ready(Duration::from_secs(60)).await?;
        Ok(s)
    }

    /// Start a child on OUR port with OUR token (a restart keeps both, so every client/port that captured them stays valid).
    pub fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    fn launch(&self) -> std::io::Result<()> {
        if self.is_stopping() {
            return Err(std::io::Error::other("server is shutting down"));
        }
        let mut cmd = Command::new(&self.bin);
        if let Some(p) = &self.profile {
            cmd.args(["--profile", p]);
        }
        cmd.args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &self.port.to_string(),
            "--isolated",
            "--skip-build",
        ])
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
        // shutdown began while we were spawning: do not leave this one behind
        if self.is_stopping() {
            if let Some(pid) = pid {
                terminate(pid, STOP_GRACE);
            }
            return Err(std::io::Error::other("server is shutting down"));
        }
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

    /// Ready = the room calls answer, not just "the port is open". Hermes accepts the socket before its gateway runtime is up
    /// and closes it (4513 gateway_unavailable) until then, so a first `groups.list` used to fail with `Closed` on a cold start.
    /// The port must open within `total` (else `NotReady`). Waiting for the room calls is best effort, bounded by
    /// `GATEWAY_GRACE`: a gateway slower than that (a busy machine, a first start) is NOT a failed start; the supervisor
    /// reconnects once it serves, exactly as before this wait existed.
    async fn wait_ready(&self, total: Duration) -> Result<(), ServerError> {
        let deadline = tokio::time::Instant::now() + total;
        loop {
            if tokio::net::TcpStream::connect(("127.0.0.1", self.port))
                .await
                .is_ok()
            {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(ServerError::NotReady(total));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let grace = tokio::time::Instant::now() + GATEWAY_GRACE;
        while !self.room_calls_answer().await && tokio::time::Instant::now() < grace {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Ok(())
    }

    /// One cheap `groups.list` on a throwaway connection. An error REPLY still proves the gateway is serving.
    async fn room_calls_answer(&self) -> bool {
        use crate::rpc::{RpcClient, RpcError};
        let Ok(probe) = RpcClient::connect(&self.ws_url()).await else {
            return false;
        };
        matches!(
            probe
                .call(
                    "groups.list",
                    serde_json::json!({"limit": 1, "offset": 0}),
                    Duration::from_secs(5)
                )
                .await,
            Ok(_) | Err(RpcError::Remote { .. })
        )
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
        self.stopping.store(true, Ordering::SeqCst);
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
        self.stopping.store(true, Ordering::SeqCst);
        let pid = *self.pid.lock().unwrap();
        // keep the pid file when the server could not be stopped, so the next start can still find and reap it
        let gone = pid.is_none_or(|pid| terminate(pid, STOP_GRACE));
        if let (true, Some(pf)) = (gone, &self.pid_file) {
            let _ = std::fs::remove_file(pf);
        }
    }

    /// On SIGINT/SIGTERM kill the child, clear the pid file, then exit. `kill_on_drop` alone does
    /// not run when the app is signalled.
    pub fn install_signal_cleanup(&self) {
        if self.signals.swap(true, Ordering::SeqCst) {
            return;
        }
        let (pid_cell, pf, stopping) = (
            self.pid.clone(),
            self.pid_file.clone(),
            self.stopping.clone(),
        );
        tokio::spawn(async move {
            use tokio::signal::unix::{signal, SignalKind};
            let (Ok(mut t), Ok(mut i)) = (
                signal(SignalKind::terminate()),
                signal(SignalKind::interrupt()),
            ) else {
                return;
            };
            tokio::select! { _ = t.recv() => {}, _ = i.recv() => {} }
            stopping.store(true, Ordering::SeqCst);
            let pid = *pid_cell.lock().unwrap();
            let gone = pid.is_none_or(|pid| terminate(pid, STOP_GRACE));
            if let (true, Some(pf)) = (gone, pf) {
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
        let mut c = std::process::Command::new("sleep")
            .arg("300")
            .spawn()
            .unwrap();
        let pf = std::env::temp_dir().join(format!("pp-reap-{}.pid", c.id()));
        record_pid(&pf, c.id());
        assert!(reap_stale(&pf));
        assert!(!pf.exists());
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(c.try_wait().unwrap().is_some(), "child should have exited");
    }

    #[test]
    fn reap_ignores_recycled_pid() {
        let mut c = std::process::Command::new("sleep")
            .arg("300")
            .spawn()
            .unwrap();
        let pf = std::env::temp_dir().join(format!("pp-recycle-{}.pid", c.id()));
        std::fs::write(&pf, format!("{}\nMon Jan  1 00:00:00 1990\n", c.id())).unwrap();
        assert!(!reap_stale(&pf));
        assert!(
            c.try_wait().unwrap().is_none(),
            "unrelated process must survive"
        );
        let _ = c.kill();
    }

    #[test]
    fn terminate_force_kills_a_process_that_ignores_sigterm_and_a_polite_one_stops_fast() {
        let mut stubborn = std::process::Command::new("sh")
            .args(["-c", "trap '' TERM; while :; do sleep 1; done"])
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let pid = stubborn.id();
        assert!(process_alive(pid));
        let t = std::time::Instant::now();
        assert!(
            terminate(pid, Duration::from_millis(800)),
            "SIGKILL must follow when SIGTERM is ignored"
        );
        assert!(t.elapsed() < Duration::from_secs(4));
        let _ = stubborn.wait();
        assert!(!process_alive(pid));
        let mut polite = std::process::Command::new("sleep")
            .arg("300")
            .spawn()
            .unwrap();
        let t = std::time::Instant::now();
        assert!(terminate(polite.id(), Duration::from_secs(3)));
        assert!(t.elapsed() < Duration::from_secs(2), "no needless waiting");
        let _ = polite.wait();
        assert!(!process_alive(u32::MAX - 5), "an unknown pid is not alive");
    }

    #[test]
    fn reap_stale_also_removes_a_server_that_ignores_sigterm() {
        let mut c = std::process::Command::new("sh")
            .args(["-c", "trap '' TERM; while :; do sleep 1; done"])
            .spawn()
            .unwrap();
        let pid = c.id();
        std::thread::sleep(Duration::from_millis(300));
        let pf = std::env::temp_dir().join(format!("pp-reap-stubborn-{pid}.pid"));
        record_pid(&pf, pid);
        assert!(reap_stale(&pf));
        assert!(
            !process_alive(pid) || {
                std::thread::sleep(Duration::from_millis(500));
                !process_alive(pid)
            }
        );
        assert!(!pf.exists());
        let _ = c.wait();
    }
}
