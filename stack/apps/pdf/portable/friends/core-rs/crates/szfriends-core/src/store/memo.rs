//! Reads the helper's loop makes on every pass (who a device speaks for, a person by conversation, the own chain),
//! kept until the store changes. Each read outside a transaction is one of its own, and SQLite's locks and file checks
//! for one cost more than the query: at idle the helper made dozens a second that all answered the same.
//!
//! A value is kept for its connection while that connection's change count (`sqlite3_total_changes`, which every
//! INSERT, UPDATE and DELETE through it raises, a rolled-back one too) and the process's epoch stay the same. The
//! epoch moves at every store's opening, every [`Store::write`](super::Store::write) and batch end, and every rollback,
//! so a value read inside a write that was undone, or before another store in this process wrote the same file, is
//! never answered again.

use std::any::Any;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use rusqlite::Connection;

use super::Result;

static EPOCH: AtomicU64 = AtomicU64::new(0);

/// The connection (by address), its change count, and the epoch.
type Generation = (usize, u64, u64);

struct Kept {
    at: Generation,
    values: HashMap<(&'static str, Vec<u8>), Box<dyn Any + Send>>,
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

fn generation(conn: &Connection) -> Generation {
    (conn as *const Connection as usize, conn.total_changes(), EPOCH.load(Ordering::SeqCst))
}

/// Nothing kept so far is answered again.
pub(crate) fn forget() {
    EPOCH.fetch_add(1, Ordering::SeqCst);
}

/// What `conn` holds now, as a number that changes whenever anything kept could have: for callers that skip work
/// whose inputs are all in the store.
pub(crate) fn version(conn: &Connection) -> u64 {
    let (_, changes, epoch) = generation(conn);
    changes.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ epoch
}

/// `read`'s value for (`kind`, `key`), kept until the store changes. Errors are not kept.
pub(crate) fn kept<T: Clone + Send + 'static>(
    conn: &Connection,
    kind: &'static str,
    key: &[u8],
    read: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let at = generation(conn);
    {
        let guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let value = guard.as_ref().filter(|k| k.at == at).and_then(|k| k.values.get(&(kind, key.to_vec())));
        if let Some(value) = value.and_then(|v| v.downcast_ref::<T>()) {
            return Ok(value.clone());
        }
    }
    let value = read()?;
    if generation(conn) == at {
        let mut guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let kept = guard.get_or_insert_with(|| Kept { at, values: HashMap::new() });
        if kept.at != at {
            *kept = Kept { at, values: HashMap::new() };
        }
        kept.values.insert((kind, key.to_vec()), Box::new(value.clone()));
    }
    Ok(value)
}
