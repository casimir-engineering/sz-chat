//! The host files a mailbox under the first key of a profile. A friend stored under another of their devices (it asked
//! us itself, without its device list) has theirs under a key we do not know them by: nothing would reach their phone
//! while it sleeps. That device's own list says which key it is. Nothing else in the list is used: items are sealed
//! for the stored device alone, and the friend stays the device we know.
use super::*;
use szfriends_core::identity::chain::DeviceChain;

const FILE: &str = "mailbox/addresses.json";

fn read(store: &Store) -> Vec<Value> {
    let bytes = fs::read(store.state_dir().join(FILE)).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn write(store: &Store, addresses: &[Value]) -> Option<()> {
    let path = store.state_dir().join(FILE);
    fs::create_dir_all(path.parent()?).ok()?;
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent()?).ok()?;
    serde_json::to_writer(&mut tmp, addresses).ok()?;
    tmp.as_file().sync_all().ok()?;
    tmp.persist(path).ok().map(drop)
}

fn is_for(address: &Value, person: &Person) -> bool {
    trusted(person)
        && address["conversation"] == person.conversation_id.as_str()
        && key(&address["device"]) == person.identity_key
}

/// Whose mailbox takes what is meant for `person`: their key, or the one their stored device's list begins at.
pub(super) fn of(store: &Store, person: &Person) -> Option<Key> {
    let known = person.identity_key?;
    let first = read(store).iter().find(|a| is_for(a, person)).and_then(|a| key(&a["first"]));
    // Someone we know by that first key as well: which of the two is meant is not ours to say.
    Some(first.filter(|first| matches!(store.person_with_identity_key(first), Ok(None))).unwrap_or(known))
}

/// Whether the friend is kept under another of their devices' keys: they go by the first key themselves, so the two
/// sides would work out different comparison codes.
pub(in crate::service) fn other_key(store: &Store, conversation: &str) -> bool {
    read(store).iter().any(|a| a["conversation"] == conversation && key(&a["first"]) != key(&a["device"]))
}

/// `chain` came from the stored device of `person` over its own session, verifies and names it (nearby/chain.rs). The
/// first one counts, then only one that continues it.
pub(in crate::service) fn learn(store: &Store, person: &Person, chain: &DeviceChain) -> bool {
    let Some(device) = person.identity_key.filter(|_| trusted(person)) else { return false };
    if !chain.authorizes(&device)
        || devices::own_chain(store.connection()).ok().flatten().is_some_and(|own| own.root_key() == chain.root_key())
    {
        return false;
    }
    let mut addresses = read(store);
    if let Some(old) = addresses.iter().find(|a| is_for(a, person)) {
        let heads: Option<Vec<Key>> = old["heads"].as_array().and_then(|h| h.iter().map(key).collect());
        let continues = key(&old["first"]).as_ref() == Some(chain.root_key())
            && heads.is_some_and(|h| h.iter().all(|hash| chain.contains_link(hash)) && h.as_slice() != chain.heads());
        if !continues {
            return false;
        }
    }
    addresses.retain(|a| !is_for(a, person));
    addresses.push(json!({
        "conversation": person.conversation_id,
        "device": hex::encode(device),
        "first": hex::encode(chain.root_key()),
        "heads": chain.heads().iter().map(hex::encode).collect::<Vec<_>>(),
    }));
    write(store, &addresses).is_some()
}

/// Goes with the friend: removed, blocked, or known by another key now.
pub(in crate::service) fn forget_left(store: &Store) {
    let addresses = read(store);
    let kept: Vec<Value> = addresses
        .iter()
        .filter(|a| {
            let person = a["conversation"].as_str().and_then(|c| store.person_with_conversation(c).ok().flatten());
            person.is_some_and(|p| is_for(a, &p))
        })
        .cloned()
        .collect();
    if kept.len() != addresses.len() {
        write(store, &kept);
    }
}
