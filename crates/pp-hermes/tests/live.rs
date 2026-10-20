//! Live read-only check against the local Hermes. Run: PP_LIVE=1 cargo test -p pp-hermes --test live -- --nocapture
use pp_hermes::{groups, HermesServer, RpcClient};

#[tokio::test]
async fn live_reads_hosted_rooms_mirror_and_log() {
    if std::env::var("PP_LIVE").is_err() {
        eprintln!("skipped (set PP_LIVE=1)");
        return;
    }
    let srv = HermesServer::spawn("hermes", None, None).await.expect("spawn");
    let c = RpcClient::connect(&srv.ws_url()).await.expect("connect");

    let hosted = c.groups_list().await.expect("groups.list");
    let mirror = c.bot_group_mirror().await.expect("mirror");
    let sums = groups::summaries(&hosted, &mirror);
    for s in &sums {
        println!("{:?} {} members={} omitted={:?}", s.source, s.name, s.members, s.omitted);
    }
    assert!(!sums.is_empty());

    // read one hosted room's log (paged), never write
    if let Some(r) = hosted.iter().find(|r| r.disbanded_at.is_none()) {
        let mut since = 0;
        let mut n = 0usize;
        loop {
            let p = c.groups_log(&r.room_id, since, 200).await.expect("groups.log");
            n += groups::lines_from_events(&p.events).len();
            if !p.has_more || p.cursor <= since { break; }
            since = p.cursor;
        }
        println!("hosted room {:?}: {n} transcript lines", r.name);
    }
    // mirror transcript for the throwaway room
    if let Some((_, r)) = mirror.rooms.iter().find(|(_, r)| r.name.as_deref() == Some("Patch Parliament Throwaway Room")) {
        let l = groups::lines_from_mirror(r);
        println!("throwaway mirror: {} lines", l.len());
        assert_eq!(l.len(), r.log.len());
    }
    srv.shutdown().await;
}
