use pp_hermes::{HermesServer, RpcClient};
#[tokio::main]
async fn main() {
    let room = std::env::args().nth(1).unwrap();
    let srv = HermesServer::spawn("hermes", None, None).await.unwrap();
    let c = RpcClient::connect(&srv.ws_url()).await.unwrap();
    let mut since = 0;
    let mut kinds = std::collections::BTreeMap::<String, usize>::new();
    loop {
        let p = c.groups_log(&room, since, 200).await.unwrap();
        for e in &p.events {
            *kinds.entry(e.kind.clone()).or_default() += 1
        }
        if !p.has_more {
            println!("latest_seq={} kinds={:?}", p.latest_seq, kinds);
            break;
        }
        since = p.cursor
    }
    srv.shutdown().await;
}
