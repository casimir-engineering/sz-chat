//! The service's state made, and each input it handles (mod.rs).

use super::*;

impl State {
    pub(super) fn new(identity: Identity, mut store: Store, input: Sender<Input>, busy: Arc<AtomicBool>) -> Self {
        let test_home = std::env::var_os(crate::state::ENV_STATE_DIR).is_some();
        let fast_setting = store.fast_transfers_enabled();
        let adapters = crate::nearby::adapters(store.state_dir(), test_home, nearby::sink(input.clone()));
        let nearby = nearby::Nearby::new(adapters, store.visibility_deadline());
        let mut capabilities = capabilities(nearby.has_adapter(szfriends_core::nearby::Method::Bluetooth));
        #[cfg(feature = "online")]
        let links = links::LinkShelf::default();
        #[cfg(feature = "online")]
        let online = online::OnlineRoutes::from_environment(
            &identity,
            &mut store,
            input.clone(),
            Box::new(links.clone()),
            nearby.policy.clone(),
        );
        #[cfg(not(feature = "online"))]
        let online = online::OnlineRoutes::from_environment(&identity, &mut store, input.clone());
        let _ = szfriends_core::store::carried::prepare(store.connection());
        let _ = szfriends_core::store::stickers::prepare(store.connection());
        let _ = szfriends_core::store::presence::prepare(store.connection());
        let mut devices = devices::DeviceArea::new(&identity, store.state_dir().join("received"));
        devices.engine.begin_apart(&store);
        let responses = std::sync::Mutex::new(input.clone());
        let responder: crate::notify::Responder = Arc::new(move |response| {
            let _ = responses.lock().unwrap_or_else(|e| e.into_inner()).send(Input::Notify(response));
        });
        let notifier = crate::notify::platform_notifier(store.state_dir(), test_home, responder);
        let notify = notifications::NotifyArea::new(&store, test_home, notifier);
        // Links are made for the Friends host's pages, so only a helper that checks in offers them.
        if online.is_some() {
            capabilities.push("links".to_owned());
            // It reaches friends over the Internet: its words say "online" where they would say only "nearby".
            capabilities.push("online".to_owned());
            #[cfg(all(feature = "online", any(target_os = "ios", target_os = "android")))]
            capabilities.extend(["push.wake.v1".to_owned(), "push.rest.v1".to_owned(), "push.mutes.v1".to_owned(),
                "push.reader.v1".to_owned()]);
        }
        #[cfg(feature = "translate")]
        let translate = translate::Translate::load(&store);
        #[cfg(feature = "translate")]
        if translate.is_on() {
            let own = [translate::CAPABILITY, translate::SECOND, translate::NEAR, translate::voice::CAPABILITY];
            capabilities.extend(own.map(str::to_owned));
        }
        #[cfg(feature = "feedback")]
        let feedback = feedback::Feedback::load(&store);
        #[cfg(feature = "feedback")]
        if feedback.is_on() {
            capabilities.extend([feedback::CAPABILITY, feedback::CHATS].map(str::to_owned));
        }
        let fast_transfers =
            fast_setting && !(test_home && std::env::var_os(ENV_TEST_FAST_TRANSFERS).is_some_and(|v| v == "0"));
        let switched_off = |name: &str| test_home && std::env::var_os(name).is_some_and(|v| v == "0");
        let mut session_capabilities = szfriends_core::session::local_capabilities(fast_transfers);
        // ADR 0019: the Wi-Fi Direct boost, where this device can host or join a direct link.
        let boost = boost::BoostArea::new(store.state_dir(), test_home);
        // ADR 0029: copies still arriving publish where they were asked to, after a restart too.
        let shares = shares::SharesArea::load(store.state_dir());
        for (transfer, folder) in shares.copy_folders() {
            store.set_publish_folder(transfer, folder.clone());
        }
        super::auto_files::resume(&mut store);
        let lanes = !(test_home && std::env::var_os(ENV_TEST_LANES).is_some_and(|v| v == "0"));
        if fast_transfers && lanes && boost.available() {
            session_capabilities |= szfriends_core::wire::consts::CAPABILITY_DIRECT_WIFI_BOOST;
        }
        // ADR 0028 § 4: Friends protocol 3, where this helper takes QUIC beside TCP (none in a test home playing a
        // released helper).
        if fast_transfers && crate::nearby::quic::enabled(test_home) {
            session_capabilities |= szfriends_core::wire::consts::CAPABILITY_PROTOCOL_3;
        }
        if switched_off(ENV_TEST_AES_LANES) {
            session_capabilities &= !szfriends_core::wire::consts::CAPABILITY_AES_LANES;
        }
        if switched_off(ENV_TEST_AES_SESSION) {
            session_capabilities &= !szfriends_core::wire::consts::CAPABILITY_AES_SESSION;
        }
        if switched_off(ENV_TEST_PIECE_ASKS) {
            session_capabilities &= !szfriends_core::wire::consts::CAPABILITY_PIECE_ASKS;
        }
        session_capabilities |= szfriends_core::wire::consts::CAPABILITY_DIRECT_CALLS;
        session_capabilities |= szfriends_core::wire::consts::CAPABILITY_RESTS;
        if let Err(error) = store.start_group_devices(&identity) {
            crate::log!("groups with several devices are off: {error}");
        }
        session_capabilities |= szfriends_core::wire::consts::CAPABILITY_CALLS_ANYWHERE;
        session_capabilities |= szfriends_core::wire::consts::CAPABILITY_CALLS_RESUME;
        session_capabilities |= szfriends_core::wire::consts::CAPABILITY_IROH_FIRST;
        if szfriends_core::store::changes::prepare(store.connection()).is_ok() && !switched_off(ENV_TEST_CHANGES) {
            session_capabilities |= szfriends_core::wire::consts::CAPABILITY_CHANGES;
            if !switched_off(ENV_TEST_GROUP_CHANGES) {
                session_capabilities |= szfriends_core::wire::consts::CAPABILITY_GROUP_CHANGES;
            }
        }
        if fast_transfers && !switched_off(ENV_TEST_GROUP_PULLS) {
            session_capabilities |= szfriends_core::wire::consts::CAPABILITY_GROUP_FILES;
        }
        // Only a helper that actually handles signed posts can acknowledge v2.
        // File transfer preferences do not change group eligibility.
        session_capabilities |= szfriends_core::wire::consts::CAPABILITY_GROUPS
            | szfriends_core::wire::consts::CAPABILITY_OWNER_GROUPS;
        if !switched_off(ENV_TEST_COMPRESSED_PARTS) {
            session_capabilities |= szfriends_core::wire::consts::CAPABILITY_CONTENT_LZ4;
        }
        if switched_off(ENV_TEST_COMPRESSED_PARTS) {
            use szfriends_core::wire::consts::{CAPABILITY_COMPRESSED_PARTS, CAPABILITY_LZ4_PARTS};
            session_capabilities &= !(CAPABILITY_COMPRESSED_PARTS | CAPABILITY_LZ4_PARTS);
        }
        Self {
            assistant_tickets: Default::default(),
            carry: Default::default(),
            stickers: Default::default(),
            connects: plugins::Connects::load(&store),
            presence: Default::default(),
            compare: Default::default(),
            #[cfg(feature = "feedback")]
            feedback,
            #[cfg(feature = "translate")]
            translate,
            mesh: mesh::Relay::load(&store),
            bitchat: Default::default(),
            identity,
            store,
            clients: HashMap::new(),
            next_subscription: 0,
            input,
            busy,
            sessions: sessions::Sessions::default(),
            calls: Default::default(),
            group_delivery: Default::default(),
            group_files: Default::default(),
            group_members: Default::default(),
            nearby,
            online,
            #[cfg(feature = "online")]
            mailbox: Default::default(),
            #[cfg(feature="online")]
            radio_mesh: Default::default(),
            #[cfg(feature="online")]
            wakes: Default::default(),
            #[cfg(feature = "online")]
            links,
            #[cfg(feature = "online")]
            links_swept_at: 0.0,
            #[cfg(feature = "online")]
            link_receipts: HashMap::new(),
            #[cfg(feature = "online")]
            next_receipt: 0,
            capabilities,
            finishing: HashMap::new(),
            accepting: Default::default(),
            meter: Default::default(),
            copies_by_blocks: !(test_home && std::env::var_os(ENV_TEST_COPIES_BY_BLOCKS).is_some_and(|v| v == "0")),
            // The settings key `transfers.fast` (on unless it holds 0), read as the helper starts.
            session_capabilities,
            lanes,
            boost,
            shares,
            cellular: Default::default(),
            routes: Default::default(),
            route_rates: if test_home {
                route_rates(&std::env::var(ENV_TEST_ROUTE_RATES).unwrap_or_default())
            } else {
                HashMap::new()
            },
            route_silence: test_home.then(|| std::env::var_os(ENV_TEST_ROUTE_SILENCE).map(Into::into)).flatten(),
            route_buffers: if test_home {
                route_rates(&std::env::var(ENV_TEST_ROUTE_BUFFERS).unwrap_or_default())
            } else {
                HashMap::new()
            },
            route_delays: if test_home {
                route_rates(&std::env::var(ENV_TEST_ROUTE_DELAYS).unwrap_or_default())
            } else {
                HashMap::new()
            },
            devices,
            again: again::AgainArea::default(),
            pulls: pulls::PullArea::default(),
            notify,
            shown_files: Default::default(),
            thumbnails: Default::default(),
            dirty: false,
            linked_send_view: None,
            views_at: None,
            views_due: None,
            moving_shown: Vec::new(),
            carrying_shown: Vec::new(),
            settled_shown: Vec::new(),
            path_meter: Default::default(),
            waiting_shown: Vec::new(),
            host_shown: false,
            gates: Default::default(),
            idle: Default::default(),
            rest: Default::default(),
            stopped: None,
        }
    }

    /// Marks the views for an update after the current input.
    #[track_caller]
    pub fn changed(&mut self) {
        self.idle.dirty(std::panic::Location::caller());
        self.dirty = true;
    }

    pub(super) fn handle(&mut self, input: Input) -> bool {
        match input {
            Input::Connected(connection) => {
                if let Some(client) = connection.client() {
                    #[cfg(feature = "feedback")]
                    self.channels_known(&client);
                    let audience = audience(&client, &self.capabilities);
                    let id = connection.id();
                    self.auto_files_app(&audience);
                    self.clients.insert(id, Client { connection, audience, subscriptions: HashMap::new() });
                    self.calls_app(id, &client.app_id);
                    self.schedule_reconsider();
                    if self.store.group_app(|name| client.capabilities.contains(name)).unwrap_or(false) {
                        self.pump_sync();
                    }
                }
            }
            Input::Intent(connection, frame, reply) => {
                let before = std::mem::take(&mut self.dirty);
                self.intent(&connection, &frame, reply);
                if self.dirty {
                    self.views_at_once(); // what a person did shows without a wait
                }
                self.dirty |= before;
            }
            Input::Disconnected(id) => {
                self.bitchat.disconnected(id);
                self.calls_disconnected(id);
                self.presence_gone(id);
                self.call_history();
                #[cfg(feature = "feedback")]
                self.channels_unwatch(id);
                self.clients.remove(&id);
                self.notify.disconnected(id);
            }
            Input::Notify(response) => {
                let _ = self.notification_response(response);
            }
            Input::System(event) => self.system_event(event),
            Input::Nearby(event) => self.nearby_event(event),
            Input::Link(event) => self.link_event(event),
            #[cfg(feature = "online")]
            Input::Online(event) => self.online_event(event),
            Input::Deferred(work) => work(self),
            #[cfg(feature = "feedback")]
            Input::FeedbackSaved(work) => work(self),
            Input::Shutdown(done) => {
                self.boost_quitting();
                drop(self.online.take());
                let _ = self.store.flush_progress();
                self.stop_nearby();
                self.close_all_sessions();
                self.stopped = Some(done);
                return false;
            }
        }
        true
    }

    pub(super) fn system_event(&mut self, event: SystemEvent) {
        match event {
            // Before sleep, received bytes are made durable at a verified offset; sessions end with the network.
            SystemEvent::Sleep => {
                self.bitchat.stop();
                let _ = self.store.flush_progress();
                crate::events::sleep_flushed(); // a Mac holds its sleep until now (events.rs)
            }
            SystemEvent::Wake | SystemEvent::NetworkChanged => {
                if event == SystemEvent::NetworkChanged {
                    crate::log!("network changed: local status read again, LAN restarted, routes raced again");
                }
                #[cfg(feature = "feedback")]
                self.feedback_woke();
                #[cfg(feature = "translate")]
                self.translate_network_changed(true);
                self.routes.network_changed();
                self.last_known_soon();
                if let Some(online) = &self.online {
                    online.network_changed();
                }
                // After wake everything is looked for again; a network change moves the LAN only: Bluetooth does
                // not ride the network, and restarting it would end its links (a transfer's fallback when Wi-Fi goes).
                if event == SystemEvent::Wake {
                    self.restart_nearby_after_wake();
                } else {
                    self.restart_lan_after_network_move();
                }
            }
        }
    }
}
