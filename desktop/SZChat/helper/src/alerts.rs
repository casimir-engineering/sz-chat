// Forward the same Friends notifications as the mobile hosts. Only our private,
// kernel-checked parent connection can receive previews. No files or stdout.
use serde_json::{json, Value};
use std::sync::Arc;
use szfriends_contract::handshake::ClientInfo;
use szfriends_helper::events::SystemEvent;
use szfriends_helper::notify::{Notifier, Open, Permission, Request};
use szfriends_helper::presentation::Presentation;
use szfriends_helper::server::{Connection, Reply};
use szfriends_helper::service::reset::Resettable;

struct Parent(Connection);

impl Notifier for Parent {
    fn post(&self, request: &Request) {
        let mut body = request.to_json();
        // Clicks are routed by the host. No URL handler or external opener.
        body.as_object_mut().unwrap().remove("open");
        self.0.send(&json!({"type":"szchat.notification", "request":body}));
    }

    fn withdraw(&self, thread: &str) {
        self.0.send(&json!({"type":"szchat.withdraw", "thread":thread}));
    }

    fn withdraw_some(&self, thread: &str, keys: &[String], left: &[Request]) {
        let left: Vec<Value> = left.iter().map(Request::to_json).collect();
        self.0.send(&json!({"type":"szchat.withdraw", "thread":thread, "keys":keys, "left":left}));
    }

    // The parent application owns authorization and the OS notification center.
    fn permission(&self) -> Permission { Permission::NotNeeded }
    fn ask(&self) {}
    fn open(&self, _: &Open) {}
}

pub struct Desktop(pub Arc<Resettable>);

impl Desktop {
    fn attach(&self, connection: &Connection) {
        if !connection.client().is_some_and(|client| client.capabilities.contains("szchat.notifications")) {
            return;
        }
        if let Some(service) = self.0.service() {
            service.install_notifier(Arc::new(Parent(connection.clone())));
        }
    }
}

impl Presentation for Desktop {
    fn welcome(&self, client: &ClientInfo) -> Value { self.0.welcome(client) }

    fn connected(&self, connection: &Connection) {
        self.0.connected(connection);
        self.attach(connection);
    }

    fn intent(&self, connection: &Connection, intent: &Value, reply: Reply) {
        self.0.intent(connection, intent, reply);
        if intent["type"] == "reset_friends" {
            self.attach(connection);
        }
    }

    fn disconnected(&self, id: u64) { self.0.disconnected(id); }
    fn system_event(&self, event: SystemEvent) { self.0.system_event(event); }
    fn work_in_flight(&self) -> bool { self.0.work_in_flight() }
    fn shutdown(&self) { self.0.shutdown(); }
}
