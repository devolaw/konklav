use pp_hermes::{HermesServer, RpcClient};
#[tokio::main]
async fn main() {
    let room = std::env::args().nth(1).unwrap();
    let srv = HermesServer::spawn("hermes", None, None).await.unwrap();
    let c = RpcClient::connect(&srv.ws_url()).await.unwrap();
    let p = c.groups_log(&room, 0, 500).await.unwrap();
    for e in p
        .events
        .iter()
        .filter(|e| e.kind == "message.user" && e.seq > 20)
    {
        println!(
            "seq {} :: {}\n",
            e.seq,
            e.payload.get("text").and_then(|t| t.as_str()).unwrap_or("")
        );
    }
    srv.shutdown().await;
}
