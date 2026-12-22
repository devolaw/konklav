//! Read-only Kanban board port over `hermes serve`'s own dashboard plugin routes
//! (`/api/plugins/kanban/...`), authenticated with the session token we minted.
//! - tail: WebSocket `/events?since=<id>&board=<slug>` replays `task_events` after `since`
//! - task: `GET /tasks/{id}?board=<slug>`
//!
//! Nothing here writes to the board.
use futures_util::StreamExt;
use pp_contracts::{BoardEventRow, BoardTaskRow};
use pp_core::ports::{BoardPort, PortError};
use serde_json::Value;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

/// First frame is produced within ~0.3 s when events exist; later frames every 0.3 s.
const FIRST_FRAME: Duration = Duration::from_millis(1200);
const NEXT_FRAME: Duration = Duration::from_millis(900);
const HTTP_T: Duration = Duration::from_secs(45);

#[derive(Clone)]
pub struct KanbanBoardPort {
    http_base: String,
    ws_base: String,
    token: String,
    /// Selected board slug; `None` => port is "not configured" (runner behaves as if there were no board).
    board: Arc<RwLock<Option<String>>>,
    http: reqwest::Client,
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

impl KanbanBoardPort {
    /// `http_base` like `http://127.0.0.1:PORT`.
    pub fn new(http_base: &str, token: &str, board: Option<String>) -> Self {
        Self {
            http_base: http_base.trim_end_matches('/').into(),
            ws_base: http_base
                .trim_end_matches('/')
                .replacen("http://", "ws://", 1),
            token: token.into(),
            board: Arc::new(RwLock::new(board.filter(|b| !b.is_empty()))),
            http: reqwest::Client::builder()
                .timeout(HTTP_T)
                .build()
                .expect("http client"),
        }
    }

    pub fn set_board(&self, slug: Option<String>) {
        *self.board.write().unwrap() = slug.filter(|b| !b.is_empty());
    }

    pub fn board(&self) -> Option<String> {
        self.board.read().unwrap().clone()
    }

    fn need_board(&self) -> Result<String, PortError> {
        self.board()
            .ok_or_else(|| PortError("no board selected".into()))
    }

    /// Boards known to this Hermes (for the picker). Does not require a selected board.
    pub async fn list_boards(&self) -> Result<Vec<String>, PortError> {
        self.board_slugs(false).await
    }

    /// Every board slug, archived ones included (a slug that was ever used cannot be created again).
    pub async fn list_all_boards(&self) -> Result<Vec<String>, PortError> {
        self.board_slugs(true).await
    }

    async fn board_slugs(&self, include_archived: bool) -> Result<Vec<String>, PortError> {
        let v: Value = self
            .http
            .get(format!(
                "{}/api/plugins/kanban/boards{}",
                self.http_base,
                if include_archived {
                    "?include_archived=true"
                } else {
                    ""
                }
            ))
            .header("X-Hermes-Session-Token", &self.token)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| PortError(e.to_string()))?
            .json()
            .await
            .map_err(|e| PortError(e.to_string()))?;
        Ok(v.get("boards")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|b| include_archived || b.get("archived") != Some(&Value::Bool(true)))
                    .filter_map(|b| b.get("slug").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }
}

impl KanbanBoardPort {
    /// WRITE (explicit owner action in the New room form): create one board. Refuses a slug that already exists (Hermes would
    /// silently hand back the existing board), and reads the boards back to confirm the new one is really there.
    pub async fn create_board(
        &self,
        slug: &str,
        name: &str,
        description: &str,
    ) -> Result<(), PortError> {
        if self.list_all_boards().await?.iter().any(|s| s == slug) {
            return Err(PortError(format!("a board named '{slug}' already exists")));
        }
        self.http
            .post(format!("{}/api/plugins/kanban/boards", self.http_base))
            .header("X-Hermes-Session-Token", &self.token)
            .json(&serde_json::json!({"slug": slug, "name": name, "description": description, "switch": false}))
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| PortError(e.to_string()))?;
        if self.list_all_boards().await?.iter().any(|s| s == slug) {
            Ok(())
        } else {
            Err(PortError(format!(
                "Hermes accepted the request but board '{slug}' is not listed"
            )))
        }
    }
}

impl KanbanBoardPort {
    /// WRITE (self-test cleanup only): archive a board that a test created. Never deletes.
    pub async fn archive_board(&self, slug: &str) -> Result<(), PortError> {
        self.http
            .delete(format!(
                "{}/api/plugins/kanban/boards/{slug}",
                self.http_base
            ))
            .header("X-Hermes-Session-Token", &self.token)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map(|_| ())
            .map_err(|e| PortError(e.to_string()))
    }
}

impl BoardPort for KanbanBoardPort {
    fn configured(&self) -> bool {
        self.board().is_some()
    }

    fn select_board(&self, slug: &str) {
        if !slug.is_empty() {
            self.set_board(Some(slug.to_string()));
        }
    }

    async fn tail_after(&self, cursor: i64, limit: u32) -> Result<Vec<BoardEventRow>, PortError> {
        let board = self.need_board()?;
        let url = format!(
            "{}/api/plugins/kanban/events?since={}&board={}&token={}",
            self.ws_base,
            cursor.max(0),
            enc(&board),
            enc(&self.token)
        );
        let (mut ws, _) = tokio::time::timeout(HTTP_T, tokio_tungstenite::connect_async(&url))
            .await
            .map_err(|_| PortError("kanban events: connect timed out".into()))?
            .map_err(|e| PortError(format!("kanban events: {e}")))?;
        let mut out: Vec<BoardEventRow> = vec![];
        let mut wait = FIRST_FRAME;
        loop {
            let msg = match tokio::time::timeout(wait, ws.next()).await {
                Err(_) => break, // idle: no more events right now
                Ok(None) => break,
                Ok(Some(Err(e))) => return Err(PortError(format!("kanban events: {e}"))),
                Ok(Some(Ok(m))) => m,
            };
            let Message::Text(t) = msg else {
                if matches!(msg, Message::Close(_)) {
                    break;
                }
                continue;
            };
            let v: Value = serde_json::from_str(&t)
                .map_err(|e| PortError(format!("kanban events: bad frame: {e}")))?;
            let evs = v
                .get("events")
                .and_then(Value::as_array)
                .ok_or_else(|| PortError("kanban events: frame without events".into()))?;
            for e in evs {
                let row: BoardEventRow = serde_json::from_value(e.clone())
                    .map_err(|e| PortError(format!("kanban events: bad event: {e}")))?;
                out.push(row);
            }
            wait = NEXT_FRAME;
            if out.len() >= limit as usize {
                break;
            }
        }
        let _ = ws.close(None).await;
        out.truncate(limit as usize);
        Ok(out)
    }

    async fn read_task(&self, id: &str) -> Result<Option<BoardTaskRow>, PortError> {
        let board = self.need_board()?;
        let Some(v) = self.get_task_json(id, &board).await? else {
            return Ok(None);
        };
        let t = v
            .get("task")
            .ok_or_else(|| PortError("task reply without task".into()))?;
        Ok(Some(BoardTaskRow {
            id: t
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string(),
            board, // the route is board-scoped; the task row itself carries no board field
            title: t
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            body: t
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            status: t
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            assignee: t
                .get("assignee")
                .and_then(Value::as_str)
                .map(str::to_string),
            result: t.get("result").and_then(Value::as_str).map(str::to_string),
            created_at: t.get("created_at").and_then(Value::as_f64).unwrap_or(0.0),
            diagnostics: t
                .get("diagnostics")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|d| {
                            Some(pp_contracts::TaskDiagnostic {
                                kind: d.get("kind")?.as_str()?.to_string(),
                                severity: d
                                    .get("severity")
                                    .and_then(Value::as_str)
                                    .unwrap_or("warning")
                                    .to_string(),
                                title: d
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                                age_seconds: d
                                    .pointer("/data/age_seconds")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(0),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            last_activity_at: v
                .get("events")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|e| e.get("created_at").and_then(Value::as_f64))
                        .fold(0.0, f64::max)
                })
                .unwrap_or(0.0),
        }))
    }

    async fn last_wake_event(&self, id: &str) -> Result<Option<BoardEventRow>, PortError> {
        let board = self.need_board()?;
        let Some(v) = self.get_task_json(id, &board).await? else {
            return Ok(None);
        };
        let evs = v
            .get("events")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(evs
            .iter()
            .filter(|e| {
                e.get("kind")
                    .and_then(Value::as_str)
                    .is_some_and(pp_core::model::is_wake_kind)
            })
            .filter_map(|e| {
                Some(BoardEventRow {
                    id: e.get("id")?.as_i64()?,
                    task_id: id.to_string(),
                    run_id: e.get("run_id").and_then(Value::as_i64),
                    kind: e.get("kind")?.as_str()?.to_string(),
                    payload: None,
                    created_at: e.get("created_at").and_then(Value::as_f64).unwrap_or(0.0),
                })
            })
            .max_by_key(|e| e.id))
    }
}

impl KanbanBoardPort {
    /// `GET /tasks/{id}?board=` → JSON; `Ok(None)` = 404 (confirmed missing). Read-only.
    async fn get_task_json(&self, id: &str, board: &str) -> Result<Option<Value>, PortError> {
        let resp = self
            .http
            .get(format!(
                "{}/api/plugins/kanban/tasks/{}?board={}",
                self.http_base,
                enc(id),
                enc(board)
            ))
            .header("X-Hermes-Session-Token", &self.token)
            .send()
            .await
            .map_err(|e| PortError(e.to_string()))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let v: Value = resp
            .error_for_status()
            .map_err(|e| PortError(e.to_string()))?
            .json()
            .await
            .map_err(|e| PortError(e.to_string()))?;
        Ok(Some(v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::SinkExt;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Tiny HTTP+WS server: records the request line / ws URI, replies from a script.
    async fn serve(
        frames: Vec<&'static str>,
        task_reply: (u16, &'static str),
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(vec![]));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            loop {
                let (mut sock, _) = l.accept().await.unwrap();
                let frames = frames.clone();
                let seen = seen2.clone();
                tokio::spawn(async move {
                    let mut peek = [0u8; 2048];
                    let n = sock.peek(&mut peek).await.unwrap();
                    let head = String::from_utf8_lossy(&peek[..n]).to_string();
                    let first = head.lines().next().unwrap_or("").to_string();
                    seen.lock().unwrap().push(format!(
                        "{first} | token-hdr={}",
                        head.contains("x-hermes-session-token")
                    ));
                    if head.to_lowercase().contains("upgrade: websocket") {
                        let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
                        for f in frames {
                            ws.send(Message::text(f)).await.unwrap();
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                        tokio::time::sleep(Duration::from_millis(2500)).await;
                    } else {
                        let mut buf = vec![0u8; 4096];
                        let _ = sock.read(&mut buf).await;
                        let body = task_reply.1;
                        let resp = format!("HTTP/1.1 {} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", task_reply.0, body.len(), body);
                        sock.write_all(resp.as_bytes()).await.unwrap();
                    }
                });
            }
        });
        (format!("http://{addr}"), seen)
    }

    #[tokio::test]
    async fn tail_sends_since_board_and_token_and_parses_events_across_frames() {
        let f1 = r#"{"events":[{"id":5,"task_id":"t1","run_id":null,"kind":"completed","payload":{"x":1},"created_at":1.5}],"cursor":5}"#;
        let f2 = r#"{"events":[{"id":6,"task_id":"t2","run_id":3,"kind":"blocked","payload":null,"created_at":2.0}],"cursor":6}"#;
        let (base, seen) = serve(vec![f1, f2], (200, "{}")).await;
        let p = KanbanBoardPort::new(&base, "tok/en", Some("my board".into()));
        let ev = p.tail_after(4, 200).await.unwrap();
        assert_eq!(
            ev.iter()
                .map(|e| (e.id, e.task_id.as_str(), e.kind.as_str(), e.run_id))
                .collect::<Vec<_>>(),
            vec![(5, "t1", "completed", None), (6, "t2", "blocked", Some(3))]
        );
        let line = seen.lock().unwrap()[0].clone();
        assert!(
            line.contains("since=4")
                && line.contains("board=my%20board")
                && line.contains("token=tok%2Fen"),
            "{line}"
        );
    }

    #[tokio::test]
    async fn tail_honours_the_limit_and_returns_empty_on_an_idle_board() {
        let f = r#"{"events":[{"id":1,"task_id":"a","kind":"completed","created_at":0},{"id":2,"task_id":"b","kind":"completed","created_at":0},{"id":3,"task_id":"c","kind":"completed","created_at":0}],"cursor":3}"#;
        let (base, _) = serve(vec![f], (200, "{}")).await;
        let p = KanbanBoardPort::new(&base, "t", Some("b".into()));
        assert_eq!(p.tail_after(0, 2).await.unwrap().len(), 2);
        let (idle, _) = serve(vec![], (200, "{}")).await;
        assert!(KanbanBoardPort::new(&idle, "t", Some("b".into()))
            .tail_after(0, 200)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn read_task_maps_found_missing_and_errors_distinctly() {
        let (base, seen) = serve(vec![], (200, r#"{"task":{"id":"t9","title":"Do X","body":"Konklav-Link: {}","status":"running","assignee":"forge","result":null,"created_at":12.0}}"#)).await;
        let p = KanbanBoardPort::new(&base, "t", Some("b".into()));
        let t = p.read_task("t9").await.unwrap().unwrap();
        assert_eq!(
            (
                t.id.as_str(),
                t.board.as_str(),
                t.status.as_str(),
                t.assignee.as_deref()
            ),
            ("t9", "b", "running", Some("forge"))
        );
        let line = seen.lock().unwrap()[0].clone();
        assert!(
            line.contains("/api/plugins/kanban/tasks/t9?board=b")
                && line.contains("token-hdr=true"),
            "{line}"
        );

        let (nf, _) = serve(vec![], (404, r#"{"detail":"nope"}"#)).await;
        assert_eq!(
            KanbanBoardPort::new(&nf, "t", Some("b".into()))
                .read_task("zz")
                .await
                .unwrap(),
            None,
            "404 = confirmed missing"
        );
        let (bad, _) = serve(vec![], (500, "{}")).await;
        assert!(
            KanbanBoardPort::new(&bad, "t", Some("b".into()))
                .read_task("zz")
                .await
                .is_err(),
            "5xx is an error, never 'missing'"
        );
    }

    #[tokio::test]
    async fn read_task_carries_hermes_diagnostics_and_the_newest_event_time_and_tolerates_their_absence(
    ) {
        let reply = r#"{"task":{"id":"t9","title":"Do X","status":"ready","assignee":"atelier","created_at":12.0,
            "diagnostics":[{"kind":"stranded_in_ready","severity":"critical","title":"Ready for 17.6h with no worker","detail":"d","data":{"age_seconds":63376}},
                           {"severity":"error"}]},
            "events":[{"id":1,"kind":"created","created_at":5.0},{"id":2,"kind":"heartbeat","created_at":99.5},{"id":3,"kind":"commented","created_at":60.0}]}"#;
        let (base, _) = serve(vec![], (200, reply)).await;
        let t = KanbanBoardPort::new(&base, "t", Some("b".into()))
            .read_task("t9")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            t.diagnostics.len(),
            1,
            "an entry without a kind is skipped, not an error"
        );
        assert_eq!(
            (
                t.diagnostics[0].kind.as_str(),
                t.diagnostics[0].severity.as_str(),
                t.diagnostics[0].age_seconds
            ),
            ("stranded_in_ready", "critical", 63376)
        );
        assert_eq!(t.last_activity_at, 99.5);
        let (base, _) = serve(vec![], (200, r#"{"task":{"id":"t9","status":"running"}}"#)).await;
        let t = KanbanBoardPort::new(&base, "t", Some("b".into()))
            .read_task("t9")
            .await
            .unwrap()
            .unwrap();
        assert_eq!((t.diagnostics.len(), t.last_activity_at), (0, 0.0));
    }

    #[tokio::test]
    async fn last_wake_event_picks_the_newest_result_event_from_the_task_reply_and_ignores_the_rest(
    ) {
        let reply = r#"{"task":{"id":"t9","status":"done"},"events":[
            {"id":5,"task_id":"t9","run_id":1,"kind":"created","created_at":1.0},
            {"id":9,"task_id":"t9","run_id":1,"kind":"completed","created_at":2.5},
            {"id":7,"task_id":"t9","run_id":1,"kind":"blocked","created_at":2.0},
            {"id":11,"task_id":"t9","run_id":null,"kind":"commented","created_at":3.0}]}"#;
        let (base, seen) = serve(vec![], (200, reply)).await;
        let p = KanbanBoardPort::new(&base, "t", Some("b".into()));
        let e = p.last_wake_event("t9").await.unwrap().unwrap();
        assert_eq!(
            (e.id, e.kind.as_str(), e.run_id, e.task_id.as_str()),
            (9, "completed", Some(1), "t9")
        );
        assert!(
            seen.lock().unwrap()[0].contains("GET /api/plugins/kanban/tasks/t9?board=b"),
            "read-only GET only"
        );
        let (none, _) = serve(
            vec![],
            (
                200,
                r#"{"task":{"id":"t9"},"events":[{"id":1,"kind":"created"}]}"#,
            ),
        )
        .await;
        assert_eq!(
            KanbanBoardPort::new(&none, "t", Some("b".into()))
                .last_wake_event("t9")
                .await
                .unwrap(),
            None
        );
        let (nf, _) = serve(vec![], (404, "{}")).await;
        assert_eq!(
            KanbanBoardPort::new(&nf, "t", Some("b".into()))
                .last_wake_event("t9")
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn unconfigured_port_reports_not_configured_and_errors_on_use() {
        let p = KanbanBoardPort::new("http://127.0.0.1:1", "t", None);
        assert!(!p.configured());
        assert!(p.tail_after(0, 10).await.is_err());
        p.set_board(Some("default".into()));
        assert!(p.configured());
    }

    #[tokio::test]
    async fn list_boards_skips_archived() {
        let (base, _) = serve(vec![], (200, r#"{"boards":[{"slug":"default","archived":false},{"slug":"old","archived":true}],"current":"default"}"#)).await;
        assert_eq!(
            KanbanBoardPort::new(&base, "t", None)
                .list_boards()
                .await
                .unwrap(),
            vec!["default"]
        );
    }

    /// A server that answers connections in order with the given replies and records each request line.
    async fn serve_seq(replies: Vec<(u16, &'static str)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(vec![]));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            for (code, body) in replies {
                let Ok((mut sock, _)) = l.accept().await else {
                    return;
                };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                seen2.lock().unwrap().push(format!(
                    "{} || {}",
                    head.lines().next().unwrap_or(""),
                    head.rsplit("\r\n\r\n").next().unwrap_or("")
                ));
                let resp = format!("HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        (format!("http://{addr}"), seen)
    }

    #[tokio::test]
    async fn create_board_checks_posts_once_and_reads_back() {
        let none = r#"{"boards":[{"slug":"default","archived":false},{"slug":"old","archived":true}],"current":"default"}"#;
        let both = r#"{"boards":[{"slug":"default"},{"slug":"old","archived":true},{"slug":"parliament-x"}],"current":"default"}"#;
        let (base, seen) = serve_seq(vec![
            (200, none),
            (200, r#"{"board":{"slug":"parliament-x"}}"#),
            (200, both),
        ])
        .await;
        KanbanBoardPort::new(&base, "t", None)
            .create_board("parliament-x", "X room", "d")
            .await
            .unwrap();
        let s = seen.lock().unwrap().clone();
        assert!(
            s[0].starts_with("GET /api/plugins/kanban/boards?include_archived=true"),
            "{s:?}"
        );
        assert!(
            s[1].starts_with("POST /api/plugins/kanban/boards ")
                && s[1].contains("\"slug\":\"parliament-x\"")
                && s[1].contains("\"switch\":false"),
            "never switches the active board: {s:?}"
        );
        assert_eq!(s.len(), 3);
    }

    #[tokio::test]
    async fn create_board_refuses_an_existing_or_archived_slug_without_posting_and_fails_loudly_when_not_listed_after(
    ) {
        let have = r#"{"boards":[{"slug":"default"},{"slug":"old","archived":true}]}"#;
        let (base, seen) = serve_seq(vec![(200, have)]).await;
        let e = KanbanBoardPort::new(&base, "t", None)
            .create_board("old", "x", "")
            .await
            .unwrap_err();
        assert!(
            e.0.contains("already exists") && seen.lock().unwrap().len() == 1,
            "no POST: {e:?}"
        );
        let (base, _) = serve_seq(vec![(200, have), (200, "{}"), (200, have)]).await;
        let e = KanbanBoardPort::new(&base, "t", None)
            .create_board("new", "x", "")
            .await
            .unwrap_err();
        assert!(e.0.contains("not listed"), "{e:?}");
        let (base, _) = serve_seq(vec![(200, have), (400, "{}")]).await;
        assert!(KanbanBoardPort::new(&base, "t", None)
            .create_board("new", "x", "")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn archive_board_is_a_delete_without_the_hard_delete_flag() {
        let (base, seen) = serve_seq(vec![(200, r#"{"result":{}}"#)]).await;
        KanbanBoardPort::new(&base, "t", None)
            .archive_board("parliament-x")
            .await
            .unwrap();
        let s = seen.lock().unwrap().clone();
        assert!(
            s[0].starts_with("DELETE /api/plugins/kanban/boards/parliament-x ")
                && !s[0].contains("delete=true"),
            "{s:?}"
        );
    }
}
