//! macOS: the notification centre under the helper's bundle, as the Objective-C helper's SZFriendsNotifySystemPoster
//! posts (szfriends-helper-sys's notify.m). Never in a test home, which gets the [`super::FileSink`]; a helper that is
//! not inside a bundle has nothing to post under and posts nothing.

use super::{Notifier, Open, Permission, Request, Responder, Response};

#[derive(Debug)]
pub struct CenterNotifier;

impl CenterNotifier {
    /// None when this process has no bundle to post under.
    pub fn start(responder: Responder) -> Option<Self> {
        use szfriends_helper_sys::macos::notify;
        let on_response = Box::new(move |key: String, action: &str, text: Option<String>| {
            let response = match (action, text) {
                ("reply", Some(text)) if !text.is_empty() => Response::Reply { key, text },
                ("open", _) => Response::Open { key },
                _ => return,
            };
            responder(response);
        });
        // Settings reads the answer again each time it is built (at most every 5 s from the system).
        notify::start(on_response, Box::new(|| {})).then_some(Self)
    }
}

impl Notifier for CenterNotifier {
    fn post(&self, request: &Request) {
        szfriends_helper_sys::macos::notify::post(&request.to_json().to_string());
    }
    fn withdraw(&self, thread: &str) {
        szfriends_helper_sys::macos::notify::withdraw(thread);
    }
    fn permission(&self) -> Permission {
        match szfriends_helper_sys::macos::notify::permission() {
            2 => Permission::Granted,
            1 => Permission::Denied,
            _ => Permission::NotAsked,
        }
    }
    fn ask(&self) {
        szfriends_helper_sys::macos::notify::ask();
    }
    fn open(&self, open: &Open) {
        szfriends_helper_sys::macos::notify::open(&open.url, open.app_path.as_deref());
    }
}

/// How long a helper launched for a click or a reply waits for that response (SZFriendsNotifyForwardLaunchResponse).
const LAUNCH_RESPONSE_WAIT: f64 = 3.0;
/// How long the forwarded reply may take, connection and both intents together.
const FORWARD_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

/// A helper that found another holding the lock, launched by macOS (its parent is launchd, never an app's spawner):
/// macOS launched it for a click or a reply on a notification, which it hands to the running helper before leaving
/// (ADR 0017; the Objective-C helper's `SZFriendsNotifyForwardLaunchResponse`). Never in a test home, where nothing
/// touches the notification centre, and never for a helper an app spawned.
pub fn forward_launch_response_if_launched_for_one(state: &crate::state::StateDir) {
    let launched_by_launchd = rustix::process::getppid().is_some_and(|parent| parent.as_raw_nonzero().get() == 1);
    if std::env::var_os(crate::state::ENV_STATE_DIR).is_some() || !launched_by_launchd {
        return;
    }
    let Some(response) = szfriends_helper_sys::macos::notify::launch_response(LAUNCH_RESPONSE_WAIT) else { return };
    let request: serde_json::Value =
        response.request.as_deref().and_then(|json| serde_json::from_str(json).ok()).unwrap_or_default();
    match response.action.as_str() {
        // Where the notification said a click goes, as the running helper's own click would open it.
        "open" => {
            if let Some(url) = request["open"]["url"].as_str() {
                szfriends_helper_sys::macos::notify::open_now(url, request["open"]["app_path"].as_str());
            }
        }
        "reply" => {
            let text = response.text.filter(|text| !text.is_empty());
            if let (Some(conversation), Some(text)) = (request["conversation_id"].as_str(), text) {
                if let Err(error) = forward_reply(state, conversation, &text) {
                    crate::log!("a reply from a notification was not forwarded: {error}");
                }
            }
        }
        _ => {}
    }
}

/// The reply as the person typed it, through the running helper: sent as `send_message` is, then the conversation
/// opened for a moment, which marks it read there (and withdraws its notifications).
fn forward_reply(state: &crate::state::StateDir, conversation: &str, text: &str) -> std::io::Result<()> {
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut connection = crate::client::connect(state).map_err(|error| std::io::Error::other(error.to_string()))?;
    // Past the patience the stream is closed under the reads below, which then fail.
    let gave_up = std::sync::Arc::new(AtomicBool::new(false));
    let (stream, flag) = (connection.stream(), gave_up.clone());
    std::thread::spawn(move || {
        std::thread::sleep(FORWARD_PATIENCE);
        flag.store(true, Ordering::SeqCst);
        stream.close();
    });
    let app = crate::client::AppInfo {
        app_id: "com.intuition.shenzhenfriends".into(),
        app_name: "Shenzhen Friends".into(),
        app_version: "1".into(),
        toolkit: "appkit".into(),
        reveal_in: "Finder".into(),
        capabilities: Vec::new(),
        open_formats: Vec::new(),
        locale: "en".into(),
        url_scheme: None,
    };
    let welcome = connection.hello(&app, None)?;
    if welcome["type"] != "welcome" {
        return Err(std::io::Error::other("the running helper refused the connection"));
    }
    let mut token = [0u8; 16];
    szfriends_crypto::random_bytes(&mut token);
    let token = hex::encode(token);
    let send = json!({"type": "send_message", "id": "2", "conversation_id": conversation, "text": text,
                      "client_token": token});
    if intent(&mut connection, &send)? {
        intent(&mut connection, &json!({"type": "open_conversation", "id": "3", "conversation_id": conversation}))?;
    }
    connection.close();
    if gave_up.load(Ordering::SeqCst) {
        return Err(std::io::Error::from(std::io::ErrorKind::TimedOut));
    }
    Ok(())
}

/// Sends one intent and waits for its reply: whether it succeeded.
fn intent(connection: &mut crate::client::ClientConnection, frame: &serde_json::Value) -> std::io::Result<bool> {
    connection.send(frame)?;
    loop {
        match connection.next_frame()? {
            Some(reply) if reply["type"] == "reply" && reply["re"] == frame["id"] => return Ok(reply["ok"] == true),
            Some(_) => continue,
            None => return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof)),
        }
    }
}
