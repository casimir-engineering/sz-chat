//! Local delivery facts, scoped to a history row. Never infer a past path from current presence.
use super::{intents::Answer, State, Store};
use rusqlite::params;
use serde_json::{json, Value};
use szfriends_core::{
    intents::IntentError,
    store::{OutboxEntry, OutboxKind},
    wire::{tag, Frame, RouteMethod},
};

pub(super) fn install(store: &Store) {
    let _=store.connection().execute_batch("
    CREATE TABLE IF NOT EXISTS message_routes(
      thread TEXT NOT NULL, item TEXT NOT NULL, route TEXT NOT NULL, hops INTEGER, nodes TEXT,
      PRIMARY KEY(thread,item)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS message_nodes(
      seq INTEGER PRIMARY KEY, thread TEXT NOT NULL, item TEXT NOT NULL, node TEXT NOT NULL,
      UNIQUE(thread,item,node));
    CREATE INDEX IF NOT EXISTS route_node_page ON message_nodes(thread,item,seq);
    CREATE TRIGGER IF NOT EXISTS route_nodes_clear AFTER DELETE ON message_routes BEGIN
      DELETE FROM message_nodes WHERE thread=old.thread AND item=old.item;
    END;
    CREATE TRIGGER IF NOT EXISTS route_remove AFTER DELETE ON messages BEGIN
      DELETE FROM message_routes WHERE thread=old.conversation_id AND item=old.item_id;
    END;
    CREATE TRIGGER IF NOT EXISTS route_clear AFTER UPDATE OF body ON messages WHEN new.body IS NULL AND old.body IS NOT NULL BEGIN
      DELETE FROM message_routes WHERE thread=old.conversation_id AND item=old.item_id;
    END;
    CREATE INDEX IF NOT EXISTS radio_pending ON outbox(queued_at,entry_id) WHERE state IN (0,1,2) AND kind IN (1,2,5);");
}

// A group may have thousands of recipients. Append only the new observations
// and read one screen at a time. Existing direct paths fit in the original row.
fn node_page(c: &rusqlite::Connection, thread: &str, item: &str, offset: u32) -> rusqlite::Result<Vec<Value>> {
    let mut q =
        c.prepare("SELECT node FROM message_nodes WHERE thread=?1 AND item=?2 ORDER BY seq LIMIT 33 OFFSET ?3")?;
    let rows = q.query_map(params![thread, item, offset], |r| r.get::<_, String>(0))?;
    Ok(rows.filter_map(|r| serde_json::from_str(&r.ok()?).ok()).collect())
}

pub(super) struct Path {
    pub route: &'static str,
    pub hops: Option<i64>,
    pub nodes: Vec<Value>,
}
// Separate from the author signature. Only the authenticated creator can
// report the incoming leg of a forwarded post. Never relay socket addresses,
// device lists, debug state, or an arbitrary label supplied by another peer.
const TRANSPORTS: [&str; 8] = ["unknown", "lan", "internet", "bluetooth", "relay", "mailbox", "mixed", "p2p_wifi"];
fn ingress(bytes: Option<&[u8]>) -> (&'static str, Option<i64>) {
    match bytes {
        Some([kind, count]) => {
            let name = TRANSPORTS.get(*kind as usize).copied().unwrap_or("unknown");
            let hops = match (name, *count) {
                ("lan" | "internet" | "p2p_wifi", 1) | ("bluetooth", 1..=7) | ("relay", 2..=3) | ("mailbox", 2) => {
                    Some(i64::from(*count))
                }
                _ => None,
            };
            (name, hops)
        }
        _ => ("unknown", None),
    }
}
impl State {
    pub(super) fn group_delivery_frame(&self, entry: &OutboxEntry) -> Option<Frame> {
        let frame = self.store.group_frame(entry).ok()?;
        if !entry.payload.as_deref()?.starts_with(b"[2,\"post\",") {
            return Some(frame);
        }
        let row = self.store.connection().query_row(
            "SELECT r.route,r.hops FROM group_posts p JOIN group_history h USING(gid,sender,mid)
             JOIN message_routes r ON r.thread='g:'||h.gid AND r.item='h'||h.seq
             WHERE p.wire=?1 AND h.token IS NULL AND h.body!=''",
            [&entry.item_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<u8>>(1)?)),
        );
        if let Ok((name, count)) = row {
            if let Some(index) = TRANSPORTS.iter().position(|t| *t == name) {
                return Some(frame.with(tag::GROUP_INGRESS, [index as u8, count.unwrap_or_default()]));
            }
        }
        Some(frame)
    }

    pub(super) fn history_cursor(&self) -> i64 {
        self.store
            .connection()
            .query_row("SELECT coalesce(max(seq),0) FROM group_history", [], |r| r.get(0))
            .unwrap_or(0)
    }
    pub(super) fn mark_group_read(&mut self, req: &Value) -> Answer {
        let bad = || IntentError::new("invalid_field");
        let gid = req["group_id"].as_str().ok_or_else(bad)?;
        let through = match req.get("through_history_id") {
            None => None,
            Some(v) => {
                Some(v.as_str().and_then(|s| s.strip_prefix('h')).and_then(|s| s.parse::<i64>().ok()).ok_or_else(bad)?)
            }
        };
        let c = self.store.connection();
        let seq: Option<i64> = c
            .query_row(
                "SELECT max(seq) FROM group_history WHERE gid=?1 AND (?2 IS NULL OR seq=?2)",
                params![gid, through],
                |row| row.get(0),
            )
            .map_err(|_| bad())?;
        let Some(seq) = seq else {
            return if through.is_some() { Err(bad()) } else { Ok(json!({})) };
        };
        let advanced = c
            .execute(
                "UPDATE meta SET value=?2 WHERE key='groups.read.'||?1 AND CAST(value AS INTEGER)<?2",
                params![gid, seq],
            )
            .map_err(|_| IntentError::new("internal"))?;
        let unread: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM group_history WHERE gid=?1 AND token IS NULL AND body!=''
             AND seq > (SELECT CAST(value AS INTEGER) FROM meta WHERE key='groups.read.'||?1))",
                [gid],
                |row| row.get(0),
            )
            .map_err(|_| IntentError::new("internal"))?;
        if !unread {
            self.notify_read(&format!("group:{gid}"));
        }
        if advanced > 0 {
            self.changed();
        }
        Ok(json!({}))
    }
    pub(super) fn message_info(&self, req: &Value) -> Answer {
        let bad = || IntentError::new("invalid_field");
        let id = req["message_id"].as_str().ok_or_else(bad)?;
        let key = match (req["conversation_id"].as_str(), req["group_id"].as_str()) {
            (Some(c), None) if !c.starts_with("g:") => c.to_owned(),
            (None, Some(g)) if id.starts_with('h') => format!("g:{g}"),
            _ => return Err(bad()),
        };
        let row = self.store.connection().query_row(
            "SELECT route,hops,nodes FROM message_routes WHERE thread=?1 AND item=?2",
            params![key, id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<String>>(2)?)),
        );
        let Ok((route, hops, nodes)) = row else { return Ok(json!({"route":"unknown"})) };
        let mut result = match route.split_once('/') {
            Some((first, last)) => json!({"prior_route":first,"route":last}),
            None => json!({"route":route}),
        };
        if let Some(h) = hops {
            result["hops"] = json!(h);
        }
        if self.mesh.settings.debug {
            let offset = match req.get("offset") {
                None => 0u32,
                Some(v) => u32::try_from(v.as_u64().ok_or_else(bad)?).map_err(|_| bad())?,
            };
            let mut page = if let Some(nodes) = nodes {
                serde_json::from_str::<Vec<Value>>(&nodes)
                    .unwrap_or_default()
                    .into_iter()
                    .skip(offset as usize)
                    .take(33)
                    .collect()
            } else {
                node_page(self.store.connection(), &key, id, offset).map_err(|_| IntentError::new("internal"))?
            };
            if page.len() > 32 {
                page.truncate(32);
                result["next_offset"] = json!(u64::from(offset) + 32);
            }
            if !page.is_empty() {
                result["nodes"] = Value::Array(page);
            }
        }
        Ok(result)
    }
    pub(super) fn path_node(&self, device: &[u8; 32]) -> Value {
        let mut node = json!({"address":hex::encode(device)});
        if *device == self.identity.public_key() {
            node["name"] = json!("You");
        } else {
            let root = szfriends_core::store::devices::root_for_device(self.store.connection(), device)
                .ok()
                .flatten()
                .unwrap_or(*device);
            if let Ok(Some(p)) = self.store.person_with_identity_key(&root) {
                node["name"] = json!(p.name.or(p.friends_id));
            }
        }
        node
    }
    pub(super) fn session_path(&self, link: u64, outgoing: bool) -> Option<Path> {
        let s = self.sessions.map.get(&link)?;
        let (mut route, mut hops) = match s.channel.initiator_route() {
            RouteMethod::None => return None,
            RouteMethod::Lan => ("lan", Some(1)),
            RouteMethod::PeerToPeerWifi => ("p2p_wifi", Some(1)),
            RouteMethod::Internet => ("internet", Some(1)),
            RouteMethod::Relay => ("relay", None),
            RouteMethod::Bluetooth => ("bluetooth", Some(1)),
        };
        let mut selected = s.meta.destinations.as_ref().map(|watch| (watch.0)()).unwrap_or_default();
        let quic = s.meta.iroh_peer.is_some();
        let via = selected.iter().filter(|(relay, _)| *relay).count();
        if via > 0 {
            if quic && selected.len() > 1 {
                (route, hops) = ("mixed", None);
            } else {
                (route, hops) = ("relay", Some(1 + via as i64));
            }
        } else if quic && !selected.is_empty() {
            // A QUIC connection can migrate after the handshake. Use the same
            // selected socket classification as the connection indicators.
            let mut routes = selected.iter().filter_map(|(_, address)| {
                let at = address.parse().ok()?;
                Some(match self.path_route(Some(at)) {
                    RouteMethod::Lan => "lan",
                    RouteMethod::PeerToPeerWifi => "p2p_wifi",
                    _ => "internet",
                })
            });
            if let Some(first) = routes.next() {
                route = if routes.any(|other| other != first) { "mixed" } else { first };
                hops = Some(1);
            }
        } else if !selected.is_empty() && route == "relay" {
            (route, hops) = ("internet", Some(1));
        }
        let mut nodes = Vec::new();
        if self.mesh.settings.debug {
            let mut peer = self.path_node(s.channel.remote_identity()?);
            let mut info = s.meta.transport.unwrap_or(if quic { "QUIC" } else { "ICE" }).to_string();
            if s.meta.destinations.is_none() {
                // Only TCP watchers are observational here. Calling the voice
                // watcher on ICE would pin a call and disable TURN fallback.
                let addr = s
                    .meta
                    .voice_path
                    .as_ref()
                    .and_then(|watch| (watch.0)())
                    .map(|a| a.to_string())
                    .or_else(|| s.meta.endpoint.as_ref().map(|(_, a)| a.clone()));
                if let Some(addr) = addr {
                    selected.push((false, addr));
                }
            }
            nodes.push(self.path_node(&self.identity.public_key()));
            for (relay, addr) in selected {
                if !relay {
                    info.push_str(&format!(" · {addr}"));
                    continue;
                }
                let mut node = json!({"address":addr,"info":if quic {"QUIC relay"} else {"TURN"}});
                #[cfg(feature = "online")]
                if let Some(host) = self.online.as_ref().and_then(|o| {
                    o.list.entries.iter().find(|e| {
                        e.iroh_relays
                            .iter()
                            .chain(e.iroh_relay.iter())
                            .any(|url| url.trim_end_matches('/') == addr.trim_end_matches('/'))
                    })
                }) {
                    node["name"] = json!(host.id);
                }
                nodes.push(node);
            }
            peer["info"] = json!(info);
            nodes.push(peer);
            if !outgoing {
                nodes.reverse();
            }
        }
        Some(Path { route, hops, nodes })
    }
    pub(super) fn live_path(&self, id: u64, conv: &str, item: &str, outgoing: bool) {
        if let Some(p) = self.session_path(id, outgoing) {
            self.record_path(conv, item, p)
        }
    }
    pub(super) fn record_path(&self, conv: &str, item: &str, path: Path) {
        let nodes = if self.mesh.settings.debug && !path.nodes.is_empty() {
            serde_json::to_string(&path.nodes).ok()
        } else {
            None
        };
        let _ = self.store.connection().execute(
            "INSERT OR IGNORE INTO message_routes(thread,item,route,hops,nodes)
             SELECT ?1,?2,?3,?4,?5 WHERE EXISTS(SELECT 1 FROM messages WHERE conversation_id=?1 AND item_id=?2)",
            params![conv, item, path.route, path.hops, nodes],
        );
    }

    pub(super) fn record_sent_path(&self, entry: &OutboxEntry, path: Path) {
        let Some(item) = entry.item_id.as_deref() else { return };
        if entry.kind != OutboxKind::Group {
            if matches!(entry.kind, OutboxKind::Message | OutboxKind::Offer) {
                self.record_path(&entry.conversation_id, item, path);
            }
            return;
        }
        let Some(payload) = entry.payload.as_deref() else { return };
        let Ok(event) = serde_json::from_slice::<Value>(payload) else { return };
        if !matches!((event[0].as_u64(), event[1].as_str()), (Some(1), Some("text")) | (Some(2), Some("post"))) {
            return;
        }
        let Some(gid) = event[2].as_str() else { return };
        // A creator also forwards other members' posts. Only local posts use their own mid as wire id.
        let Ok(seq) = self.store.connection().query_row(
            "SELECT seq FROM group_history WHERE gid=?1 AND sender=?2 AND mid=?3 AND token IS NOT NULL AND body!=''",
            params![gid, self.identity.public_key(), item],
            |row| row.get::<_, i64>(0),
        ) else {
            return;
        };
        self.save_group_path(gid, seq, path, None);
    }

    pub(super) fn record_group_path(&self, before: i64, path: Option<Path>, device: &[u8; 32], frame: &Frame) {
        let Some(mut path) = path else { return };
        let Ok((seq, gid)) = self.store.connection().query_row(
            "SELECT seq,gid FROM group_history WHERE seq>?1 AND token IS NULL AND body!='' ORDER BY seq LIMIT 1",
            [before],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        ) else {
            return;
        };
        let mut prior = None;
        if let Some(event) = frame.get(tag::GROUP).and_then(|b| serde_json::from_slice::<Value>(b).ok()) {
            // The store has already checked group membership, authenticated the
            // creator and verified both author identity and alias against the post.
            if event[0] == 2 && event[1] == "text" && event[4] != hex::encode(device) {
                let (method, count) = ingress(frame.get(tag::GROUP_INGRESS));
                prior = Some(method);
                path.hops = count.zip(path.hops).map(|(a, b)| a + b);
                if self.mesh.settings.debug {
                    path.nodes.insert(0, json!({"name":event[5],"address":event[4],"info":"Author"}));
                    if let Some(n) = count {
                        for i in 1..n {
                            path.nodes.insert(i as usize, json!({"info":format!("Relay {i} · details unavailable")}));
                        }
                    }
                }
            }
        }
        self.save_group_path(&gid, seq, path, prior);
    }

    fn save_group_path(&self, gid: &str, seq: i64, path: Path, prior: Option<&str>) {
        let c = self.store.connection();
        // Group tables are created lazily, after the helper starts on a fresh profile.
        if c.execute_batch(
            "CREATE TRIGGER IF NOT EXISTS group_route_clear AFTER UPDATE OF body ON group_history WHEN new.body='' BEGIN
               DELETE FROM message_routes WHERE thread='g:'||old.gid AND item='h'||old.seq; END;
             CREATE TRIGGER IF NOT EXISTS group_route_remove AFTER DELETE ON group_history BEGIN
               DELETE FROM message_routes WHERE thread='g:'||old.gid AND item='h'||old.seq; END;"
        ).is_err() { return; }
        let thread = format!("g:{gid}");
        let item = format!("h{seq}");
        let route = prior.map(|p| format!("{p}/{}", path.route));
        let changed = c.execute(
            "INSERT INTO message_routes(thread,item,route,hops) VALUES(?1,?2,?3,?4)
             ON CONFLICT(thread,item) DO UPDATE SET
               route=CASE WHEN route=excluded.route THEN route ELSE 'mixed' END,
               hops=CASE WHEN hops=excluded.hops THEN hops END
             WHERE route!=excluded.route OR hops IS NOT excluded.hops",
            params![thread, item, route.as_deref().unwrap_or(path.route), path.hops],
        );
        if changed.is_err() || !self.mesh.settings.debug || path.nodes.is_empty() {
            return;
        }
        if let Ok(mut insert) = c.prepare("INSERT OR IGNORE INTO message_nodes(thread,item,node) VALUES(?1,?2,?3)") {
            for node in path.nodes {
                let _ = insert.execute(params![thread, item, node.to_string()]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ingress_never_guesses_or_trusts_an_unbounded_count() {
        assert_eq!(ingress(None), ("unknown", None));
        assert_eq!(ingress(Some(&[7, 1])), ("p2p_wifi", Some(1)));
        assert_eq!(ingress(Some(&[255, 1])), ("unknown", None));
        assert_eq!(ingress(Some(&[3, 255])), ("bluetooth", None));
        assert_eq!(ingress(Some(&[3, 7])), ("bluetooth", Some(7)));
        assert_eq!(ingress(Some(&[5, 1])), ("mailbox", None));
        assert_eq!(ingress(Some(&[5, 2])), ("mailbox", Some(2)));
    }
    #[test]
    fn all_debug_nodes_in_delivery_order_and_cascade_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        install(&store);
        let c = store.connection();
        c.execute("INSERT INTO message_routes VALUES('g:abc','h5','lan',1,NULL)", []).unwrap();
        for n in 0..113 {
            let row = json!({"name":n.to_string()}).to_string();
            for _ in 0..2 {
                c.execute("INSERT OR IGNORE INTO message_nodes(thread,item,node) VALUES('g:abc','h5',?1)", [&row])
                    .unwrap();
            }
        }
        let mut all = vec![];
        for offset in [0, 32, 64, 96] {
            let page = node_page(c, "g:abc", "h5", offset).unwrap();
            assert_eq!(page.len(), if offset < 96 { 33 } else { 17 });
            all.extend(page.into_iter().take(32));
        }
        assert_eq!(all, (0..113).map(|n| json!({"name":n.to_string()})).collect::<Vec<_>>());
        c.execute("DELETE FROM message_routes", []).unwrap();
        assert!(node_page(c, "g:abc", "h5", 0).unwrap().is_empty());
    }
}
