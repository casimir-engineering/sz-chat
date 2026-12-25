//! Which channels the host wakes this phone for (`HOST-PROTOCOL-MAILBOX.md` § Wakes for the feedback channel): those it
//! reads and may notify about. The host then knows that this device reads them.
use super::*;
use sha2::{Digest, Sha256};

impl Mailbox {
    /// Tells the host when they differ from what it last took from this device.
    pub(super) fn tell_channels(&mut self, state: &State) {
        // A computer that runs hears by itself, and nothing wakes one that does not.
        if !self.wake_channel || !(cfg!(any(target_os = "ios", target_os = "android")) || state.notify.test_home) {
            return;
        }
        let request = json!({"type":"mailbox_wake_channel","proofs":state.channel_proofs()});
        let told = fs::read_to_string(self.channels_file()).unwrap_or_else(|_| digest(&json!({"proofs":[]})));
        self.queue.retain(|job| !matches!(job, Job::Request(r) if r["type"] == request["type"]));
        if told != digest(&request) {
            self.queue.push_front(Job::Request(request));
        }
    }

    pub(super) fn channels_told(&self, request: &Value) {
        let _ = fs::write(self.channels_file(), digest(request));
    }

    /// The phone registers anew: the host may have lost what it knew.
    pub(super) fn forget_channels(&mut self) {
        let _ = fs::remove_file(self.channels_file());
    }

    fn channels_file(&self) -> PathBuf {
        self.dir.join("channels")
    }
}

fn digest(request: &Value) -> String {
    hex::encode(Sha256::digest(request["proofs"].to_string()))
}
