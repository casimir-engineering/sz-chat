//! Photos, voice messages and, on Wi-Fi, videos from friends that come by themselves, each up to a size the person
//! chooses for mobile data and for Wi-Fi. Decided once, when an offer is new: what waited, was declined or was deleted
//! here never comes back by itself. "Accept all files" of one friend stands above this, on or off.

use rusqlite::params;
use serde_json::{json, Value};
use szfriends_core::intents::IntentError;
use szfriends_core::presentation::{kind_of_file, Audience, AutoFilesFacts, SnapshotBuilder, AUTO_FILES};
use szfriends_core::store::sync_log::{set_state, state};
use szfriends_core::store::{linked, unix_now, Person, Relation, TransferRecord, TransferState};
use szfriends_core::wire::status::flag;

use super::intents::Answer;
use super::State;

const SETTING: &str = "auto_files";
/// An app here has the two choices and draws a photo that waits. Remembered, as a phone may be woken without its app.
const KNOWN: &str = "auto_files_known";
const MB: u64 = 1_000_000;
/// The sizes the settings offer; 0 is never.
const MOBILE: [u32; 6] = [0, 1, 5, 10, 25, 50];
const WIFI: [u32; 6] = [0, 10, 25, 50, 100, 200];
const AT_FIRST: (u32, u32) = (10, 50);

/// What one friend, and all of them on mobile data, may send by themselves in a day.
const DAY: f64 = 86_400.0;
const FILES_A_DAY: i64 = 200;
const MOBILE_A_DAY: u64 = 100 * MB;
const WIFI_A_DAY: u64 = 1_000 * MB;
const ALL_MOBILE_A_DAY: u64 = 200 * MB;
/// What has to stay free on this device.
const KEEP_FREE: u64 = 2_000 * MB;

const TABLE: &str = "CREATE TABLE IF NOT EXISTS auto_files(
  transfer_id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL, at REAL NOT NULL, bytes INTEGER NOT NULL, mobile INTEGER NOT NULL)";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Network {
    /// Mobile data, or a Wi-Fi the phone calls metered.
    Mobile,
    Wifi,
    /// Roaming, data saver, low data mode.
    Limited,
}

impl State {
    fn auto_sizes(&self) -> (u32, u32) {
        let Ok(rusqlite::types::Value::Text(text)) = state(self.store.connection(), SETTING) else { return AT_FIRST };
        let both = text.split_once('/').and_then(|(m, w)| Some((m.parse().ok()?, w.parse().ok()?)));
        both.unwrap_or(AT_FIRST)
    }

    /// An app introduced itself.
    pub(super) fn auto_files_app(&self, audience: &Audience) {
        if audience.has(AUTO_FILES) && !self.auto_files_known() {
            let _ = set_state(self.store.connection(), KNOWN, 1.into());
        }
    }

    /// Without such an app every file waits, as before.
    pub(super) fn auto_files_known(&self) -> bool {
        matches!(state(self.store.connection(), KNOWN), Ok(rusqlite::types::Value::Integer(1)))
    }

    pub(super) fn auto_files_view(&self, builder: &SnapshotBuilder, settings: &mut Value) {
        if self.auto_files_known() {
            let (mobile, wifi) = self.auto_sizes();
            let conn = self.store.connection();
            let linked = conn.prepare("SELECT 1 FROM szp_apps WHERE linked=1").and_then(|mut q| q.exists([])).unwrap_or(false);
            let facts = AutoFilesFacts { mobile, wifi, mobile_choices: &MOBILE, wifi_choices: &WIFI, linked };
            settings["auto_files"] = builder.auto_files(facts);
        }
    }

    /// The person switched "accept files" of a friend. Off counts for photos too, on all of the person's devices.
    pub(super) fn files_switched(&self, person: &Person, on: bool) {
        let Some(friend) = person.identity_key else { return };
        let conn = self.store.connection();
        if !on || linked::refuses_files(conn, &friend) {
            let _ = linked::set_refuses_files(conn, &friend, !on);
        }
    }

    pub(super) fn set_auto_files(&mut self, req: &Value) -> Answer {
        let (mut mobile, mut wifi) = self.auto_sizes();
        for (name, choices, held) in [("mobile_mb", MOBILE, &mut mobile), ("wifi_mb", WIFI, &mut wifi)] {
            if req[name].is_null() {
                continue;
            }
            let chosen = req[name].as_u64().and_then(|n| choices.iter().find(|c| u64::from(**c) == n));
            *held = *chosen.ok_or_else(|| IntentError::field("invalid_field", name))?;
        }
        set_state(self.store.connection(), SETTING, format!("{mobile}/{wifi}").into())
            .map_err(|_| IntentError::new("internal"))?;
        self.changed();
        Ok(json!({}))
    }

    /// A throwaway profile plays a network, as it plays a full disk (`room.rs`).
    fn played_network(&self) -> String {
        if std::env::var_os(crate::state::ENV_STATE_DIR).is_none() {
            return String::new();
        }
        std::fs::read_to_string(self.store.state_dir().join("test-network")).unwrap_or_default()
    }

    fn network_now(&self) -> Network {
        match self.played_network().trim() {
            "mobile" => return Network::Mobile,
            "limited" => return Network::Limited,
            _ => {}
        }
        let platform = &self.routes.platform;
        let local = &self.routes.local;
        let cellular = local.has(flag::CELLULAR) && !local.has(flag::WIFI) && !local.has(flag::ETHERNET);
        if platform.limited == Some(true) {
            Network::Limited
        } else if cellular || platform.default_cellular == Some(true) || platform.metered == Some(true) {
            Network::Mobile
        } else {
            Network::Wifi
        }
    }

    /// A friend's new offer is taken without asking where the person's choice of sizes allows it. Whether it was.
    pub(super) fn come_by_itself(&mut self, record: &TransferRecord) -> bool {
        let person = self.store.person_with_conversation(&record.conversation_id).ok().flatten();
        let takes = record.state == TransferState::WaitingForYou
            && self.auto_files_known()
            && person.is_some_and(|person| self.may_come(&person, record));
        takes && self.take_by_itself(record)
    }

    fn may_come(&self, person: &Person, record: &TransferRecord) -> bool {
        let conn = self.store.connection();
        let off = person.identity_key.is_none_or(|root| linked::refuses_files(conn, &root));
        // A linked app's files come by rules of their own (plugins/media.rs).
        let linked = conn.prepare("SELECT 1 FROM szp_apps WHERE peer=?1").and_then(|mut q| q.exists([&person.conversation_id]));
        if person.relation != Relation::Friend || person.key_change_pending || off || linked.unwrap_or(false) {
            return false;
        }
        let (mobile_mb, wifi_mb) = self.auto_sizes();
        let network = self.network_now();
        let limit = match (kind_of_file(&record.file_name), network) {
            ("photo" | "voice", Network::Mobile) => mobile_mb,
            ("photo" | "voice" | "video", Network::Wifi) => wifi_mb,
            _ => 0,
        };
        record.size > 0
            && record.size <= u64::from(limit) * MB
            && self.within_the_day(&person.conversation_id, record.size, network == Network::Mobile)
    }

    /// Room on this device, and in what one friend or linked app may send by itself in a day.
    fn within_the_day(&self, conversation: &str, size: u64, mobile: bool) -> bool {
        let conn = self.store.connection();
        let free = super::room::free_for_receiving(self.store.state_dir(), None);
        if free.is_some_and(|free| free < size.saturating_add(KEEP_FREE)) {
            return false;
        }
        let since = unix_now() - DAY;
        // No table: nothing came by itself yet.
        let sum = |of: &str, friend: Option<&str>| -> (i64, u64) {
            let sql = format!(
                "SELECT count(*),coalesce(sum(bytes),0) FROM auto_files WHERE at>?1 AND {of} AND (?2 IS NULL OR conversation_id=?2)"
            );
            let row = conn.query_row(&sql, params![since, friend], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)));
            row.unwrap_or((0, 0))
        };
        let friend = Some(conversation);
        let fits = |(_, bytes): (i64, u64), most: u64| bytes.saturating_add(size) <= most;
        sum("mobile<2", friend).0 < FILES_A_DAY
            && match mobile {
                true => fits(sum("mobile=1", friend), MOBILE_A_DAY) && fits(sum("mobile=1", None), ALL_MOBILE_A_DAY),
                false => fits(sum("mobile=0", friend), WIFI_A_DAY),
            }
    }

    /// Whether a linked app's photo of this size comes by itself while its chat is open: the person's choice of sizes
    /// counts here too, up to what these apps' photos had before there was one.
    pub(super) fn linked_photo_fits(&self, size: u64) -> bool {
        if !self.auto_files_known() {
            return true;
        }
        let (mobile_mb, wifi_mb) = self.auto_sizes();
        let limit = match self.photo_network() {
            Some(Network::Mobile) => mobile_mb,
            Some(Network::Wifi) => wifi_mb,
            Some(Network::Limited) | None => 0,
        };
        size <= (u64::from(limit) * MB).min(super::plugins::media::BY_ITSELF)
    }

    /// The network, once a phone knows which it is on: before that, and while it is on none, it looks like Wi-Fi.
    pub(super) fn photo_network(&self) -> Option<Network> {
        let local = &self.routes.local;
        let named = [flag::WIFI, flag::ETHERNET, flag::CELLULAR].into_iter().any(|kind| local.has(kind));
        let known = !super::routes::phone() || named || self.routes.platform.default_cellular == Some(true);
        let known = known || !self.played_network().is_empty();
        known.then(|| self.network_now())
    }

    /// And while it is closed.
    pub(super) fn linked_photo_may_come(&self, app: &str, size: u64) -> bool {
        self.linked_photo_fits(size) && self.within_the_day(app, size, self.network_now() == Network::Mobile)
    }

    /// One is asked for while its chat is closed: it counts in the day's limits. False: it did before.
    pub(super) fn linked_photo_comes(&self, app: &str, media: &str, size: u64) -> bool {
        self.count(&format!("linked:{media}"), app, size, self.network_now() == Network::Mobile)
    }

    /// The person tapped a photo, video or voice message that waited or that they get again, in such an app: it goes to
    /// the same folder as those that come by themselves, and doesn't count as one of them.
    pub(super) fn taken_with_a_tap(&mut self, client: u64, transfer_id: &str) {
        if !self.clients.get(&client).is_some_and(|c| c.audience.has(AUTO_FILES)) {
            return;
        }
        let conn = self.store.connection();
        let shown = szfriends_core::store::groups::files::hidden(conn);
        let sql = format!(
            "SELECT t.file_name,t.conversation_id FROM transfers t JOIN friends f USING(conversation_id)
             WHERE t.transfer_id=?1 AND t.outgoing=0 AND f.relation=2 AND t.{shown}"
        )
        .replace("t.1", "1");
        let row = conn.query_row(&sql, [transfer_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)));
        let Some((_, chat)) = row.ok().filter(|(name, _)| kind_of_file(name) != "file") else { return };
        let noted = conn.execute_batch(TABLE).and_then(|()| {
            conn.execute(
                "INSERT OR IGNORE INTO auto_files(transfer_id,conversation_id,at,bytes,mobile) VALUES(?1,?2,?3,0,2)",
                params![transfer_id, chat, unix_now()],
            )
        });
        if noted.is_ok() {
            self.store.set_publish_folder(transfer_id, folder(self.store.state_dir()));
        }
    }

    /// Takes it, into SZ Chat's own folder.
    fn take_by_itself(&mut self, record: &TransferRecord) -> bool {
        let mobile = self.network_now() == Network::Mobile;
        if !self.count(&record.transfer_id, &record.conversation_id, record.size, mobile) {
            return false;
        }
        self.store.set_publish_folder(&record.transfer_id, folder(self.store.state_dir()));
        let taken = self.accept_offer(&record.transfer_id, true);
        let sql = "UPDATE transfers SET accepted_automatically=2 WHERE transfer_id=?1 AND accepted_automatically=1";
        let _ = self.store.connection().execute(sql, [&record.transfer_id]);
        taken
    }
}

impl State {
    /// What is not counted has no limit, and what came once does not come again: then it waits for the person.
    fn count(&self, id: &str, conversation: &str, size: u64, mobile: bool) -> bool {
        let conn = self.store.connection();
        let noted = conn.execute_batch(TABLE).and_then(|()| {
            conn.execute("DELETE FROM auto_files WHERE at<?1", [unix_now() - 30.0 * DAY])?;
            conn.execute(
                "INSERT OR IGNORE INTO auto_files(transfer_id,conversation_id,at,bytes,mobile) VALUES(?1,?2,?3,?4,?5)",
                params![id, conversation, unix_now(), size as i64, mobile],
            )
        });
        noted.is_ok_and(|n| n > 0)
    }
}

fn folder(state_dir: &std::path::Path) -> std::path::PathBuf {
    state_dir.join("received").join("friends")
}

/// At the start: what is still on its way goes to the same folder.
pub(super) fn resume(store: &mut szfriends_core::store::Store) {
    let waiting: Vec<String> = {
        let Ok(mut q) = store.connection().prepare(
            "SELECT a.transfer_id,t.received_path FROM auto_files a JOIN transfers t ON t.transfer_id=a.transfer_id",
        ) else {
            return;
        };
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?)));
        // Deleted here and asked for again, it is on its way too.
        let away = |path: &Option<String>| path.as_ref().is_none_or(|p| !std::path::Path::new(p).is_file());
        rows.into_iter().flatten().flatten().filter(|(_, path)| away(path)).map(|(id, _)| id).collect()
    };
    let folder = folder(store.state_dir());
    for transfer in waiting {
        store.set_publish_folder(&transfer, folder.clone());
    }
}
