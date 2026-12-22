//! Live read-only check against the local Hermes. Run: PP_LIVE=1 cargo test -p pp-hermes --test live -- --nocapture
use pp_hermes::{groups, HermesServer, RpcClient};

#[tokio::test]
async fn live_reads_hosted_rooms_mirror_and_log() {
    if std::env::var("PP_LIVE").is_err() {
        eprintln!("skipped (set PP_LIVE=1)");
        return;
    }
    let srv = HermesServer::spawn("hermes", None, None)
        .await
        .expect("spawn");
    let c = RpcClient::connect(&srv.ws_url()).await.expect("connect");

    let hosted = c.groups_list().await.expect("groups.list");
    let mirror = c.bot_group_mirror().await.expect("mirror");
    let sums = groups::summaries(&hosted, &mirror);
    for s in &sums {
        println!(
            "{:?} {} members={} omitted={:?}",
            s.source, s.name, s.members, s.omitted
        );
    }
    assert!(!sums.is_empty());

    // read one hosted room's log (paged), never write
    if let Some(r) = hosted.iter().find(|r| r.disbanded_at.is_none()) {
        let mut since = 0;
        let mut n = 0usize;
        loop {
            let p = c
                .groups_log(&r.room_id, since, 200)
                .await
                .expect("groups.log");
            n += groups::lines_from_events(&p.events).len();
            if !p.has_more || p.cursor <= since {
                break;
            }
            since = p.cursor;
        }
        println!("hosted room {:?}: {n} transcript lines", r.name);
    }
    // mirror transcript for the throwaway room
    if let Some((_, r)) = mirror
        .rooms
        .iter()
        .find(|(_, r)| r.name.as_deref() == Some("Patch Parliament Throwaway Room"))
    {
        let l = groups::lines_from_mirror(r);
        println!("throwaway mirror: {} lines", l.len());
        assert_eq!(l.len(), r.log.len());
    }
    srv.shutdown().await;
}

/// Read-only observation of a REAL hosted room through the full core stack.
/// Gate closed (`allow_live_sends=false`), NullPersist: nothing is sent anywhere, nothing is saved.
#[tokio::test]
async fn live_observer_runs_read_only_against_a_hosted_room() {
    use pp_core::engine::Engine;
    use pp_core::model::*;
    use pp_core::observer::ObserveOutcome;
    use pp_core::ports::{NoBoard, NullPersist};
    use pp_core::runner::Runner;
    use pp_core::store::Store;
    use pp_hermes::room::HostedRoomPort;

    if std::env::var("PP_LIVE").is_err() {
        return;
    }
    struct Sys;
    impl Clock for Sys {
        fn now_ms(&self) -> i64 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as i64
        }
        fn uuid(&self) -> String {
            format!("live-{}", self.now_ms())
        }
    }
    let srv = HermesServer::spawn("hermes", None, None)
        .await
        .expect("spawn");
    let c = RpcClient::connect(&srv.ws_url()).await.expect("connect");
    let hosted = c.groups_list().await.expect("groups.list");
    let Some(room) = hosted.iter().find(|r| r.disbanded_at.is_none()) else {
        srv.shutdown().await;
        return;
    };
    let b = Binding::hosted("local-serve", "default", "default", &room.room_id);
    let port = HostedRoomPort::new(c.clone(), &room.room_id, false);
    let mut runner: Runner<Sys, HostedRoomPort, NoBoard, NullPersist> =
        Runner::new(Engine::new(Store::empty(), Sys), b, port, None, NullPersist);

    // arm(None): local state only (record + catch-up of the real log); sends nothing.
    let armed = runner.arm("", "", None).await;
    println!("arm ok={} hold={:?}", armed.ok, armed.hold);
    assert!(armed.ok, "arming reconciles the real log read-only");
    let rec = runner.record().unwrap();
    println!(
        "cursor={} boundary={} goal={}",
        rec.room_cursor, rec.arming_boundary_seq, rec.goal_id
    );

    let o = runner.observe(Ownership::ProcessLock, false).await;
    println!("observe -> {o:?}");
    assert!(
        !matches!(o, ObserveOutcome::Decided(ref t) if t.appended.is_some()),
        "must never append"
    );
    assert!(runner.record().unwrap().outstanding_root.is_none());
    srv.shutdown().await;
}

/// Read-only: the real Kanban routes of the app-owned `hermes serve`.
#[tokio::test]
async fn live_kanban_port_reads_boards_events_and_a_task() {
    use pp_core::ports::BoardPort;
    use pp_hermes::kanban::KanbanBoardPort;
    if std::env::var("PP_LIVE").is_err() {
        return;
    }
    let srv = HermesServer::spawn("hermes", None, None)
        .await
        .expect("spawn");
    let p = KanbanBoardPort::new(&srv.http_base(), srv.session_token(), None);
    let boards = p.list_boards().await.expect("boards");
    println!("boards: {boards:?}");
    assert!(!boards.is_empty());
    p.set_board(Some(boards[0].clone()));
    let ev = p.tail_after(0, 50).await.expect("tail");
    println!(
        "first page: {} events, ids {:?}..{:?}",
        ev.len(),
        ev.first().map(|e| e.id),
        ev.last().map(|e| e.id)
    );
    assert!(!ev.is_empty());
    assert!(
        ev.windows(2).all(|w| w[0].id < w[1].id),
        "ids strictly ascending"
    );
    let t = p
        .read_task(&ev[0].task_id)
        .await
        .expect("task")
        .expect("exists");
    println!("task {} status={} title={:.50}", t.id, t.status, t.title);
    assert_eq!(
        p.read_task("t_does_not_exist_zz")
            .await
            .expect("404 is not an error"),
        None
    );
    srv.shutdown().await;
}
