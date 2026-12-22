use pp_hermes::{HermesServer, RpcClient};
use serde_json::json;
use std::time::Duration;

#[tokio::main]
async fn main() {
    let srv = HermesServer::spawn("hermes", None, None)
        .await
        .expect("spawn");
    eprintln!("hermes serve up on port {}", srv.port);
    let c = RpcClient::connect(&srv.ws_url()).await.expect("connect");
    let mut ev = c.subscribe();
    if let Ok(Ok(first)) = tokio::time::timeout(Duration::from_secs(3), ev.recv()).await {
        eprintln!(
            "first server frame: {}",
            first.to_string().chars().take(200).collect::<String>()
        );
    }
    match c
        .call("groups.list", json!({"limit": 20}), Duration::from_secs(20))
        .await
    {
        Ok(v) => println!(
            "groups.list OK: {}",
            serde_json::to_string_pretty(&v).unwrap()
        ),
        Err(e) => println!("groups.list ERR: {e}"),
    }
    srv.shutdown().await;
}
