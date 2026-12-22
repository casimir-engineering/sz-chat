use super::*;
use crate::nearby::{dnssd::DnsSd, platform::PlatformDnsSd, Event, Sink};
use serde_json::json;
use szfriends_core::wire::RouteMethod;

struct Offline(Arc<Shared>);
impl PlatformDiscovery for Offline {
    fn register(&self, _: &str, _: &str, _: u16, _: &[(String, String)]) -> io::Result<()> {
        Ok(())
    }

    fn unregister(&self, _: &str) {}

    fn browse(&self, _: &str, reports: Reports) -> io::Result<()> {
        *lock(&self.0.reports) = Some(reports);
        Ok(())
    }

    fn stop(&self) {}
}

#[test]
fn only_native_tcp_reports_provide_direct_media_paths() {
    let shared = Arc::new(Shared::default());
    let (sender, events) = channel();
    let sink: Arc<Sink> = Arc::new(Box::new(move |event| sender.send(event).unwrap()));
    let mut discovery = PlatformDnsSd::new(Arc::new(Offline(shared.clone())), "_test._tcp", Some(sink));
    discovery.browse(Box::new(|_| {})).unwrap();
    discovery.register("mine", 0, &[]).unwrap();

    shared.network_report(kind::NET_OPENED, 1, "", json!({"stream":20,"ip":"127.0.0.1","port":4000}));
    let Event::Dialed { dial: 1, stream: Some(LinkStream::Platform(outgoing)) } = events.try_recv().unwrap() else {
        panic!("missing outbound connection");
    };
    assert!(outgoing.direct_tcp);
    assert_eq!(outgoing.peer_addr.unwrap(), "127.0.0.1:4000".parse::<SocketAddr>().unwrap());

    shared.network_report(
        kind::NET_ACCEPTED,
        21,
        "",
        json!({"name":"mine","ip":"fe80::1","scope":7,"port":4001,"p2p":true}),
    );
    let Event::Accepted { stream: LinkStream::Platform(incoming), route, .. } = events.try_recv().unwrap() else {
        panic!("missing inbound connection");
    };
    assert!(incoming.direct_tcp);
    assert_eq!(route, RouteMethod::PeerToPeerWifi);
    assert_eq!(incoming.peer_addr.unwrap(), "[fe80::1%7]:4001".parse::<SocketAddr>().unwrap());

    // A known device's second dial can be racing iroh. Only the TCP result qualifies.
    let (tx, rx) = channel();
    lock(&shared.raced).insert(2, tx);
    shared.network_report(kind::NET_OPENED, 2, "", json!({"stream":22,"ip":"::1","port":4002}));
    let (false, Some(LinkStream::Platform(winner))) = rx.try_recv().unwrap() else {
        panic!("missing raced TCP connection");
    };
    assert_eq!(winner.peer_addr.unwrap(), "[::1]:4002".parse::<SocketAddr>().unwrap());
    assert!(winner.direct_tcp);
    assert!(events.try_recv().is_err());
    assert!(!lock(&shared.raced).contains_key(&2));

    for (i, ip) in ["", "fe80::1", "not.an.ip", "0.0.0.0", "ff02::1"].into_iter().enumerate() {
        let tcp_only = shared.network_stream(30 + i as u64, &json!({"ip":ip}));
        assert!(tcp_only.direct_tcp);
        assert_eq!(tcp_only.peer_addr, None);
    }
    let radio = shared.stream(40);
    assert!(!radio.direct_tcp);
    assert!(radio.peer_addr.is_none());
}
