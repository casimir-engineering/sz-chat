//! The facts the presentation is built from, read from the store and the live sessions (`SZFriendsHelperFacts.m`):
//! people with their routes and waiting offers, a conversation's history with each item's delivery or transfer
//! state, and this person's own profile.

use szfriends_core::store::often::Often;
use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};
use szfriends_core::presentation::{AnimalSet, Picture};
use szfriends_core::presentation::{
    failure, IdState, ItemFacts, ItemKind, OutboxState, PersonFacts, ProfileFacts, RouteKind, RouteMethod, TransferState,
};
use szfriends_core::presentation::kind_of_file;
use szfriends_core::store::{captions, changes};
use szfriends_core::store::linked::hidden_sql;
use szfriends_core::store::sync_records::Picture as StoredPicture;
use szfriends_core::store::{calls, devices, sync_files, Relation, ThumbnailSource};
use szfriends_core::sync::holds_transfer;
use szfriends_identity::friends_id::{system_uniform, word_count_for_new_id, WordList};

use super::State;

/// How many history items a conversation shows before Show earlier messages.
pub const PAGE: usize = 50;

impl State {
    /// Everyone in the list, most recent first, with what only the service knows.
    pub fn people_facts(&self) -> Vec<PersonFacts> {
        let people = self.store.people_by_latest_interaction().unwrap_or_default();
        let link_contacts = self.store.link_contact_conversations();
        let put_away = super::plugins::put_away(self);
        // Details' Show in Finder opens the folder received files go to now.
        let folder = self.store.received_folder().map(|p| p.to_string_lossy().into_owned());
        people
            .iter()
            .map(|person| {
                let mut facts = self.person_facts(person);
                facts.link_contact = link_contacts.contains(&person.conversation_id);
                facts.received_reveal_path = folder.clone();
                facts.left_list |= put_away.contains(&person.conversation_id);
                facts
            })
            .collect()
    }

    /// "Your links", while this helper announces `links` and the Friends host's pages have an origin.
    #[cfg(feature = "online")]
    pub fn links_facts(
        &mut self,
        profile: &ProfileFacts,
        now: f64,
    ) -> Option<szfriends_core::presentation::LinksFacts> {
        if !self.capabilities.iter().any(|c| c == "links") {
            return None;
        }
        let origin = self.online.as_ref().and_then(|o| o.link_origin())?;
        let name = profile.name.clone().unwrap_or_default();
        let friend_url = self.friend_link_url(&origin, &profile.friends_id, &name);
        let mut records = self.store.download_links();
        records.retain(|link| link.expires_at > now);
        szfriends_core::wire::order::sort_by(&mut records, |a, b| b.created_at.total_cmp(&a.created_at));
        let downloads = records
            .iter()
            .map(|link| szfriends_core::presentation::DownloadLinkFacts {
                link_id: szfriends_online::b64::encode_url(&link.link_id),
                file_name: link.file_name.clone(),
                downloads: link.downloads,
                expires_at: link.expires_at,
            })
            .collect();
        Some(szfriends_core::presentation::LinksFacts { friend_url, downloads, now })
    }

    pub fn person_facts(&self, person: &szfriends_core::store::Person) -> PersonFacts {
        let mut facts = PersonFacts::from_store(person);
        facts.picture = Picture::from_stored(&self.store.person_picture(&person.conversation_id));
        let conn = self.store.connection();
        // Something of ours waits there for an answer, and nothing at all comes back.
        let unheard = self.sessions.unheard.contains(&person.conversation_id);
        if let Some(route) = self.live_route(&person.conversation_id).filter(|_| !unheard) {
            facts.route_kind = RouteKind::Local;
            facts.route_method = Self::view_route(route);
            // What carries data now and through which VPN (route_view.rs), for the icons and their words.
            let view = self.route_view(&person.conversation_id);
            facts.carried = view.carried.into_iter().map(Self::view_route).collect();
            facts.vpn = view.vpn;
            facts.moving = Self::view_moving(&view.moving);
            facts.live_routes = Self::view_live(&view.live);
        } else if matches!(person.relation, Relation::OutgoingRequest | Relation::IncomingRequest)
            && person.identity_key.is_none()
        {
            facts.route_kind = RouteKind::None; // a request by ID that never connected: no route icon
        }
        // "Not connected right now" once a try to reach them failed, and nothing about it before.
        if !(person.relation == Relation::Friend && self.nearby.not_reached.contains(&person.conversation_id)) {
            facts.online_reach = szfriends_core::presentation::OnlineReach::Untried;
        }
        let hush = super::plugins::chats::person_hush(self, person);
        (facts.muted, facts.muted_until) = (hush.muted, hush.until);
        (facts.muted_itself, facts.muted_itself_until) = (hush.own, hush.own_until);
        (facts.folder_muted, facts.always_notify) = (hush.folder, hush.always);
        facts.presence = self.presence_facts(person);
        facts.changes = person.relation == Relation::Friend
            && person.identity_key.is_some_and(|root| changes::taken_by(conn, &root));
        facts.chat_deleted = szfriends_core::store::sync_history::chat_deleted(conn, &person.conversation_id);
        facts.request_at = person.request_at;
        facts.request_found_nearby = person.request_found_nearby;
        facts.unconfirmed_answer_id = person.unconfirmed_answer_id.clone();
        facts.friends_id_confirmed = person.friends_id_confirmed;
        facts.key_change_pending = person.key_change_pending;
        if person.relation == Relation::Friend && !unheard {
            facts.found_methods = self.found_methods_of(&person.conversation_id);
        }
        let shown = szfriends_core::store::groups::files::hidden(conn);
        let waiting: Vec<String> = conn
            .prepare_cached(&format!(
                "SELECT file_name FROM transfers WHERE conversation_id = ?1 AND outgoing = 0 AND state = ?2 AND {shown} \
                 ORDER BY created_at DESC"
            ))
            .and_then(|mut q| {
                let rows = q.query_map(params![person.conversation_id, TransferState::WaitingForYou as i64], |r| r.get(0));
                rows?.collect()
            })
            .unwrap_or_default();
        // A photo has its place in the chat, where one tap brings it: it waits for no answer.
        let answers = |name: &&String| !self.auto_files_known() || kind_of_file(name) == "file";
        facts.offers_waiting = waiting.iter().filter(answers).count() as i64;
        facts.waiting_offer_name = waiting.iter().find(answers).cloned();
        facts.last_preview_item_id = conn
            .often(
                &format!(
                    "SELECT item_id FROM messages WHERE conversation_id = ?1 AND NOT {} \
                     ORDER BY sent_at DESC, seq DESC LIMIT 1",
                    hidden_sql()
                ),
                [&person.conversation_id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        (facts.last_message_item_id, facts.last_message_files, facts.last_message_words) =
            self.last_message(&person.conversation_id);
        facts.last_call_item_id = self.last_call(&person.conversation_id, facts.last_message_item_id.as_deref());
        let verified: Option<(i64, Option<f64>)> = conn
            .often(
                "SELECT verified, verified_at FROM friends WHERE conversation_id = ?1",
                [&person.conversation_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        if let Some((verified, at)) = verified {
            facts.verified = verified != 0;
            facts.verified_at = at;
        }
        facts.received_file_count = conn
            .often(
                &format!(
                    "SELECT count(*) FROM transfers WHERE conversation_id = ?1 AND outgoing = 0 \
                     AND received_path IS NOT NULL AND {shown}"
                ),
                [&person.conversation_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        facts
    }

    /// One history item with its delivery or transfer state.
    pub(super) fn item_facts(&self, row: ItemRow) -> ItemFacts {
        let conn = self.store.connection();
        let kind = match row.kind {
            1 => ItemKind::Transfer,
            2 => ItemKind::Event,
            _ => ItemKind::Message,
        };
        let mut item = ItemFacts {
            item_id: row.item_id.clone(),
            conversation_id: Some(row.conversation_id.clone()),
            kind,
            outgoing: row.direction == 1,
            sent_at: row.sent_at,
            text: row.body.as_deref().map(|body| super::plugins::display_text(body).to_owned()),
            via_assistant: row.via_assistant,
            cancelled: row.cancelled,
            transfer_id: row.transfer_id.clone(),
            event_kind: row.event_kind.clone(),
            ..ItemFacts::default()
        };
        let changed = changes::of(conn, &row.conversation_id, &row.item_id, item.outgoing);
        if changed.gone && kind != ItemKind::Event {
            item.kind = ItemKind::Event;
            item.event_kind = Some(if item.outgoing { "recalled.out" } else { "recalled.in" }.to_owned());
            item.text = None;
            return item;
        }
        if kind == ItemKind::Transfer {
            let file = captions::of(conn, &row.item_id);
            let (chat, own) = (&row.conversation_id, item.outgoing);
            item.said = file.caption.clone().or_else(|| captions::of_album(conn, chat, own, &file.album.as_ref()?.album));
            item.caption = file.caption;
            item.album = file.album.and_then(|at| {
                let count = captions::count(conn, chat, own, &at.album);
                (count > 1).then_some((at.album, at.place, count))
            });
        }
        item.edited = changed.edited && (kind == ItemKind::Message || item.caption.is_some());
        item.reactions = changed.reactions();
        if kind != ItemKind::Event {
            item.quote = szfriends_core::store::quotes::of(conn, &row.item_id).map(|quoted| {
                let said: Option<(Option<String>, i64)> = conn
                    .often(
                        "SELECT coalesce(m.body,(SELECT file_name FROM transfers t WHERE t.transfer_id=m.transfer_id)),
                         m.direction FROM messages m WHERE m.conversation_id=?1 AND m.item_id=?2 AND m.cancelled=0",
                        params![row.conversation_id, quoted],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .unwrap_or_default();
                let said = said.map(|(text, direction)| (captions::of(conn, &quoted).caption.or(text), direction));
                let written = super::plugins::chats::split_quote(row.body.as_deref().unwrap_or("")).map(|(q, _)| q);
                match said {
                    Some((text, direction)) => {
                        let text = super::plugins::chats::quoted(&text.unwrap_or_default());
                        (Some(quoted), written.unwrap_or(text), direction == 1)
                    }
                    None => (None, written.unwrap_or_default(), false),
                }
            });
        }
        if let Some(arguments) = row.event_args.as_deref().and_then(|a| serde_json::from_str(a).ok()) {
            item.event_arguments = arguments;
            if item.event_kind.as_deref() == Some(calls::EVENT) && calls::settled_elsewhere(conn, &row.conversation_id, &item.event_arguments) {
                item.event_kind = Some(calls::ELSEWHERE.to_owned());
            }
        }
        #[cfg(feature = "online")]
        if item.outgoing {
            item.mailbox_label = if self.mailbox.stored.contains(&item.item_id) {
                Some("mailbox.stored")
            } else if self.mailbox.full.contains(&item.item_id) {
                Some("mailbox.full")
            } else {
                None
            };
        }
        if kind == ItemKind::Message && item.outgoing {
            let entry: Option<(i64, i64, Option<String>)> = conn
                .often(
                    "SELECT state, attempts, failure_reason FROM outbox WHERE conversation_id = ?1 AND item_id = ?2",
                    params![row.conversation_id, row.item_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .ok()
                .flatten();
            // A message the outbox no longer holds was delivered before it was cleared.
            let (state, attempts, failure) = entry.unwrap_or((OutboxState::Delivered as i64, 1, None));
            item.outbox_state = OutboxState::from_i64(state);
            item.outbox_written = attempts > 0;
            item.failure_reason = failure;
        }
        if let Some(transfer) = item.transfer_id.as_deref().and_then(|id| self.store.transfer(id).ok().flatten()) {
            item.file_name = Some(transfer.file_name.clone());
            item.file_extension =
                std::path::Path::new(&transfer.file_name).extension().and_then(|e| e.to_str()).map(str::to_lowercase);
            item.file_size = transfer.size;
            // What the views draw the file's icon from where the system names types (SZFriendsTypeIdentifierForFileName).
            #[cfg(target_os = "macos")]
            {
                item.file_type_identifier = szfriends_helper_sys::macos::media::type_identifier(&transfer.file_name);
            }
            // By blocks (ADR 0018), what checked so far in any order and what arrived of the blocks still coming;
            // otherwise the durable prefix.
            item.bytes_done = self.store.block_progress(&transfer.transfer_id).unwrap_or(transfer.verified_bytes);
            item.finishing = !transfer.outgoing && self.shows_finishing(&transfer.transfer_id);
            item.boost = self.boost_facts(&transfer.transfer_id);
            item.transfer_state = Some(match transfer.state {
                TransferState::WaitingForYou if self.accepting.contains(&transfer.transfer_id) => TransferState::Receiving,
                state => state,
            });
            if transfer.outgoing
                && matches!(transfer.state, TransferState::Queued | TransferState::Offered | TransferState::Sending)
            {
                item.mailbox_commit_possible = self.store.mailbox_may_hold_file(&transfer.transfer_id).unwrap_or(true);
                #[cfg(feature = "online")]
                {
                    item.needs_them = transfer.size > super::mailbox::MAX_ITEM || self.shares.sent_field(&transfer.transfer_id).is_some();
                }
                if item.mailbox_commit_possible && item.mailbox_label.is_none() {
                    item.mailbox_label = Some("mailbox.confirming");
                }
            }
            item.failure_reason = transfer.failure_reason.clone();
            if matches!(
                transfer.state,
                TransferState::Delivered | TransferState::Received | TransferState::Cancelled | TransferState::Failed
            ) {
                item.kept_route_bytes = self.store.transfer_route_bytes(&transfer.transfer_id).unwrap_or_default();
            }
            // A row whose file is gone shows no preview rather than a broken one, and a received file never shows
            // the sender's picture: once it is here, only our own preview of it counts.
            if let Some(thumbnail) = self.store.thumbnail(&transfer.transfer_id) {
                let from_sender = thumbnail.source == ThumbnailSource::Sender;
                let superseded = from_sender && transfer.state == TransferState::Received;
                if !superseded && thumbnail.path.is_file() {
                    item.thumbnail_path = Some(thumbnail.path.to_string_lossy().into_owned());
                    item.thumbnail_width = thumbnail.width;
                    item.thumbnail_height = thumbnail.height;
                    item.thumbnail_from_sender = from_sender;
                }
            }
            item.sent_from = self.store.sent_from(&transfer).map(|p| p.to_string_lossy().into_owned());
            item.local_path = transfer.received_path.as_ref().map(|p| p.to_string_lossy().into_owned());
            if !item.outgoing {
                item.saved_in = transfer.received_path.as_deref().and_then(|p| self.store.saved_place(p));
            }
            item.transfer_route =
                self.live_route(&transfer.conversation_id).map_or(RouteMethod::None, Self::view_route);
            let automatic: i64 = conn
                .often(
                    "SELECT accepted_automatically FROM transfers WHERE transfer_id = ?1",
                    [&transfer.transfer_id],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            // 2: a photo that came by itself, which needs no word.
            item.accepted_automatically = automatic == 1;
            // Moved or deleted: a file received or copied here that is gone from where it was saved, or one the person
            // sent to You here whose bytes are no longer here (the file it was sent from moved or changed). A received
            // file still there is here whatever its size (the person may have edited it); whether it holds the bytes as
            // sent is holds_transfer's question, for the person's other computers.
            let synced = sync_files::transfer(conn, &transfer.transfer_id).ok().flatten();
            let you = item.outgoing && transfer.conversation_id == szfriends_core::store::sync_log::YOU;
            let kept =
                you || transfer.received_path.is_some() && (item.outgoing || transfer.state == TransferState::Received);
            let received_here = !item.outgoing
                && transfer
                    .received_path
                    .as_deref()
                    .is_some_and(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()));
            // One of the person's own You files is here the same way while a file is where its copy was saved or where
            // it was sent from, edited or not: it opens there. Edited, it no longer holds the bytes as sent, which only
            // their other devices' Download here needs.
            let own_here = you
                .then(|| {
                    [transfer.received_path.as_deref(), transfer.source_path.as_deref()]
                        .into_iter()
                        .flatten()
                        .find(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()))
                        .map(|p| p.to_string_lossy().into_owned())
                })
                .flatten();
            if let Some(path) = &own_here {
                item.local_path = Some(path.clone());
                item.changed_since_sent = synced.as_ref().is_some_and(|t| !holds_transfer(&self.store, t));
            }
            if kept && !received_here && own_here.is_none() && synced.is_some_and(|t| !holds_transfer(&self.store, &t))
            {
                item.file_missing = true;
                item.local_path = None;
                item.saved_in = None;
                self.devices.missing_seen.set(true);
            }
        } else if let Some(file) = item.transfer_id.as_deref().and_then(|id| sync_files::sync_file(conn, id).ok()?) {
            // A file another computer of ours received: its record is here at once, its bytes when copied.
            item.file_extension =
                std::path::Path::new(&file.file_name).extension().and_then(|e| e.to_str()).map(str::to_lowercase);
            item.file_name = Some(file.file_name.clone());
            item.file_size = file.size;
            item.transfer_state = TransferState::from_i64(file.state);
            // Received there, or sent to You there, and no computer of ours holds it anymore.
            let you = file.outgoing && file.conversation_id == szfriends_core::store::sync_log::YOU;
            item.file_missing =
                (you || !file.outgoing && file.state == 6) && !file.holders.iter().any(|h| self.is_own_device(h));
        }
        // Only the device a file was sent from sends it to the friend. That one is removed: nothing will.
        let waits = matches!(item.state(), TransferState::Queued | TransferState::Offered | TransferState::Sending);
        if item.outgoing && waits && row.conversation_id != szfriends_core::store::sync_log::YOU {
            let sender = item.transfer_id.as_deref().and_then(|id| sync_files::sender_of(conn, id).ok()?);
            if sender.is_some_and(|d| devices::is_revoked_device(conn, &d).unwrap_or(false)) {
                item.transfer_state = Some(TransferState::Failed);
                item.failure_reason = Some(failure::SENDER_REMOVED.to_owned());
            }
        }
        if let Some(transfer_id) = item.transfer_id.clone().filter(|_| !item.outgoing) {
            self.again_facts(&mut item, &transfer_id, &row.conversation_id);
        }
        if let Some(transfer_id) = item.transfer_id.clone() {
            self.meter_facts(&mut item, &transfer_id);
        }
        // Only what arrived there can have been read there. SENT_AT carries the time the same way.
        let arrived = match kind {
            ItemKind::Message => item.outbox_state == Some(OutboxState::Delivered),
            ItemKind::Transfer => item.state() == TransferState::Delivered,
            _ => false,
        };
        item.read = item.outgoing
            && arrived
            && self.friend_read(&row.conversation_id, (row.sent_at * 1000.0) as i64);
        // What still waits after ten seconds says why (`waits_here`), without anything else having changed.
        let waits = item.outgoing && !item.cancelled && item.mailbox_label != Some("mailbox.stored")
            && !matches!(item.outbox_state, Some(OutboxState::Delivered | OutboxState::Failed));
        let ends = ((item.sent_at + 10.0) * 1000.0) as i64;
        if waits && ends > (szfriends_core::store::unix_now() * 1000.0) as i64 {
            let mut due = self.connects.due.borrow_mut();
            *due = Some(due.map_or(ends, |at| at.min(ends)));
        }
        item
    }

    /// Center a search jump using the same stable sort as the normal timeline.
    /// Bound the IPC frame even when the desired item is years old.
    pub fn conversation_window(&self, id: &str, limit: usize, anchor: Option<&str>) -> (Vec<ItemFacts>, bool, bool) {
        if let Some(item) = anchor {
            let c = self.store.connection();
            let hidden = hidden_sql();
            let newer = c.often(
                &format!("SELECT (SELECT count(*) FROM messages WHERE conversation_id=?1 AND NOT {hidden} AND
                 (sent_at,seq) > (a.sent_at,a.seq)) FROM messages a WHERE conversation_id=?1 AND item_id=?2"),
                params![id, item], |r| r.get::<_, i64>(0)).optional().ok().flatten();
            if let Some(newer) = newer {
                let offset = (newer as usize).saturating_sub(PAGE / 2) + limit.saturating_sub(300);
                let size = limit.min(300);
                let sql = format!("SELECT {ITEM_COLUMNS} FROM messages WHERE conversation_id=?1 AND NOT {hidden}
                    ORDER BY sent_at DESC, seq DESC LIMIT ?2 OFFSET ?3");
                if let Ok(mut stmt) = c.prepare_cached(&sql) {
                    if let Ok(rows) = stmt.query_map(params![id, (size + 1) as i64, offset as i64], item_from_row) {
                        let mut items: Vec<_> = rows.filter_map(Result::ok).map(|r| self.item_facts(r)).collect();
                        let earlier = items.len() > size;
                        items.truncate(size);
                        items.reverse();
                        return (items, earlier, offset != 0);
                    }
                }
            }
        }
        let (items, earlier) = self.conversation_items(id, limit);
        (items, earlier, false)
    }

    /// The newest `limit` items of a conversation, oldest first, and whether earlier ones exist.
    pub fn conversation_items(&self, conversation_id: &str, limit: usize) -> (Vec<ItemFacts>, bool) {
        let rows = item_rows(&self.store, "WHERE conversation_id = ?1", conversation_id, limit + 1);
        let has_earlier = rows.len() > limit;
        let mut items: Vec<ItemFacts> = rows.into_iter().take(limit).map(|row| self.item_facts(row)).collect();
        items.reverse();
        (items, has_earlier)
    }

    /// The items the list's rows describe: each person's newest item, and their newest message or file.
    pub fn preview_items(&self, people: &[PersonFacts]) -> HashMap<String, ItemFacts> {
        let mut items = HashMap::new();
        for person in people {
            for id in [&person.last_preview_item_id, &person.last_message_item_id, &person.last_call_item_id]
                .into_iter()
                .flatten() {
                if items.contains_key(id) {
                    continue;
                }
                if let Some(row) = item_row(&self.store, &person.conversation_id, id) {
                    items.insert(id.clone(), self.item_facts(row));
                }
            }
        }
        items
    }

    /// The newest message or file of a conversation (a file received through a link counts; other events do not),
    /// and how many files went with it: the same kind from the same side, each within a minute of the next.
    fn last_message(&self, conversation_id: &str) -> (Option<String>, i64, Option<String>) {
        let clause = format!(
            "WHERE conversation_id = ?1 AND (kind != 2 OR event_kind = '{}')",
            szfriends_core::presentation::event::RECEIVED_LINK_FILE
        );
        let rows = item_rows(&self.store, &clause, conversation_id, 50);
        let Some(newest) = rows.first() else { return (None, 0, None) };
        let (mut files, mut words, mut one_call) = (0, None, true);
        if newest.kind != 0 {
            let mut later = newest.sent_at;
            for row in rows.iter().take_while(|r| r.kind == newest.kind && r.direction == newest.direction) {
                if later - row.sent_at > 60.0 {
                    break;
                }
                // The files of one message are a millisecond apart, and the words are on the first of them.
                one_call &= later - row.sent_at < 0.01;
                if one_call && words.is_none() && row.kind == 1 {
                    words = captions::of(self.store.connection(), &row.item_id).caption;
                }
                later = row.sent_at;
                files += 1;
            }
        }
        (Some(newest.item_id.clone()), files, words)
    }

    /// The newest call, when nothing was written or sent after it.
    fn last_call(&self, conversation_id: &str, message: Option<&str>) -> Option<String> {
        let clause = format!("WHERE conversation_id = ?1 AND kind = 2 AND event_kind = '{}'", calls::EVENT);
        // Two: one that rang here and was taken on another device has a line of its own beside that one's.
        let rows = item_rows(&self.store, &clause, conversation_id, 2).into_iter();
        let call = rows.map(|row| self.item_facts(row)).find(|item| item.event_kind.as_deref() == Some(calls::EVENT))?;
        let since = message.and_then(|id| item_row(&self.store, conversation_id, id)).map(|row| row.sent_at);
        since.is_none_or(|at| at <= call.sent_at).then_some(call.item_id)
    }

    /// This person's own profile; a first start draws a Friends ID (unreserved until a Friends host confirms it).
    pub fn profile_facts(&mut self) -> ProfileFacts {
        let conn = self.store.connection();
        type Row = (Option<String>, Option<String>, i64, Option<String>);
        let row: Option<Row> = conn
            .often(
                "SELECT name, friends_id, friends_id_state, previous_friends_id FROM profile WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .ok()
            .flatten();
        let (name, friends_id, id_state, previous_friends_id) = row.unwrap_or((None, None, 0, None));
        let (friends_id, id_state) = match friends_id {
            Some(id) => (id, id_state),
            None => draw_friends_id(&self.store),
        };
        ProfileFacts {
            name,
            friends_id,
            friends_id_state: match id_state {
                1 => IdState::Reserved,
                2 => IdState::Changed,
                IdState::STORED_SETTING_UP => IdState::SettingUp,
                _ => IdState::Unreserved,
            },
            id_waits: self.devices.id_waits,
            previous_friends_id,
            picture: Picture::from_stored(&self.own_picture()),
            nearby_only: cfg!(not(feature = "online")),
            identity_public_key: Some(self.identity.public_key()),
            received: self.received_folder_facts(),
            notifications: Some(self.notification_facts()),
            update_need: self.update_need(),
            ..ProfileFacts::default()
        }
    }

    /// Whether the host no longer serves an app as old as this one.
    fn update_need(&self) -> szfriends_core::presentation::UpdateNeed {
        use szfriends_core::presentation::UpdateNeed;
        #[cfg(feature = "online")]
        if self.online.as_ref().is_some_and(|online| online.update_required) {
            return UpdateNeed::Online;
        }
        UpdateNeed::None
    }

    /// The folder received files go to, for Settings.
    pub fn received_folder_facts(&self) -> szfriends_core::presentation::ReceivedFolderFacts {
        let chosen = self.store.chosen_received_folder();
        szfriends_core::presentation::ReceivedFolderFacts {
            path: self.store.received_folder().map(|p| p.to_string_lossy().into_owned()),
            chosen_name: chosen.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
            phone: self.store.received_defaults().phone,
            fallback: self.store.received_fallback(),
        }
    }

    /// This person's picture; a first start (or one that never had any) gets a random animal, as the Mac helper's
    /// first start does.
    pub fn own_picture(&mut self) -> StoredPicture {
        let stored = self.store.profile_picture();
        if stored.kind != StoredPicture::PLACEHOLDER {
            return stored;
        }
        let Some(set) = AnimalSet::bundled().filter(|s| s.count() > 0) else { return stored };
        let Picture::Animal { set: version, index } = set.default_picture(system_uniform(set.count() as u32)) else {
            return stored;
        };
        let chosen = StoredPicture::animal(version, index);
        if self.store.set_profile_picture(&chosen).is_err() {
            return stored;
        }
        chosen
    }

    pub fn set_own_name(&mut self, name: &str) -> bool {
        self.store
            .connection()
            .execute("INSERT INTO profile (id, name) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET name = ?1", [name])
            .is_ok()
    }
}

pub struct ItemRow {
    pub item_id: String,
    pub conversation_id: String,
    pub kind: i64,
    pub direction: i64,
    pub body: Option<String>,
    pub transfer_id: Option<String>,
    pub sent_at: f64,
    pub via_assistant: bool,
    pub event_kind: Option<String>,
    pub event_args: Option<String>,
    pub cancelled: bool,
}

const ITEM_COLUMNS: &str =
    "item_id, conversation_id, kind, direction, body, transfer_id, sent_at, via_assistant, event_kind, event_args, cancelled";

fn item_from_row(r: &rusqlite::Row) -> rusqlite::Result<ItemRow> {
    Ok(ItemRow {
        item_id: r.get(0)?,
        conversation_id: r.get(1)?,
        kind: r.get(2)?,
        direction: r.get(3)?,
        body: r.get(4)?,
        transfer_id: r.get(5)?,
        sent_at: r.get(6)?,
        via_assistant: r.get::<_, Option<i64>>(7)?.unwrap_or(0) != 0,
        event_kind: r.get(8)?,
        event_args: r.get(9)?,
        cancelled: r.get(10)?,
    })
}

/// Newest first.
fn item_rows(store: &szfriends_core::store::Store, clause: &str, conversation_id: &str, limit: usize) -> Vec<ItemRow> {
    let hidden = hidden_sql();
    let sql = format!("SELECT {ITEM_COLUMNS} FROM messages {clause} AND NOT {hidden} ORDER BY sent_at DESC, seq DESC LIMIT ?2");
    let Ok(mut statement) = store.connection().prepare_cached(&sql) else { return Vec::new() };
    let rows = statement.query_map(params![conversation_id, limit as i64], item_from_row);
    rows.map(|rows| rows.filter_map(Result::ok).collect()).unwrap_or_default()
}

pub fn item_row(store: &szfriends_core::store::Store, conversation_id: &str, item_id: &str) -> Option<ItemRow> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM messages WHERE conversation_id = ?1 AND item_id = ?2");
    store.connection().often(&sql, params![conversation_id, item_id], item_from_row).optional().ok().flatten()
}

/// The message a linked app's item came in.
pub(super) fn item_row_at(store: &szfriends_core::store::Store, seq: i64) -> Option<ItemRow> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM messages WHERE seq = ?1");
    store.connection().often(&sql, [seq], item_from_row).optional().ok().flatten()
}

/// Draws a new profile's Friends ID: the ID and its stored state. Without online no host ever confirms it, so it is
/// this person's at once.
pub(super) fn draw_friends_id(store: &szfriends_core::store::Store) -> (String, i64) {
    let id = WordList::bundled()
        .map(|list| list.random_id(word_count_for_new_id(2, 0), system_uniform))
        .unwrap_or_default();
    let state = if cfg!(feature = "online") { IdState::STORED_SETTING_UP } else { 0 };
    if id.is_empty() {
        return (id, state); // a build without its words: the next one draws
    }
    let _ = store.connection().execute(
        "INSERT INTO profile (id, friends_id, friends_id_state) VALUES (1, ?1, ?2) ON CONFLICT(id) DO UPDATE SET \
         friends_id = ?1, friends_id_state = ?2 WHERE friends_id IS NULL",
        params![id, state],
    );
    (id, state)
}
