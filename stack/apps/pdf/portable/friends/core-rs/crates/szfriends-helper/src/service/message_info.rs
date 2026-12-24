//! Local delivery facts, scoped to a history row. Never infer a past path from current presence.
use super::{intents::Answer, State, Store};
use rusqlite::params;
use serde_json::{json, Value};
use szfriends_core::{
    intents::IntentError,
    store::{OutboxEntry, OutboxKind},
    wire::RouteMethod,
};

// The only stored observations are a closed transport class, a local hop
// count and whether the sender was forwarding a signed group post. No
// diagnostic data, opaque node JSON or peer-derived labels belong here.
pub(super) fn install(store: &Store) -> rusqlite::Result<()> {
    let db = store.connection();
    let legacy: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='message_routes')",
        [],
        |r| r.get(0),
    )?;
    let old_delete: i64 = db.query_row("PRAGMA secure_delete", [], |r| r.get(0))?;
    if legacy {
        db.execute_batch("PRAGMA secure_delete=ON")?;
    }
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("
        CREATE TABLE IF NOT EXISTS delivery_summary(
          thread TEXT NOT NULL, item TEXT NOT NULL,
          route TEXT NOT NULL CHECK(route IN ('lan','p2p_wifi','internet','bluetooth','relay','mailbox','mixed')),
          hops INTEGER CHECK(hops BETWEEN 1 AND 7), forwarded INTEGER NOT NULL DEFAULT 0 CHECK(forwarded IN (0,1)),
          PRIMARY KEY(thread,item)) WITHOUT ROWID;
        DROP TRIGGER IF EXISTS route_nodes_clear;
        DROP TABLE IF EXISTS message_nodes;
        CREATE TRIGGER IF NOT EXISTS delivery_remove AFTER DELETE ON messages BEGIN
          DELETE FROM delivery_summary WHERE thread=old.conversation_id AND item=old.item_id;
        END;
        CREATE TRIGGER IF NOT EXISTS delivery_clear AFTER UPDATE OF body ON messages WHEN new.body IS NULL AND old.body IS NOT NULL BEGIN
          DELETE FROM delivery_summary WHERE thread=old.conversation_id AND item=old.item_id;
        END;
        CREATE INDEX IF NOT EXISTS radio_pending ON outbox(queued_at,entry_id) WHERE state IN (0,1,2) AND kind IN (1,2,5);")?;
    if legacy {
        // Migrate only known classes. Discard the previous sender's transport
        // and combined count even if debug mode was enabled before upgrading.
        tx.execute_batch(
            "
            DROP TRIGGER IF EXISTS route_remove;
            DROP TRIGGER IF EXISTS route_clear;
            DROP TRIGGER IF EXISTS group_route_clear;
            DROP TRIGGER IF EXISTS group_route_remove;
            INSERT OR IGNORE INTO delivery_summary(thread,item,route,hops,forwarded)
            SELECT thread,item,substr(route,instr(route,'/')+1),
                   CASE WHEN instr(route,'/')=0 AND typeof(hops)='integer' AND hops BETWEEN 1 AND 7 THEN hops END,
                   instr(route,'/')>0 FROM message_routes;
            DROP TABLE message_routes;",
        )?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='group_history')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            tx.execute_batch(GROUP_CLEANUP)?;
        }
    }
    tx.commit()?;
    if legacy {
        db.pragma_update(None, "secure_delete", old_delete)?;
        // An existing reader may temporarily pin the old log. SQLite keeps
        // the deletion committed in that case and checkpoints again on close.
        let _ = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }
    Ok(())
}

const GROUP_CLEANUP: &str = "
    CREATE TRIGGER IF NOT EXISTS group_delivery_clear AFTER UPDATE OF body ON group_history WHEN new.body='' BEGIN
       DELETE FROM delivery_summary WHERE thread='g:'||old.gid AND item='h'||old.seq; END;
    CREATE TRIGGER IF NOT EXISTS group_delivery_remove AFTER DELETE ON group_history BEGIN
       DELETE FROM delivery_summary WHERE thread='g:'||old.gid AND item='h'||old.seq; END;";

pub(super) struct Path {
    pub route: &'static str,
    pub hops: Option<i64>,
}

// Allowlist again at the IPC boundary, even for corrupted/older databases.
// Debug mode never changes the shape or content of the answer.
fn summary(c: &rusqlite::Connection, thread: &str, id: &str) -> Value {
    let row = c.query_row(
        "SELECT route,hops,forwarded FROM delivery_summary WHERE thread=?1 AND item=?2",
        params![thread, id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, bool>(2)?)),
    );
    let Ok((route, hops, forwarded)) = row else { return json!({"route":"unknown"}) };
    let valid = match route.as_str() {
        "lan" | "p2p_wifi" | "internet" => 1..=1,
        "bluetooth" => 1..=7,
        "mailbox" => 2..=2,
        "relay" => 2..=3,
        "mixed" => 1..=7,
        _ => return json!({"route":"unknown"}),
    };
    let mut result = json!({"route":route});
    if forwarded {
        result["forwarded"] = json!(true);
    } else if let Some(n) = hops.filter(|n| valid.contains(n)) {
        result["hops"] = json!(n);
    }
    result
}

impl State {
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
                "SELECT EXISTS(SELECT 1 FROM group_history WHERE gid=?1 AND token IS NULL AND body NOT IN('',char(0))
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
        Ok(summary(self.store.connection(), &key, id))
    }
    pub(super) fn session_path(&self, link: u64) -> Option<Path> {
        let s = self.sessions.map.get(&link)?;
        let (mut route, mut hops) = match s.channel.initiator_route() {
            RouteMethod::None => return None,
            RouteMethod::Lan => ("lan", Some(1)),
            RouteMethod::PeerToPeerWifi => ("p2p_wifi", Some(1)),
            RouteMethod::Internet => ("internet", Some(1)),
            RouteMethod::Relay => ("relay", None),
            RouteMethod::Bluetooth => ("bluetooth", Some(1)),
        };
        let selected = s.meta.destinations.as_ref().map(|watch| (watch.0)()).unwrap_or_default();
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
        Some(Path { route, hops })
    }
    pub(super) fn live_path(&self, id: u64, conv: &str, item: &str) {
        if let Some(p) = self.session_path(id) {
            self.record_path(conv, item, p)
        }
    }
    pub(super) fn record_path(&self, conv: &str, item: &str, path: Path) {
        let _ = self.store.connection().execute(
            "INSERT OR IGNORE INTO delivery_summary(thread,item,route,hops)
             SELECT ?1,?2,?3,?4 WHERE EXISTS(SELECT 1 FROM messages WHERE conversation_id=?1 AND item_id=?2)",
            params![conv, item, path.route, path.hops],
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
        self.save_group_path(gid, seq, path, false);
    }

    pub(super) fn record_group_path(&self, before: i64, path: Option<Path>, device: &[u8; 32]) {
        let Some(path) = path else { return };
        // Compare locally against the authenticated peer only after the store
        // verified the author. Never ask the creator for the original route.
        let Ok((seq, gid, forwarded)) = self.store.connection().query_row(
            "SELECT seq,gid,sender!=?2 FROM group_history WHERE seq>?1 AND token IS NULL AND body!='' ORDER BY seq LIMIT 1",
            params![before,device],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?,row.get::<_,bool>(2)?)),
        ) else { return };
        self.save_group_path(&gid, seq, path, forwarded);
    }

    fn save_group_path(&self, gid: &str, seq: i64, path: Path, forwarded: bool) {
        let c = self.store.connection();
        if c.execute_batch(GROUP_CLEANUP).is_err() {
            return;
        }
        let hops = if forwarded { None } else { path.hops };
        let _ = c.execute(
            "INSERT INTO delivery_summary(thread,item,route,hops,forwarded) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(thread,item) DO UPDATE SET
               route=CASE WHEN route=excluded.route THEN route ELSE 'mixed' END,
               hops=CASE WHEN hops=excluded.hops THEN hops END
             WHERE route!=excluded.route OR hops IS NOT excluded.hops",
            params![format!("g:{gid}"), format!("h{seq}"), path.route, hops, forwarded],
        );
    }
}

#[cfg(all(test, feature = "online"))]
mod tests {
    use super::*;

    #[test]
    fn upgrade_erases_legacy_nodes_and_limits_local_summary() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let c = store.connection();
        c.execute_batch(
            "CREATE TABLE message_routes(thread TEXT,item TEXT,route TEXT,hops INTEGER,nodes TEXT);
             CREATE TABLE message_nodes(node TEXT);
             INSERT INTO message_nodes VALUES('synthetic-private-node');
             INSERT INTO message_routes VALUES
               ('a','1','lan',1,'synthetic-private-node'),
               ('a','2','bluetooth/lan',4,'synthetic-private-node'),
               ('a','3','synthetic-private-node',1,NULL);",
        )
        .unwrap();
        install(&store).unwrap();
        install(&store).unwrap();
        assert_eq!(summary(c, "a", "1"), json!({"route":"lan","hops":1}));
        assert_eq!(summary(c, "a", "2"), json!({"route":"lan","forwarded":true}));
        assert_eq!(summary(c, "a", "3"), json!({"route":"unknown"}));
        let count: i64 = c
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name IN ('message_nodes','message_routes')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
        c.execute_batch(
            "PRAGMA ignore_check_constraints=ON;
             INSERT INTO delivery_summary VALUES ('a','4','synthetic-private-node',1,0),
               ('a','5','lan',999,0), ('a','6','bluetooth',3,1);",
        )
        .unwrap();
        assert_eq!(summary(c, "a", "4"), json!({"route":"unknown"}));
        assert_eq!(summary(c, "a", "5"), json!({"route":"lan"}));
        assert_eq!(summary(c, "a", "6"), json!({"route":"bluetooth","forwarded":true}));
    }

    #[test]
    fn discard_legacy_group_transport_on_decode_and_refuse_to_send_it() {
        use szfriends_core::wire::{tag, Frame, FrameType};
        let frame = Frame::new(FrameType::Message)
            .with(tag::ID, [42u8; 16])
            .with(tag::SENT_AT, [0u8; 8])
            .with(tag::GROUP, b"[]".to_vec());
        let good = frame.encode().unwrap();
        let mut old = good.clone();
        old.extend_from_slice(&[61, 0, 2, 3, 1]);
        assert_eq!(Frame::decode(&old).unwrap().encode().unwrap(), good);
        assert!(frame.with(61, [3u8, 1]).encode().is_err());
    }
}
