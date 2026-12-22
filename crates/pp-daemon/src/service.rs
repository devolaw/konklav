//! The observation service: ONE task owns the `Runner` (so operations are serialized by
//! ownership), polls on the plugin's cadence (5 s → 60 s backoff), and serves commands.
//! It publishes a `Status` snapshot over a `watch` channel for the UI.
use pp_contracts::RoomEvent;
use pp_core::model::*;
use pp_core::observer::{next_delay_ms, ObserveOutcome};
use pp_core::ports::{BoardPort, Persist, RoomPort};
use pp_core::runner::{ComposeOutcome, NativePending, RetryNative, Runner, StopNative};
use serde::Serialize;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Starting,
    Idle,
    Observing,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskView {
    pub id: String,
    pub title: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TargetView {
    pub event_id: String,
    /// Verbatim original text, if the native payload carried one.
    pub text: Option<String>,
    pub followups: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MemberTroubleStatus {
    /// Short handle, e.g. `wizengamot-mcgonagall`.
    pub member: String,
    pub cause: String,
    pub advice: String,
    /// Another round cannot succeed until the owner changes something.
    pub persistent: bool,
    pub failures: u32,
    /// When the first of these failures happened (epoch seconds).
    pub since_at: f64,
    pub last_error: String,
}

/// A linked card the room is waiting on that is going nowhere (Hermes' own diagnostic, or long silence).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StuckWorkStatus {
    pub task_id: String,
    pub title: String,
    pub assignee: String,
    pub status: String,
    /// How long it has been going nowhere, in plain words (`17.6h`).
    pub age: String,
    /// Hermes' own sentence, or the app's quiet-time finding.
    pub reason: String,
    /// `hermes` or `app`.
    pub source: String,
    /// The owner chose to carry on without it (the room no longer waits for it).
    pub released: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub room_id: String,
    pub phase: Phase,
    /// Short label of the last observation ("quiet", "decided", "held_ownership", …).
    pub last_outcome: String,
    pub consecutive_failures: u32,
    pub next_delay_ms: u64,
    pub observed_at_ms: i64,
    pub ownership: Ownership,
    /// Automated sends are OFF unless the room port was built with the gate open.
    pub sends_enabled: bool,
    pub has_record: bool,
    pub armed: bool,
    pub disarm_reason: Option<DisarmReason>,
    pub last_error: Option<String>,
    pub room_cursor: i64,
    pub pending: usize,
    pub outstanding: Option<(String, RootOutcome)>,
    pub target: Option<TargetView>,
    pub goal_id: Option<String>,
    /// Chair bound when the goal was armed (member id), if any.
    pub chair: Option<String>,
    pub board: Option<String>,
    /// Enrolled linked cards (read-only view; None title/status = unreadable).
    pub tasks: Vec<TaskView>,
    /// Continuation rounds sent for the current goal / cap including owner grants (None = unlimited).
    pub rounds_used: usize,
    pub rounds_cap: Option<u32>,
    /// The soft round limit is holding the next root.
    pub limit_hit: bool,
    /// Card ids named in recent room messages that are not tracked (candidates for Adopt).
    pub mentioned_cards: Vec<String>,
    /// Decisions Hermes is waiting for before this room can go on (e.g. a stalled member turn to retry).
    pub native_pending: Vec<NativePending>,
    /// Stalled turns the owner chose to carry on without (task ids; Hermes still lists them).
    pub native_ignored: Vec<String>,
    /// Members whose newest turns failed (empty when everything works).
    pub member_trouble: Vec<MemberTroubleStatus>,
    /// The automatic rounds are held because of such a member (Resume clears it).
    pub trouble_held: bool,
    /// Linked cards the room waits on that are stuck (empty when everything moves).
    pub stuck_work: Vec<StuckWorkStatus>,
    pub save_uncertain: bool,
    pub attention: Vec<Attention>,
    /// Bumps on every published change (cheap "did anything move" signal).
    pub revision: u64,
}

/// Which human request the goal is bound to.
pub enum ArmTarget {
    None,
    Event(RoomEvent),
    /// The most recent genuine human message in the room (resolved from the authoritative log).
    LatestHuman,
}

pub struct ArmRequest {
    pub chair: String,
    pub board: String,
    pub target: ArmTarget,
}

enum Cmd {
    Arm(ArmRequest, oneshot::Sender<pp_core::engine::ArmOutcome>),
    Pause(oneshot::Sender<()>),
    Stop(String, oneshot::Sender<StopNative>),
    Compose(String, String, oneshot::Sender<ComposeOutcome>),
    RequestBriefing(String, String, oneshot::Sender<ComposeOutcome>),
    GrantRounds(u32, oneshot::Sender<()>),
    ResumeMembers(oneshot::Sender<()>),
    Adopt(String, oneshot::Sender<pp_core::runner::AdoptResult>),
    RetryNative(String, oneshot::Sender<RetryNative>),
    IgnoreNative(String, bool, oneshot::Sender<bool>),
    ReleaseCard(String, bool, oneshot::Sender<bool>),
    Refresh,
    Shutdown(oneshot::Sender<()>),
}

#[derive(Clone)]
pub struct Handle {
    tx: mpsc::Sender<Cmd>,
    pub status: watch::Receiver<Status>,
}

#[derive(Debug, thiserror::Error)]
#[error("observation service is not running")]
pub struct Gone;

impl Handle {
    pub async fn arm(&self, req: ArmRequest) -> Result<pp_core::engine::ArmOutcome, Gone> {
        let (t, r) = oneshot::channel();
        self.tx.send(Cmd::Arm(req, t)).await.map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    pub async fn pause(&self) -> Result<(), Gone> {
        let (t, r) = oneshot::channel();
        self.tx.send(Cmd::Pause(t)).await.map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    pub async fn stop(&self, cancel_id: &str) -> Result<StopNative, Gone> {
        let (t, r) = oneshot::channel();
        self.tx
            .send(Cmd::Stop(cancel_id.into(), t))
            .await
            .map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    /// Send the human's own message (compose door). `client_event_id` is the idempotent retry key.
    pub async fn compose(&self, client_event_id: &str, text: &str) -> Result<ComposeOutcome, Gone> {
        let (t, r) = oneshot::channel();
        self.tx
            .send(Cmd::Compose(client_event_id.into(), text.into(), t))
            .await
            .map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    /// Ask the Chair (by room handle) for a plain-language briefing now. The app's own side request, not owner input for the goal.
    pub async fn request_briefing(
        &self,
        client_event_id: &str,
        chair_handle: &str,
    ) -> Result<ComposeOutcome, Gone> {
        let (t, r) = oneshot::channel();
        self.tx
            .send(Cmd::RequestBriefing(
                client_event_id.into(),
                chair_handle.into(),
                t,
            ))
            .await
            .map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    /// Owner decision: carry on without stalled turn `task_id` (`on`), or hold for it again. Local state only.
    pub async fn ignore_native(&self, task_id: &str, on: bool) -> Result<bool, Gone> {
        let (t, r) = oneshot::channel();
        self.tx
            .send(Cmd::IgnoreNative(task_id.into(), on, t))
            .await
            .map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    /// Owner decision: carry on without the stuck linked card `task_id` (`on`), or wait for it again. Local state only; the card is not touched.
    pub async fn release_card(&self, task_id: &str, on: bool) -> Result<bool, Gone> {
        let (t, r) = oneshot::channel();
        self.tx
            .send(Cmd::ReleaseCard(task_id.into(), on, t))
            .await
            .map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    /// Owner confirms: ask Hermes to re-run the stalled member turn `task_id`.
    pub async fn retry_native(&self, task_id: &str) -> Result<RetryNative, Gone> {
        let (t, r) = oneshot::channel();
        self.tx
            .send(Cmd::RetryNative(task_id.into(), t))
            .await
            .map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    /// Owner allows `n` more continuation rounds past the soft limit.
    pub async fn grant_rounds(&self, n: u32) -> Result<(), Gone> {
        let (t, r) = oneshot::channel();
        self.tx
            .send(Cmd::GrantRounds(n, t))
            .await
            .map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    /// Owner fixed a failing member: earlier failures stop holding the automatic rounds.
    pub async fn resume_members(&self) -> Result<(), Gone> {
        let (t, r) = oneshot::channel();
        self.tx
            .send(Cmd::ResumeMembers(t))
            .await
            .map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    /// Owner adopts a card that has no link line (read-only on the board).
    pub async fn adopt_card(&self, id: &str) -> Result<pp_core::runner::AdoptResult, Gone> {
        let (t, r) = oneshot::channel();
        self.tx
            .send(Cmd::Adopt(id.into(), t))
            .await
            .map_err(|_| Gone)?;
        r.await.map_err(|_| Gone)
    }
    pub async fn refresh(&self) -> Result<(), Gone> {
        self.tx.send(Cmd::Refresh).await.map_err(|_| Gone)
    }
    /// Persists final state and ends the task.
    pub async fn shutdown(&self) {
        let (t, r) = oneshot::channel();
        if self.tx.send(Cmd::Shutdown(t)).await.is_ok() {
            let _ = r.await;
        }
    }
    pub fn snapshot(&self) -> Status {
        self.status.borrow().clone()
    }
}

fn label(o: &ObserveOutcome) -> &'static str {
    match o {
        ObserveOutcome::Incomplete => "incomplete",
        ObserveOutcome::Quiet => "quiet",
        ObserveOutcome::HeldOwnership => "held_ownership",
        ObserveOutcome::HeldBoard => "held_board",
        ObserveOutcome::WaitingNative => "waiting_native",
        ObserveOutcome::Unchanged => "unchanged",
        ObserveOutcome::Decided(_) => "decided",
    }
}

const ATTENTION_KEEP: usize = 50;

struct Svc<C: Clock, R: RoomPort, B: BoardPort, P: Persist> {
    runner: Runner<C, R, B, P>,
    ownership: Ownership,
    sends_enabled: bool,
    st: Status,
    tx: watch::Sender<Status>,
    now: fn() -> i64,
}

impl<C: Clock, R: RoomPort, B: BoardPort, P: Persist> Svc<C, R, B, P> {
    /// Remember the freshly read linked cards: the card list and which of them are stuck.
    fn set_linked(&mut self, linked: Vec<(String, Option<pp_contracts::BoardTaskRow>)>) {
        self.st.stuck_work = if self.st.armed {
            self.runner
                .stuck_view(&linked)
                .into_iter()
                .map(|(s, released)| StuckWorkStatus {
                    title: s.title.clone(),
                    assignee: s.assignee.clone(),
                    status: s.status.clone(),
                    age: pp_core::stuck::human_age(s.age_secs),
                    reason: s.reason.clone(),
                    source: s.source.to_string(),
                    task_id: s.task_id,
                    released,
                })
                .collect()
        } else {
            vec![]
        };
        self.st.tasks = linked
            .into_iter()
            .map(|(id, t)| TaskView {
                id,
                title: t.as_ref().map(|t| t.title.clone()),
                status: t.as_ref().map(|t| t.status.clone()),
            })
            .collect();
    }

    fn publish(&mut self) {
        let b = self.runner.binding().clone();
        for a in self.runner.engine.drain_attention() {
            self.st.attention.push(a);
        }
        if self.st.attention.len() > ATTENTION_KEEP {
            let drop = self.st.attention.len() - ATTENTION_KEEP;
            self.st.attention.drain(0..drop);
        }
        match self.runner.record() {
            Some(r) => {
                self.st.has_record = true;
                self.st.armed = r.armed;
                self.st.disarm_reason = r.disarm_reason;
                self.st.last_error = r.last_error.clone();
                self.st.room_cursor = r.room_cursor;
                self.st.pending = r.pending_terminals.len() + r.pending_board_events.len();
                self.st.outstanding = r
                    .outstanding_root
                    .as_ref()
                    .map(|o| (o.client_event_id.clone(), o.outcome));
                self.st.goal_id = Some(r.goal_id.clone());
                self.st.chair = Some(r.chair_member_id.clone()).filter(|c| !c.is_empty());
                self.st.board = Some(r.board.clone()).filter(|b| !b.is_empty());
                self.st.target = r.target.as_ref().map(|t| TargetView {
                    event_id: t.original_event_id.clone(),
                    text: t.original_text.clone(),
                    followups: t.followup_event_ids.len(),
                });
            }
            None => {
                self.st.has_record = false;
                self.st.armed = false;
                self.st.outstanding = None;
                self.st.target = None;
                self.st.goal_id = None;
                self.st.chair = None;
                self.st.board = None;
                self.st.tasks.clear();
            }
        }
        let _ = b;
        let (used, cap) = self.runner.rounds();
        self.st.rounds_used = used;
        self.st.rounds_cap = cap;
        self.st.limit_hit = self.st.armed
            && self
                .st
                .last_error
                .as_deref()
                .is_some_and(|e| e.starts_with("round_limit:"));
        self.st.mentioned_cards = if self.st.armed {
            self.runner.mentioned_cards()
        } else {
            vec![]
        };
        self.st.native_pending = self.runner.native_pending();
        self.st.native_ignored = self.runner.native_ignored();
        self.st.member_trouble = if self.st.armed {
            self.runner
                .member_health()
                .into_iter()
                .map(|h| MemberTroubleStatus {
                    member: pp_core::digest::short_author(&h.member_id),
                    cause: h.class.label().to_string(),
                    advice: h.class.advice().to_string(),
                    persistent: h.class.persistent(),
                    failures: h.failures,
                    since_at: h.first_at,
                    last_error: h.last_error,
                })
                .collect()
        } else {
            vec![]
        };
        if !self.st.armed {
            self.st.stuck_work.clear();
        }
        self.st.trouble_held = self.st.armed
            && self
                .st
                .last_error
                .as_deref()
                .is_some_and(|e| e.starts_with("member_trouble:"));
        self.st.save_uncertain = self.runner.save_uncertain();
        self.st.ownership = self.ownership;
        self.st.sends_enabled = self.sends_enabled;
        self.st.revision += 1;
        let _ = self.tx.send(self.st.clone());
    }

    async fn observe(&mut self) {
        self.st.phase = Phase::Observing;
        self.publish();
        self.sends_enabled = self.runner.room().sends_enabled();
        let out = self
            .runner
            .observe(self.ownership, self.sends_enabled)
            .await;
        self.st.last_outcome = label(&out).into();
        self.st.observed_at_ms = (self.now)();
        // Only a failed/incomplete read backs off; a held or waiting state is a healthy read.
        if matches!(out, ObserveOutcome::Incomplete) {
            self.st.consecutive_failures += 1;
        } else {
            self.st.consecutive_failures = 0;
        }
        self.st.next_delay_ms = next_delay_ms(self.st.consecutive_failures);
        let linked = self.runner.linked_tasks().await;
        self.set_linked(linked);
        self.st.phase = Phase::Idle;
        self.publish();
    }
}

/// Spawn the service for the runner's binding. First observation happens immediately.
pub fn spawn<C, R, B, P>(runner: Runner<C, R, B, P>, ownership: Ownership) -> Handle
where
    C: Clock + Send + Sync + 'static,
    R: RoomPort + 'static,
    B: BoardPort + 'static,
    P: Persist + Sync + 'static,
{
    spawn_with_clock(runner, ownership, || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    })
}

pub fn spawn_with_clock<C, R, B, P>(
    runner: Runner<C, R, B, P>,
    ownership: Ownership,
    now: fn() -> i64,
) -> Handle
where
    C: Clock + Send + Sync + 'static,
    R: RoomPort + 'static,
    B: BoardPort + 'static,
    P: Persist + Sync + 'static,
{
    let st = Status {
        room_id: runner.binding().room_id.clone(),
        phase: Phase::Starting,
        last_outcome: "starting".into(),
        consecutive_failures: 0,
        next_delay_ms: 0,
        observed_at_ms: 0,
        ownership,
        sends_enabled: runner.room().sends_enabled(),
        has_record: false,
        armed: false,
        disarm_reason: None,
        last_error: None,
        room_cursor: 0,
        pending: 0,
        outstanding: None,
        target: None,
        goal_id: None,
        chair: None,
        board: None,
        tasks: vec![],
        rounds_used: 0,
        rounds_cap: None,
        limit_hit: false,
        mentioned_cards: vec![],
        native_pending: vec![],
        native_ignored: vec![],
        member_trouble: vec![],
        trouble_held: false,
        stuck_work: vec![],
        save_uncertain: false,
        attention: vec![],
        revision: 0,
    };
    let (stx, srx) = watch::channel(st.clone());
    let (tx, mut rx) = mpsc::channel::<Cmd>(16);
    let sends_enabled = st.sends_enabled;
    let mut svc = Svc {
        runner,
        ownership,
        sends_enabled,
        st,
        tx: stx,
        now,
    };
    tokio::spawn(async move {
        let mut delay = Duration::ZERO; // observe once right away
        loop {
            tokio::select! {
                _ = tokio::time::sleep(delay) => {
                    svc.observe().await;
                    delay = Duration::from_millis(svc.st.next_delay_ms);
                }
                cmd = rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    match cmd {
                        Cmd::Arm(req, reply) => {
                            let target = match req.target {
                                ArmTarget::None => None,
                                ArmTarget::Event(e) => Some(e),
                                ArmTarget::LatestHuman => svc.runner.latest_human_event().await,
                            };
                            let out = svc.runner.arm(&req.chair, &req.board, target).await;
                            svc.publish();
                            let _ = reply.send(out);
                            delay = Duration::ZERO; // decide on the fresh state straight away
                        }
                        Cmd::Pause(reply) => {
                            svc.runner.pause();
                            svc.publish();
                            let _ = reply.send(());
                        }
                        Cmd::Stop(id, reply) => {
                            let r = svc.runner.stop(&id).await;
                            svc.publish();
                            let _ = reply.send(r);
                        }
                        Cmd::IgnoreNative(id, on, reply) => {
                            let r = svc.runner.ignore_native(&id, on);
                            svc.publish();
                            let _ = reply.send(r);
                            delay = Duration::ZERO; // decide on the room again straight away
                        }
                        Cmd::ReleaseCard(id, on, reply) => {
                            let r = svc.runner.release_card(&id, on);
                            let linked = svc.runner.linked_tasks().await;
                            svc.set_linked(linked);
                            svc.publish();
                            let _ = reply.send(r);
                            delay = Duration::ZERO; // decide on the room again straight away
                        }
                        Cmd::RetryNative(id, reply) => {
                            let r = svc.runner.retry_native(&id).await;
                            svc.publish();
                            let _ = reply.send(r);
                            delay = Duration::ZERO; // look at the room again straight away
                        }
                        Cmd::Compose(id, text, reply) => {
                            let r = svc.runner.compose(&id, &text).await;
                            svc.publish();
                            let _ = reply.send(r);
                            delay = Duration::ZERO; // the new human input may change the picture
                        }
                        Cmd::RequestBriefing(id, handle, reply) => {
                            let r = svc.runner.request_briefing(&id, &handle).await;
                            svc.publish();
                            let _ = reply.send(r);
                            delay = Duration::ZERO;
                        }
                        Cmd::ResumeMembers(reply) => {
                            svc.runner.resume_members();
                            svc.publish();
                            let _ = reply.send(());
                            delay = Duration::ZERO;
                        }
                        Cmd::GrantRounds(n, reply) => {
                            svc.runner.grant_rounds(n);
                            svc.publish();
                            let _ = reply.send(());
                            delay = Duration::ZERO;
                        }
                        Cmd::Adopt(id, reply) => {
                            let r = svc.runner.adopt_card(&id).await;
                            let linked = svc.runner.linked_tasks().await;
                            svc.set_linked(linked);
                            svc.publish();
                            let _ = reply.send(r);
                            delay = Duration::ZERO;
                        }
                        Cmd::Refresh => delay = Duration::ZERO,
                        Cmd::Shutdown(reply) => {
                            svc.runner.persist_now();
                            svc.st.phase = Phase::Stopped;
                            svc.publish();
                            let _ = reply.send(());
                            break;
                        }
                    }
                }
            }
        }
    });
    Handle { tx, status: srx }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filestore::{self, FilePersist};
    use pp_core::engine::Engine;
    use pp_core::sim::*;
    use pp_core::store::Store;

    const CHAIR: &str = "mbchair00000000000001";
    const EM: &str = "mbpeer0000000000000001";

    fn binding() -> Binding {
        Binding::hosted("conn", "default", "default", "room-1")
    }

    fn start(room: &FakeRoom, own: Ownership, persist: MemPersist) -> Handle {
        let r = Runner::new(
            Engine::new(Store::empty(), TestClock::new()),
            binding(),
            room.clone(),
            Some(FakeBoard::default()),
            persist,
        );
        spawn_with_clock(r, own, || 42)
    }

    async fn wait_for(h: &Handle, what: &str, cond: impl Fn(&Status) -> bool) -> Status {
        let mut rx = h.status.clone();
        let fut = async {
            loop {
                {
                    let s = rx.borrow_and_update();
                    if cond(&s) {
                        return s.clone();
                    }
                }
                rx.changed().await.expect("service alive");
            }
        };
        tokio::time::timeout(Duration::from_secs(600), fut)
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}; last={:?}", h.snapshot()))
    }

    fn arm_req(target: Option<RoomEvent>) -> ArmRequest {
        ArmRequest {
            chair: CHAIR.into(),
            board: "fixture-board".into(),
            target: match target {
                Some(e) => ArmTarget::Event(e),
                None => ArmTarget::None,
            },
        }
    }

    #[tokio::test(start_paused = true)]
    async fn observes_immediately_then_goes_idle_quiet() {
        let room = FakeRoom::new("room-1");
        let h = start(&room, Ownership::ProcessLock, MemPersist::default());
        let s = wait_for(&h, "first observation", |s| {
            s.phase == Phase::Idle && s.observed_at_ms == 42
        })
        .await;
        assert_eq!(
            (s.last_outcome.as_str(), s.has_record, s.armed),
            ("quiet", false, false)
        );
        assert_eq!(s.next_delay_ms, 5_000);
        h.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn arm_then_a_settled_episode_is_decided_once_by_the_cadence() {
        let room = FakeRoom::new("room-1");
        let h = start(&room, Ownership::ProcessLock, MemPersist::default());
        let m = room.human("target");
        let out = h.arm(arm_req(Some(m))).await.unwrap();
        assert!(out.ok);
        room.settle("settled", &[(EM, "no decision")]);
        // no command: the 5 s cadence alone must notice and decide
        let s = wait_for(&h, "decision", |s| s.outstanding.is_some()).await;
        assert_eq!(room.send_count(), 1);
        assert!(s.armed);
        // and keep polling without re-sending
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(room.send_count(), 1, "polling never re-sends");
        h.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn closed_gate_service_reports_sends_off_and_never_sends() {
        let room = FakeRoom::new("room-1");
        room.with(|s| s.allow_live_sends = false);
        let r = Runner::new(
            Engine::new(Store::empty(), TestClock::new()),
            binding(),
            room.clone(),
            None::<FakeBoard>,
            MemPersist::default(),
        );
        let h = spawn_with_clock(r, Ownership::ProcessLock, || 1);
        let m = room.human("target");
        h.arm(arm_req(Some(m))).await.unwrap();
        room.settle("settled", &[(EM, "nothing")]);
        let s = wait_for(&h, "refused", |s| {
            matches!(&s.outstanding, Some((_, RootOutcome::Refused)))
        })
        .await;
        assert!(!s.sends_enabled);
        assert_eq!(room.send_count(), 0);
        assert!(s.attention.iter().any(|a| a.kind == "automation_disabled"));
        h.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn unverified_ownership_never_decides() {
        let room = FakeRoom::new("room-1");
        let h = start(&room, Ownership::Unverified, MemPersist::default());
        let m = room.human("target");
        h.arm(arm_req(Some(m))).await.unwrap();
        room.settle("settled", &[(EM, "x")]);
        wait_for(&h, "held", |s| s.last_outcome == "held_ownership").await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(room.send_count(), 0);
        assert!(h
            .snapshot()
            .attention
            .iter()
            .any(|a| a.kind == "ownership_unverified"));
        h.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn read_failures_back_off_then_recover() {
        let room = FakeRoom::new("room-1");
        let h = start(&room, Ownership::ProcessLock, MemPersist::default());
        let m = room.human("target");
        h.arm(arm_req(Some(m))).await.unwrap();
        room.with(|s| s.fail_reads = true);
        let mut seen = vec![];
        for want in 1..=6u32 {
            let s = wait_for(&h, "failure", |s| {
                s.consecutive_failures >= want && s.phase == Phase::Idle
            })
            .await;
            seen.push(s.next_delay_ms);
        }
        assert_eq!(seen, vec![5_000, 10_000, 20_000, 40_000, 60_000, 60_000]);
        room.with(|s| s.fail_reads = false);
        let s = wait_for(&h, "recovery", |s| {
            s.consecutive_failures == 0 && s.phase == Phase::Idle && s.last_outcome != "incomplete"
        })
        .await;
        assert_eq!(s.next_delay_ms, 5_000);
        h.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn refresh_observes_now_instead_of_waiting_for_the_timer() {
        let room = FakeRoom::new("room-1");
        let h = start(&room, Ownership::ProcessLock, MemPersist::default());
        wait_for(&h, "first", |s| s.phase == Phase::Idle && s.revision > 0).await;
        let before = h.snapshot().revision;
        h.refresh().await.unwrap();
        // far less than the 5 s cadence
        tokio::time::timeout(
            Duration::from_millis(100),
            wait_for(&h, "refresh", |s| s.revision > before + 1),
        )
        .await
        .expect("refresh must not wait for the timer");
        h.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn pause_is_immediate_and_stops_all_later_decisions() {
        let room = FakeRoom::new("room-1");
        let h = start(&room, Ownership::ProcessLock, MemPersist::default());
        let m = room.human("target");
        h.arm(arm_req(Some(m))).await.unwrap();
        h.pause().await.unwrap();
        assert!(!h.snapshot().armed);
        room.settle("settled", &[(EM, "x")]);
        tokio::time::sleep(Duration::from_secs(120)).await;
        assert_eq!(room.send_count(), 0);
        h.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn stop_disarms_and_commands_after_shutdown_report_gone() {
        let room = FakeRoom::new("room-1");
        let h = start(&room, Ownership::ProcessLock, MemPersist::default());
        h.arm(arm_req(None)).await.unwrap();
        assert_eq!(h.stop("c1").await.unwrap(), StopNative::Confirmed);
        assert_eq!(h.snapshot().disarm_reason, Some(DisarmReason::UserStop));
        h.shutdown().await;
        assert_eq!(h.snapshot().phase, Phase::Stopped);
        assert!(h.pause().await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn restart_over_the_state_file_resumes_without_a_duplicate_send() {
        let dir = std::env::temp_dir().join(format!("pp-svc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("state.v1.json");
        let room = FakeRoom::new("room-1");
        room.with(|s| s.allow_live_sends = false);

        let mk = |room: &FakeRoom| {
            let r = Runner::new(
                Engine::new(filestore::load(&path), TestClock::new()),
                binding(),
                room.clone(),
                None::<FakeBoard>,
                FilePersist::new(&path),
            );
            spawn_with_clock(r, Ownership::ProcessLock, || 1)
        };
        let h1 = mk(&room);
        let m = room.human("target");
        h1.arm(arm_req(Some(m))).await.unwrap();
        room.settle("settled", &[(EM, "nothing")]);
        let s1 = wait_for(&h1, "refused", |s| {
            matches!(&s.outstanding, Some((_, RootOutcome::Refused)))
        })
        .await;
        let first_id = s1.outstanding.unwrap().0;
        h1.shutdown().await;

        // "process restart": new service, same file; gate opens (owner activation).
        room.with(|s| s.allow_live_sends = true);
        let h2 = mk(&room);
        let s2 = wait_for(&h2, "resumed + sent once", |s| {
            matches!(&s.outstanding, Some((_, RootOutcome::Accepted)))
        })
        .await;
        assert_eq!(
            s2.outstanding.unwrap().0,
            first_id,
            "same intent after restart"
        );
        assert_eq!(room.send_count(), 1);
        h2.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod arm_target_tests {
    use super::*;
    use pp_core::engine::Engine;
    use pp_core::sim::*;
    use pp_core::store::Store;

    #[tokio::test(start_paused = true)]
    async fn latest_human_target_binds_the_newest_human_message_and_skips_bridge_roots() {
        let room = FakeRoom::new("room-1");
        let r = Runner::new(
            Engine::new(Store::empty(), TestClock::new()),
            Binding::hosted("conn", "default", "default", "room-1"),
            room.clone(),
            None::<FakeBoard>,
            MemPersist::default(),
        );
        let h = spawn_with_clock(r, Ownership::ProcessLock, || 1);
        room.human("first request");
        let newest = room.human("newest request");
        let out = h
            .arm(ArmRequest {
                chair: "c".into(),
                board: "".into(),
                target: ArmTarget::LatestHuman,
            })
            .await
            .unwrap();
        assert!(out.ok);
        let s = h.snapshot();
        assert!(s.armed && s.room_cursor >= newest.seq);
        let t = s.target.expect("bound target");
        assert_eq!(
            (t.event_id.as_str(), t.text.as_deref(), t.followups),
            (newest.event_id.as_str(), Some("newest request"), 0)
        );
        h.shutdown().await;
    }
}

#[cfg(test)]
mod compose_tests {
    use super::*;
    use pp_core::engine::Engine;
    use pp_core::sim::*;
    use pp_core::store::Store;

    fn start(room: &FakeRoom) -> Handle {
        let r = Runner::new(
            Engine::new(Store::empty(), TestClock::new()),
            Binding::hosted("conn", "default", "default", "room-1"),
            room.clone(),
            None::<FakeBoard>,
            MemPersist::default(),
        );
        spawn_with_clock(r, Ownership::ProcessLock, || 1)
    }

    #[tokio::test(start_paused = true)]
    async fn compose_goes_through_the_service_and_respects_the_gate() {
        let room = FakeRoom::new("room-1");
        let h = start(&room);
        assert!(matches!(
            h.compose("c1", "hello room").await.unwrap(),
            ComposeOutcome::Sent(_)
        ));
        assert_eq!(room.send_count(), 1);
        room.with(|s| s.allow_live_sends = false);
        assert_eq!(
            h.compose("c2", "blocked").await.unwrap(),
            ComposeOutcome::Disabled
        );
        assert_eq!(room.send_count(), 1);
        h.shutdown().await;
    }
}

#[cfg(test)]
mod board_tests {
    use super::*;
    use pp_core::engine::Engine;
    use pp_core::sim::*;
    use pp_core::store::Store;

    #[tokio::test(start_paused = true)]
    async fn linked_cards_are_discovered_enrolled_and_shown_read_only() {
        let room = FakeRoom::new("room-1");
        let board = FakeBoard::default();
        let r = Runner::new(
            Engine::new(Store::empty(), TestClock::new()),
            Binding::hosted("conn", "default", "default", "room-1"),
            room.clone(),
            Some(board.clone()),
            MemPersist::default(),
        );
        let h = spawn_with_clock(r, Ownership::ProcessLock, || 1);
        let m = room.human("build X");
        h.arm(ArmRequest {
            chair: "c".into(),
            board: "fixture-board".into(),
            target: ArmTarget::Event(m),
        })
        .await
        .unwrap();
        let s = h.snapshot();
        assert_eq!(s.board.as_deref(), Some("fixture-board"));
        let goal = s
            .goal_id
            .clone()
            .expect("goal id shown so cards can be linked");
        board.add_task(
            "t_linked",
            "fixture-board",
            &link_body(&goal, "room-1", "fixture-board"),
            "running",
        );
        board.add_task("t_other", "fixture-board", "no marker", "running");
        board.add_event("t_other", "completed", None);
        board.add_event("t_linked", "review_requested", Some(1));
        h.refresh().await.unwrap();
        let mut rx = h.status.clone();
        let s = tokio::time::timeout(Duration::from_secs(600), async {
            loop {
                {
                    let s = rx.borrow_and_update();
                    if !s.tasks.is_empty() {
                        return s.clone();
                    }
                }
                rx.changed().await.unwrap();
            }
        })
        .await
        .expect("linked task shown");
        assert_eq!(
            s.tasks.len(),
            1,
            "unrelated card is never enrolled or shown"
        );
        assert_eq!(
            (s.tasks[0].id.as_str(), s.tasks[0].status.as_deref()),
            ("t_linked", Some("running"))
        );
        h.shutdown().await;
    }
}

#[cfg(test)]
mod adopt_tests {
    use super::*;
    use pp_core::engine::Engine;
    use pp_core::runner::AdoptResult;
    use pp_core::sim::*;
    use pp_core::store::Store;

    #[tokio::test(start_paused = true)]
    async fn adopting_through_the_service_shows_the_card_and_suggests_mentioned_ids_until_adopted()
    {
        let room = FakeRoom::new("room-1");
        let board = FakeBoard::default();
        let r = Runner::new(
            Engine::new(Store::empty(), TestClock::new()),
            Binding::hosted("conn", "default", "default", "room-1"),
            room.clone(),
            Some(board.clone()),
            MemPersist::default(),
        );
        let h = spawn_with_clock(r, Ownership::ProcessLock, || 1);
        let m = room.human("build X");
        h.arm(ArmRequest {
            chair: "c".into(),
            board: "fixture-board".into(),
            target: ArmTarget::Event(m),
        })
        .await
        .unwrap();
        room.settle(
            "settled",
            &[(
                "mbpeer0000000000000001",
                "Waiting for t_5ecd3019 to finish grading.",
            )],
        );
        board.add_task("t_5ecd3019", "fixture-board", "no link line", "running");
        h.refresh().await.unwrap();
        let mut rx = h.status.clone();
        let s = tokio::time::timeout(Duration::from_secs(600), async {
            loop {
                {
                    let s = rx.borrow_and_update();
                    if !s.mentioned_cards.is_empty() {
                        return s.clone();
                    }
                }
                rx.changed().await.unwrap();
            }
        })
        .await
        .expect("mentioned card suggested");
        assert_eq!(s.mentioned_cards, vec!["t_5ecd3019".to_string()]);
        assert!(s.tasks.is_empty());
        let r = h.adopt_card("t_5ecd3019").await.unwrap();
        assert!(
            matches!(r, AdoptResult::Adopted { ref status, delivers_result: false, .. } if status == "running"),
            "{r:?}"
        );
        let s = h.snapshot();
        assert_eq!(s.tasks.len(), 1);
        assert!(
            s.mentioned_cards.is_empty(),
            "no longer suggested once tracked"
        );
        assert_eq!(
            h.adopt_card("t_5ecd3019").await.unwrap(),
            AdoptResult::AlreadyTracked
        );
        h.shutdown().await;
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;
    use pp_core::engine::Engine;
    use pp_core::sim::*;
    use pp_core::store::Store;

    #[tokio::test(start_paused = true)]
    async fn service_reports_the_limit_hit_and_grant_resumes() {
        let room = FakeRoom::new("room-1");
        let mut r = Runner::new(
            Engine::new(Store::empty(), TestClock::new()),
            Binding::hosted("conn", "default", "default", "room-1"),
            room.clone(),
            None::<FakeBoard>,
            MemPersist::default(),
        );
        r.set_round_limit(Some(1));
        let h = spawn_with_clock(r, Ownership::ProcessLock, || 1);
        let m = room.human("go");
        h.arm(ArmRequest {
            chair: "c".into(),
            board: String::new(),
            target: ArmTarget::Event(m),
        })
        .await
        .unwrap();
        let wait = |mut rx: watch::Receiver<Status>, f: fn(&Status) -> bool| async move {
            tokio::time::timeout(Duration::from_secs(900), async {
                loop {
                    if f(&rx.borrow_and_update()) {
                        return;
                    }
                    rx.changed().await.unwrap();
                }
            })
            .await
            .expect("condition")
        };
        room.settle("settled", &[("mbpeer0000000000000001", "chatter")]);
        wait(h.status.clone(), |s| s.rounds_used == 1).await;
        assert_eq!(h.snapshot().rounds_cap, Some(1));
        room.settle("settled", &[("mbpeer0000000000000001", "chatter")]);
        wait(h.status.clone(), |s| s.limit_hit).await;
        assert_eq!(room.send_count(), 1, "second round held");
        h.grant_rounds(1).await.unwrap();
        wait(h.status.clone(), |s| s.rounds_used == 2 && !s.limit_hit).await;
        assert_eq!(h.snapshot().rounds_cap, Some(2));
        h.shutdown().await;
    }
}
