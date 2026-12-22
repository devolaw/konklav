//! WRITE (owner-approved, one room): create the hosted throwaway room used to test M4 sends.
//! Usage: cargo run -p pp-hermes --example create_room -- <room_id> "<name>" id:profile:handle:Display ...
use pp_hermes::groups::RoomMemberSpec;
use pp_hermes::{HermesServer, RpcClient};

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        eprintln!(
            "usage: create_room <room_id> <name> <member>...   member = id:profile:handle:Display"
        );
        std::process::exit(2);
    }
    let members: Vec<RoomMemberSpec> = a[2..]
        .iter()
        .map(|m| {
            let p: Vec<&str> = m.splitn(4, ':').collect();
            RoomMemberSpec {
                member_id: p[0].into(),
                profile: p[1].into(),
                handle: p[2].into(),
                display_name: p.get(3).unwrap_or(&"").to_string(),
            }
        })
        .collect();
    let srv = HermesServer::spawn("hermes", None, None)
        .await
        .expect("spawn");
    let c = RpcClient::connect(&srv.ws_url()).await.expect("connect");
    match c.groups_create(&a[0], &a[1], &members).await {
        Ok(r) => println!(
            "created/exists: {} ({}) members={} epoch={} latest_seq={:?}",
            r.name,
            r.room_id,
            r.members.len(),
            r.authority_epoch,
            r.latest_seq
        ),
        Err(e) => {
            println!("FAILED: {e}");
            srv.shutdown().await;
            std::process::exit(1);
        }
    }
    srv.shutdown().await;
}
