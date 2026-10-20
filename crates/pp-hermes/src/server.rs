use rand::Rng;
use std::{net::TcpListener, process::Stdio, time::Duration};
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
    pub async fn spawn(hermes_bin: &str, profile: Option<&str>) -> Result<Self, ServerError> {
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
        let s = Self { child, port, token };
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

    pub fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}/api/ws?token={}", self.port, self.token)
    }

    pub async fn shutdown(mut self) {
        let _ = self.child.kill().await;
    }
}
