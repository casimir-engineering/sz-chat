//! The Mac's key store (`SZFriendsKeychainKeyStore.m`): a generic password in the login keychain, service
//! `Shenzhen Friends`, account the key's name (`identity`), this device only and readable after the first unlock,
//! never synchronised. Created and read only by the helper and never with a prompt; an item that exists but cannot
//! be read without asking (another signature's helper made it, a locked keychain) is unavailable, never absent, so no
//! second identity is made beside it. Add only, never update; delete through item references, which works for an
//! item a differently signed helper made.
//!
//! A test home never reaches it: `key_store` gives `$SZFRIENDS_STATE_DIR` homes a 0600 file store of their own.

use szfriends_helper_sys::macos::keychain;
use szfriends_identity::keystore::{name_is_valid, KeyStore};
use szfriends_identity::IdentityError;
use zeroize::Zeroizing;

/// The item's service (`SZFriendsKeychainService`).
pub const SERVICE: &str = "Shenzhen Friends";

/// Room for the secret (the identity item is 133 bytes).
const CAPACITY: usize = 4096;

#[derive(Debug, Default)]
pub struct KeychainKeyStore;

impl KeyStore for KeychainKeyStore {
    fn secret(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, IdentityError> {
        if !name_is_valid(name) {
            return Err(IdentityError::Unavailable);
        }
        let mut buffer = Zeroizing::new(vec![0u8; CAPACITY]);
        match keychain::read(SERVICE, name, &mut buffer) {
            Ok(Some(length)) => {
                buffer.truncate(length);
                Ok(Some(buffer))
            }
            Ok(None) => Ok(None),
            Err(status) => {
                crate::log!("the Friends key is in the keychain but cannot be read without asking ({status})");
                Err(IdentityError::Unavailable)
            }
        }
    }

    fn store(&self, name: &str, secret: &[u8]) -> Result<(), IdentityError> {
        if !name_is_valid(name) {
            return Err(IdentityError::StoreFailed);
        }
        keychain::add(SERVICE, name, secret).map_err(|status| {
            if status == keychain::ERR_SEC_DUPLICATE_ITEM {
                crate::log!("a Friends key already exists in the keychain; it was not replaced");
            } else {
                crate::log!("the Friends key could not be saved in the keychain ({status})");
            }
            IdentityError::StoreFailed
        })
    }

    fn delete(&self, name: &str) -> Result<(), IdentityError> {
        if !name_is_valid(name) {
            return Err(IdentityError::StoreFailed);
        }
        keychain::delete(SERVICE, name).map_err(|status| {
            crate::log!("the Friends key could not be removed from the keychain ({status})");
            IdentityError::StoreFailed
        })
    }
}
