//! Subscriptions and their snapshots (`SZFriendsSubscriptions.m`, PROTOCOL.md § Snapshots): each subscription's view
//! is built for its client's audience, sent when it differs from the last one sent, with its revision counting up.
//! The first snapshot goes before the reply that names the subscription.

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use szfriends_core::presentation::{
    IdState, NearbyFacts, PersonFacts, ProfileFacts, Relation, SnapshotBuilder, COMPARE,
};
use szfriends_core::store::sync_log::YOU;
use szfriends_core::store::unix_now;

use super::facts::PAGE;
use super::plugins::chats;
use super::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    Badge,
    List,
    Nearby,
    Details,
    Profile,
    Settings,
    Join,
    Conversation,
    ConversationPreview,
    Groups,
    GroupConversation,
    Received,
    MyCode,
    Compare,
    AddContact,
}

impl ViewKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Badge => "badge",
            Self::List => "list",
            Self::Nearby => "nearby",
            Self::Details => "details",
            Self::Profile => "profile",
            Self::Settings => "settings",
            Self::Join => "join",
            Self::Conversation => "conversation",
            Self::ConversationPreview => "conversation_preview",
            Self::Groups => "groups",
            Self::GroupConversation => "group_conversation",
            Self::Received => "received",
            Self::MyCode => "my_code",
            Self::Compare => "compare",
            Self::AddContact => "add_contact",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::Badge,
            Self::List,
            Self::Nearby,
            Self::Details,
            Self::Profile,
            Self::Settings,
            Self::Join,
            Self::Conversation,
            Self::ConversationPreview,
            Self::Groups,
            Self::GroupConversation,
            Self::Received,
            Self::MyCode,
            Self::Compare,
            Self::AddContact,
        ]
        .into_iter()
        .find(|v| v.name() == name)
    }
}

/// A view of many chats is built at most this often, and takes at most a fifth of the time: a start brings dozens
/// of changes within seconds, and everything the app asks meanwhile waits behind them. A change after a quiet moment shows
/// at once.
const BUNDLED: Duration = Duration::from_millis(300);
const COST: u32 = 5;
const BUNDLED_MOST: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct Subscription {
    pub view: ViewKind,
    pub conversation_id: Option<String>,
    pub query: String,
    /// How many history items a conversation shows (Show earlier messages adds a page).
    pub limit: usize,
    pub highlight: Option<String>,
    /// Only what is not done yet (a channel's).
    #[cfg(feature = "feedback")]
    pub open: bool,
    pub rev: u64,
    pub last: Option<Value>,
    /// When the next one may be built, for a view that is bundled.
    pub next: Option<Instant>,
    /// Something changed since it was built.
    pub waits: bool,
}

impl Subscription {
    pub fn new(view: ViewKind, conversation_id: Option<String>) -> Self {
        let limit = if view == ViewKind::ConversationPreview { 60 } else { PAGE };
        Self {
            view,
            conversation_id,
            query: String::new(),
            limit,
            highlight: None,
            #[cfg(feature = "feedback")]
            open: false,
            rev: 0,
            last: None,
            next: None,
            waits: false,
        }
    }

    fn bundled(&self) -> bool {
        matches!(self.view, ViewKind::List | ViewKind::Groups | ViewKind::ConversationPreview)
    }
}

/// Everything one round of views reads, gathered once.
pub struct World {
    /// Everyone a person row may show. The You conversation is never one of them: it shows only as the devices You
    /// row, and without devices facts not at all; its conversation still opens (`you`).
    pub people: Vec<PersonFacts>,
    pub you: Option<PersonFacts>,
    pub profile: ProfileFacts,
    pub now: f64,
    /// With the helper capability `devices`: the profile's computers and the join rows.
    pub devices: Option<szfriends_core::presentation::DevicesFacts>,
    pub join_requests: Vec<szfriends_core::presentation::JoinRequestFacts>,
}

impl State {
    pub fn world(&mut self) -> World {
        let (people, profile, now) = (self.people_facts(), self.profile_facts(), unix_now());
        #[cfg(feature = "online")]
        let profile = {
            let links = self.links_facts(&profile, now);
            szfriends_core::presentation::ProfileFacts { links, ..profile }
        };
        let mut devices = self.devices_facts(now, &people);
        if let Some(you) = devices.you.as_mut() {
            // You are named and pictured as your profile is, and the row shows your newest item.
            you.name = profile.name.clone();
            you.friends_id =
                (profile.friends_id_state != IdState::SettingUp).then(|| profile.friends_id.clone());
            you.picture = profile.picture.clone();
            let id = you.last_preview_item_id.clone();
            devices.you_preview = id.and_then(|id| self.preview_items(std::slice::from_ref(you)).remove(&id));
        }
        let devices = Some(devices);
        let join_requests = self.join_request_facts(now);
        let (you, people): (Vec<PersonFacts>, Vec<PersonFacts>) =
            people.into_iter().partition(|p| p.conversation_id == YOU);
        World { people, you: you.into_iter().next(), profile, now, devices, join_requests }
    }

    /// Rows waiting for an answer other than `conversation_id`'s.
    fn waiting_elsewhere(world: &World, conversation_id: Option<&str>) -> i64 {
        world
            .people
            .iter()
            .filter(|p| Some(p.conversation_id.as_str()) != conversation_id)
            .filter(|p| !p.left_list) // off the list: nothing of theirs waits in it
            .filter(|p| p.relation == Relation::IncomingRequest || p.offers_waiting > 0)
            .count() as i64
    }

    fn nearby_facts(&self) -> NearbyFacts {
        self.nearby_view_facts()
    }

    /// One subscription's data now, or None when what it shows is gone (a conversation whose person was removed
    /// from the store).
    pub fn render(&self, builder: &SnapshotBuilder, subscription: &Subscription, world: &World) -> Option<Value> {
        if subscription.conversation_id.as_deref().is_some_and(chats::is_linked) {
            let elsewhere = Self::waiting_elsewhere(world, None);
            return chats::view(self, builder, subscription, elsewhere, world.now);
        }
        #[cfg(feature = "feedback")]
        if let Some(channel) = subscription.conversation_id.as_deref().and_then(super::feedback::channel_of) {
            return self.channel_view(builder, subscription, channel, Self::waiting_elsewhere(world, None), world.now);
        }
        let person = || {
            let id = subscription.conversation_id.as_deref()?;
            world.people.iter().chain(&world.you).find(|p| p.conversation_id == id)
        };
        let elsewhere = Self::waiting_elsewhere(world, subscription.conversation_id.as_deref());
        Some(match subscription.view {
            ViewKind::Groups => {
                let mut groups = self.store.groups_view().ok()?;
                for group in groups["groups"].as_array_mut()? {
                    #[cfg(feature = "translate")]
                    self.translate_group_row(builder, group);
                    self.describe_mute(group);
                    builder.finish_group(group);
                    self.describe_group_files(builder, group);
                    self.describe_group_members(builder, group, false);
                }
                groups
            }
            ViewKind::GroupConversation => {
                let gid = subscription.conversation_id.as_deref()?;
                let mut group = self.store.group_window(gid, subscription.limit, subscription.highlight.as_deref())
                    .or_else(|_| self.store.group_view(gid, PAGE)).ok()?;
                self.describe_mute(&mut group);
                builder.finish_group(&mut group);
                self.describe_group_files(builder, &mut group);
                self.describe_group_members(builder, &mut group, true);
                group
            },
            ViewKind::Badge => builder.badge(&world.people, world.join_requests.len()),
            ViewKind::List => {
                #[cfg_attr(not(feature = "translate"), allow(unused_mut))]
                let mut previews = self.preview_items(&world.people);
                #[cfg(feature = "translate")]
                self.translate_previews(builder, &world.people, &mut previews);
                let mut list = builder.list(&world.people, &previews, &world.profile, &subscription.query, world.now);
                if world.devices.is_some() {
                    list["join_requests"] = builder.join_request_rows(&world.join_requests, world.now);
                }
                let mut list = builder.list_with_devices(list, &world.people, &subscription.query, world.now);
                if builder.audience().has("szchat.updates") {
                    if let Some([android, macos]) = self.szchat_update() {
                        list["szchat_update"] = json!({"android": android, "macos": macos});
                    }
                }
                self.privacy_views(builder, &mut list, false, world);
                if builder.audience().has(chats::CAPABILITY) && !self.removed_computer() {
                    chats::list(self, builder, subscription, &mut list, world.now);
                }
                list
            }
            ViewKind::Nearby => builder.nearby(&self.nearby_facts(), &world.profile, &subscription.query, world.now),
            ViewKind::Details => {
                let mut person = person()?.clone();
                person.comparison_number = self.comparison_number_of(&person.conversation_id);
                person.compare = self.compare_facts(&person.conversation_id);
                builder.details(&person, elsewhere, world.now)
            }
            ViewKind::Profile => builder.profile(&world.profile, elsewhere),
            ViewKind::Settings => {
                let mut data = builder.settings(&world.profile, &world.people);
                data["mesh"] = self.mesh.settings.json();
                self.auto_files_view(builder, &mut data);
                self.privacy_views(builder, &mut data, true, world);
                data
            },
            ViewKind::Join => builder.join(&self.joining_facts()),
            ViewKind::MyCode => self.my_code_view(builder, world),
            ViewKind::Compare => self.compare_view(builder, person()?),
            ViewKind::AddContact => super::plugins::adding::view(self, builder, subscription, world.now)?,
            ViewKind::Received => builder.received(&self.store.received_files()),
            ViewKind::Conversation | ViewKind::ConversationPreview => {
                let person = person()?;
                let highlight = subscription.highlight.as_deref();
                let (items, earlier, later) = self.conversation_window(&person.conversation_id, subscription.limit, highlight);
                let mut data = builder.conversation(person, &items, earlier, highlight, elsewhere, world.now);
                if later { data["has_later"] = json!(true); }
                if builder.audience().has(COMPARE) && self.compares_now(&person.conversation_id) {
                    data["compare_waiting"] = builder.compare_waiting(person);
                }
                if person.relation == Relation::Friend && builder.audience().one_app {
                    let (conn, chat) = (self.store.connection(), &person.conversation_id);
                    // By the host's word only while nobody of theirs is reached beside us.
                    let host = world.profile.update_need == szfriends_core::presentation::UpdateNeed::Online;
                    let behind = host && self.sessions.live_for(chat).is_none() || super::routes::left_behind(conn, chat);
                    let ours = behind.then(|| builder.update_first(person));
                    let oldest = super::routes::oldest_friend();
                    let theirs = || szfriends_core::store::releases::all_before(conn, chat, oldest);
                    if let Some(banner) = ours.or_else(|| theirs().then(|| builder.friend_updates_first(person))) {
                        data["banner"] = banner;
                    }
                }
                data
            }
        })
    }

    /// Sends `subscription`'s snapshot when it changed; returns whether one was sent.
    pub fn refresh(&mut self, client_id: u64, subscription_id: &str, world: &World) -> bool {
        let began = Instant::now();
        let Some(client) = self.clients.get(&client_id) else { return false };
        let Some(subscription) = client.subscriptions.get(subscription_id) else { return false };
        let mut builder =
            SnapshotBuilder::new(client.audience.clone(), szfriends_core::presentation::AnimalSet::bundled().cloned());
        builder.devices = world.devices.clone();
        builder.cut_off = !self.host_shown;
        let Some(mut data) = self.render(&builder, subscription, world) else { return false };
        if subscription.view == ViewKind::List && client.is_chat_app() {
            data["plugins_revision"] = json!(self.connects.revision());
            data["folders_revision"] = json!(self.carry.revision);
            data["stickers_revision"] = json!(self.stickers.revision());
            #[cfg(feature = "translate")]
            self.translate_work(&client.audience, &mut data);
            #[cfg(feature = "feedback")]
            if client.audience.has(super::feedback::CAPABILITY) && self.feedback.is_on() {
                data["feedback_revision"] = json!(self.feedback.revision());
                if client.audience.has(super::feedback::CHATS) && !self.removed_computer() {
                    self.channels_listed(&builder, &subscription.query, &mut data, world.now);
                }
            }
        }
        if client.audience.has(super::stickers::CAPABILITY) && client.is_chat_app() {
            self.mark_stickers(&mut data);
        }
        #[cfg(feature = "translate")]
        if let Some(chat) = subscription.conversation_id.as_deref().filter(|_| {
            matches!(
                subscription.view,
                ViewKind::Conversation | ViewKind::ConversationPreview | ViewKind::GroupConversation
            ) && client.is_chat_app()
        }) {
            if client.audience.has(super::translate::voice::CAPABILITY) {
                self.voice_shown(chat, &mut data);
            }
            if client.audience.has(super::translate::CAPABILITY) {
                self.translate_shown(chat, client.audience.has(super::translate::SECOND), &mut data);
            }
        }
        let in_chat = matches!(subscription.view, ViewKind::Conversation | ViewKind::ConversationPreview | ViewKind::GroupConversation);
        if in_chat && client.is_chat_app() {
            places_shown(&mut data);
            if client.audience.has(chats::CAPABILITY) && !self.removed_computer() {
                if let Some(id) = subscription.conversation_id.as_deref() {
                    chats::local::shown(self, id, subscription.view == ViewKind::GroupConversation, &mut data);
                }
            }
        }
        if self.devices.missing_seen.take() {
            self.schedule_sync_capture(); // a file moved or deleted here: our other devices hear it is gone
        }
        let Some(client) = self.clients.get_mut(&client_id) else { return false };
        let Some(subscription) = client.subscriptions.get_mut(subscription_id) else { return false };
        if subscription.bundled() {
            subscription.next = Some(Instant::now() + (began.elapsed() * COST).clamp(BUNDLED, BUNDLED_MOST));
        }
        if subscription.last.as_ref() == Some(&data) {
            return false;
        }
        subscription.rev += 1;
        let frame = json!({"type": "snapshot", "subscription": subscription_id, "view": subscription.view.name(),
                           "rev": subscription.rev, "data": data});
        subscription.last = Some(data);
        client.connection.send(&frame)
    }

    /// No view waits for its time when it is brought up to date next.
    pub(super) fn views_at_once(&mut self) {
        let all = self.clients.values_mut().flat_map(|c| c.subscriptions.values_mut());
        all.for_each(|one| one.next = None);
    }

    /// Brings the subscriptions up to date: all of them after a change, else those that waited for their time.
    pub fn update_views(&mut self, changed: bool) {
        let sent = if changed { self.linked_send_view.take() } else { None };
        self.views_due = None;
        if self.clients.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut due: Option<Instant> = None;
        let mut all: Vec<(u64, String)> = vec![];
        let mut first = None;
        for (client, id, one) in self
            .clients
            .iter_mut()
            .flat_map(|(client, c)| c.subscriptions.iter_mut().map(move |(id, one)| (*client, id, one)))
        {
            if !changed && !one.waits {
                continue;
            }
            one.waits = one.next.is_some_and(|at| at > now);
            if one.waits {
                due = due.min(one.next).or(one.next);
            } else {
                if first.is_none() && one.view == ViewKind::Conversation && one.highlight.is_none()
                    && sent.as_ref().is_some_and(|(owner, thread)| *owner == client
                        && one.conversation_id.as_deref() == Some(thread.as_str()))
                {
                    first = Some(all.len());
                }
                all.push((client, id.clone()));
            }
        }
        self.views_due = due;
        if all.is_empty() {
            return;
        }
        if let Some(first) = first {
            // Send the ready tail before any due inbox or preview on the same pass.
            all[..=first].rotate_right(1);
        }
        self.idle.views();
        let world = self.world();
        for (client, subscription) in all {
            self.refresh(client, &subscription, &world);
        }
    }

    /// A new subscription for a client; its first snapshot is sent before the caller replies.
    pub fn subscribe(&mut self, client_id: u64, subscription: Subscription) -> Option<String> {
        self.next_subscription += 1;
        let id = format!("s_{}", self.next_subscription);
        let client = self.clients.get_mut(&client_id)?;
        client.subscriptions.insert(id.clone(), subscription);
        // What came in just now is in its chat already.
        let _ = super::plugins::sync(self.store.connection());
        let world = self.world();
        self.refresh(client_id, &id, &world);
        Some(id)
    }
}

/// The addresses and coordinates in the words of each message, and in their translation: `places`.
fn places_shown(data: &mut Value) {
    use szfriends_core::presentation::places;
    let name = if data["items"].is_array() { "items" } else { "messages" };
    for row in data[name].as_array_mut().into_iter().flatten().filter(|row| row["kind"] != "event") {
        let Some(words) = row["text"].as_str().or_else(|| row["caption"].as_str()) else { continue };
        let found = places::of(words);
        let said = row["translation"]["text"].as_str().map(|text| places::of_translation(text, words)).unwrap_or_default();
        if !found.is_empty() {
            row["places"] = json!(found);
        }
        if !said.is_empty() {
            row["translation"]["places"] = json!(said);
        }
    }
}
