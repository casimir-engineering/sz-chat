//! Content that came without its events (`fill.rs`): asked for from every device of the person that knows this, as often as
//! a session begins, and given to one that may have it.

use super::*;
use crate::store::{linked, sync_log};

const ASKED_AT_ONCE: usize = 100;
const NAME: usize = 32 + 8;

fn names(data: &[u8]) -> Option<Vec<([u8; 32], u64)>> {
    let one = |at: &[u8]| Some((at[..32].try_into().ok()?, u64::from_be_bytes(at[32..].try_into().ok()?)));
    (data.len() % NAME == 0).then(|| data.chunks_exact(NAME).filter_map(one).collect())
}

impl SyncExchange {
    pub(super) fn ask_missing(&mut self, engine: &SyncEngine, store: &Store) {
        let both = [&self.peer_key, &engine.device_key()].iter().all(|device| apart::takes(&store.conn, device));
        if self.asked.1 || !both || !engine.withheld_ready(store) {
            return;
        }
        let held = encode_vector(self.peer_vector.as_ref().unwrap_or(&Vector::new()));
        let held = szfriends_crypto::blake2b::<20>(None, &[&held]);
        let after = if self.asked.0 < 0 { apart::asked(&store.conn, &self.peer_key, &held) } else { self.asked.0 };
        self.asked.0 = after;
        let Ok((missing, old, up_to)) = apart::missing(&store.conn, &self.peer_key, after, ASKED_AT_ONCE) else {
            return;
        };
        if missing.is_empty() {
            return;
        }
        self.asked = (up_to, true);
        let mut message = vec![LACK, u8::from(old)];
        for (author, seq) in missing {
            message.extend_from_slice(&author);
            message.extend_from_slice(&seq.to_be_bytes());
        }
        self.outgoing.push(message);
    }

    pub(super) fn receive_lack(&mut self, engine: &SyncEngine, store: &Store, message: &[u8]) -> Result<(), SyncError> {
        let malformed = || SyncError::Malformed("LACK");
        let (old, wanted) = message[1..].split_first().ok_or_else(malformed)?;
        let wanted = names(wanted).filter(|all| all.len() <= ASKED_AT_ONCE).ok_or_else(malformed)?;
        engine.withheld_ready(store);
        // Only a device that keeps to it asks. What it says of itself (STATUS) may come after this.
        let _ = apart::note(&store.conn, &self.peer_key);
        let _ = linked::note_ends(&store.conn, &self.peer_key);
        let mut answer = vec![FILL, 0];
        for (author, seq) in wanted {
            let Ok(Some(event)) = sync_log::event_with(&store.conn, &author, seq) else { continue };
            let Some(event) = Event::from_log(&event) else { continue };
            let rule = engine.rule_of(store, &event);
            let mut one = Vec::new();
            match &event.body {
                // Missing here as well: another device may have it.
                None if apart::withheld(&store.conn, &author, seq).is_some() => continue,
                Some(_) if rule.any() && !apart::may(&store.conn, rule, &self.peer_key) => continue,
                // It was given to that device then, which has deleted it since.
                Some(_) if *old == 1 && rule.any() && apart::had(&store.conn, &self.peer_key, &author, seq) => continue,
                Some(body) if rule.any() || engine.held_back(store, &event) => {
                    one.push(1);
                    one.extend_from_slice(&(event.header.len() as u16).to_be_bytes());
                    one.extend_from_slice(&event.header);
                    one.extend_from_slice(&(body.len() as u32).to_be_bytes());
                    one.extend_from_slice(body);
                }
                // Deleted here, or nothing that was ever held back.
                _ => {
                    one.push(0);
                    one.extend_from_slice(&author);
                    one.extend_from_slice(&seq.to_be_bytes());
                }
            }
            if answer.len() + one.len() > MESSAGE_MAX {
                self.outgoing.push(std::mem::replace(&mut answer, vec![FILL, 0]));
            }
            answer.extend_from_slice(&one);
        }
        answer[1] = 1;
        self.outgoing.push(answer);
        Ok(())
    }

    pub(super) fn receive_fill(
        &mut self,
        engine: &mut SyncEngine,
        store: &Store,
        message: &[u8],
    ) -> Result<(), SyncError> {
        let malformed = || SyncError::Malformed("FILL");
        let root = engine.root_key(store).ok_or(SyncError::Inactive)?;
        let (mut given, mut gone) = (Vec::new(), Vec::new());
        let mut rest = message.get(2..).ok_or_else(malformed)?;
        while let Some((what, after)) = rest.split_first() {
            let mut data = after;
            let mut take = |length: usize| {
                let (head, tail) = data.split_at_checked(length).ok_or_else(malformed)?;
                data = tail;
                Ok::<_, SyncError>(head)
            };
            match what {
                0 => gone.extend(names(take(NAME)?).ok_or_else(malformed)?),
                1 => {
                    let length = u16::from_be_bytes(take(2)?.try_into().expect("2")) as usize;
                    let header = take(length)?;
                    let length = u32::from_be_bytes(take(4)?.try_into().expect("4")) as usize;
                    if length > BODY_MAX {
                        return Err(malformed());
                    }
                    given.push(Event::verified(header, Some(take(length)?), &root)?);
                }
                _ => return Err(malformed()),
            }
            rest = data;
        }
        engine.fill(store, &given);
        for (author, seq) in &gone {
            let _ = apart::gone(&store.conn, (author, *seq), &self.peer_key, &engine.device_key(), &root);
        }
        if message[1] == 1 {
            let held = encode_vector(self.peer_vector.as_ref().unwrap_or(&Vector::new()));
            let held = szfriends_crypto::blake2b::<20>(None, &[&held]);
            let _ = apart::note_asked(&store.conn, &self.peer_key, &held, self.asked.0);
            self.asked.1 = false;
            self.pump(engine, store);
        }
        Ok(())
    }
}
