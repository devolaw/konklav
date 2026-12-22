use pp_hermes::{HermesServer, RpcClient};
use serde_json::{json, Value};
use std::time::Duration;

#[tokio::main]
async fn main() {
    let srv = HermesServer::spawn("hermes", None, None)
        .await
        .expect("spawn");
    let c = RpcClient::connect(&srv.ws_url()).await.expect("connect");
    let r = c
        .call(
            "profiles.list",
            json!({"include_sessions": false}),
            Duration::from_secs(30),
        )
        .await;
    match r {
        Err(e) => println!("profiles.list ERR: {e}"),
        Ok(v) => {
            let profs = v
                .get("profiles")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            println!("profiles: {}", profs.len());
            let def = profs
                .iter()
                .find(|p| p.get("name") == Some(&json!("default")));
            let snap = def
                .and_then(|p| p.get("ui_meta"))
                .and_then(|m| m.get("hermes-bots-groups"));
            match snap {
                None => println!("no hermes-bots-groups mirror on default profile"),
                Some(s) => {
                    println!(
                        "mirror version={:?} updatedAt={:?}",
                        s.get("version"),
                        s.get("updatedAt")
                    );
                    if let Some(rooms) = s.get("rooms").and_then(Value::as_object) {
                        for (k, r) in rooms {
                            println!(
                                "  room key={k} name={:?} members={} log={} omitted={:?}",
                                r.get("name"),
                                r.get("members")
                                    .and_then(Value::as_array)
                                    .map(|a| a.len())
                                    .unwrap_or(0),
                                r.get("log")
                                    .and_then(Value::as_array)
                                    .map(|a| a.len())
                                    .unwrap_or(0),
                                r.get("omitted")
                            );
                        }
                    }
                }
            }
        }
    }
    srv.shutdown().await;
}
