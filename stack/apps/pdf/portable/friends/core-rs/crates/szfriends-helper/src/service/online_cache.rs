//! Keep the last usable signed list across restarts so a removed bootstrap
//! endpoint is not needed to learn its replacement.
use super::HostList;
use std::io::{Read, Write};
use std::path::Path;
const NAME: &str = "signed-friends-hosts.json";

pub(super) fn save(dir: &Path, list: &HostList) -> std::io::Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(&list.signed)?;
    f.as_file().sync_all()?;
    f.persist(dir.join(NAME))?;
    Ok(())
}

pub(super) fn load(dir: &Path, pinned: &[[u8; 32]], bootstrap: HostList, test: bool) -> HostList {
    let read = || {
        let mut data = Vec::new();
        std::fs::File::open(dir.join(NAME)).ok()?.take(65537).read_to_end(&mut data).ok()?;
        HostList::from_signed(&data, pinned)
    };
    read().filter(|l| l.version > bootstrap.version && (!test || l.is_loopback_only())).unwrap_or(bootstrap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use szfriends_identity::Identity;
    use szfriends_online::b64::encode_url;

    #[test]
    fn only_newer_signed_lists_survive_add_swap_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let signer = Identity::generate();
        let pins = [signer.public_key()];
        let signed = |version: i64, relays: Vec<&str>| {
            let mut hosts = vec![json!({"id":"home","role":"rendezvous","priority":1,"urls":["ws://localhost/v1"],
                "public_key":encode_url(&pins[0]), "region":"test"})];
            for (i, url) in relays.into_iter().enumerate() {
                hosts.push(json!({"id":format!("r{i}"),"role":"relay","priority":i+2,"urls":["ws://localhost/v1"],
                  "iroh_relay":url,"public_key":encode_url(&pins[0]),"region":"test"}));
            }
            let body = json!({"version":version,"new_id_words":2,"issued_at":"2026-10-14T00:00:00Z","hosts":hosts})
                .to_string();
            let signature = signer.sign(body.as_bytes(), "SZFriends host list v1\n");
            let bytes =
                json!({"payload":encode_url(body.as_bytes()),"sigs":[{"key":"primary","sig":encode_url(&signature)}]})
                    .to_string();
            HostList::from_signed(bytes.as_bytes(), &pins).unwrap()
        };
        let base = signed(1, vec![]);
        let (a, b) = ("http://127.0.0.1:82", "http://127.0.0.1:83");
        for (version, urls) in [(2, vec![a]), (3, vec![a, b]), (4, vec![b, a]), (5, vec![b]), (6, vec![])] {
            let latest = signed(version, urls.clone());
            save(dir.path(), &latest).unwrap();
            let recovered = load(dir.path(), &pins, base.clone(), true);
            assert_eq!(recovered.version, version);
            assert_eq!(recovered.iroh_relays(), urls);
            assert_eq!(recovered.iroh_relay(), urls.first().copied());
            assert_eq!(load(dir.path(), &[[9; 32]], base.clone(), true), base);
        }
        save(dir.path(), &signed(2, vec![a])).unwrap();
        assert_eq!(load(dir.path(), &pins, signed(5, vec![b]), true).iroh_relay(), Some(b));
        save(dir.path(), &signed(9, vec!["https://relay.example"])).unwrap();
        assert_eq!(load(dir.path(), &pins, base.clone(), true), base);
    }
}
