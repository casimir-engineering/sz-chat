//! Test an explicitly named relay with two ephemeral endpoints and no direct IP transport.
use iroh::{endpoint::presets, Endpoint, EndpointAddr, RelayMode, RelayUrl};
use std::time::Duration;

async fn check(url: RelayUrl) {
    const PROTO: &[u8] = b"szfriends/relay-check/1";
    let endpoint = || {
        Endpoint::builder(presets::Minimal)
            .clear_ip_transports()
            .relay_mode(RelayMode::custom([url.clone()]))
            .alpns(vec![PROTO.to_vec()])
            .bind()
    };
    let server = endpoint().await.unwrap();
    let client = endpoint().await.unwrap();
    server.online().await;
    client.online().await;
    let addr = EndpointAddr::new(server.id()).with_relay_url(url.clone());
    let task = tokio::spawn(async move {
        let conn = server.accept().await.unwrap().await.unwrap();
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        let bytes = recv.read_to_end(8192).await.unwrap();
        send.write_all(&bytes).await.unwrap();
        send.finish().unwrap();
        conn.closed().await;
        server.close().await;
    });
    let conn = client.connect(addr, PROTO).await.unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let bytes = vec![23; 8192];
    send.write_all(&bytes).await.unwrap();
    send.finish().unwrap();
    assert_eq!(recv.read_to_end(8192).await.unwrap(), bytes);
    conn.close(0u32.into(), b"done");
    client.close().await;
    task.await.unwrap();
    println!("Verified 8192 byte relay-only round trip through {url}");
}
fn main() {
    let url = std::env::args().nth(1).expect("relay URL").parse().expect("valid relay URL");
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        tokio::time::timeout(Duration::from_secs(35), check(url)).await.expect("relay timeout");
    });
}
