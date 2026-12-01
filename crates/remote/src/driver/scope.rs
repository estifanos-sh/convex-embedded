//! The scope a host publishes: its entries by subscription key, and how many read each retained
//! result.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use super::RemoteSubscription;

/// A scope entry's key: the digest of its query, held once and shared by the scope, the rows
/// lane's sets of entries and each page opened for it. A thin pointer, so each set of entries
/// pays a word for it; the store keeps it as its thirty-two bytes, and its text is the digest in
/// lowercase hex.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key(Arc<value::Digest>);

impl Key {
    pub(crate) fn of(subscription: &RemoteSubscription) -> Self {
        Self(Arc::new(super::remote_subscription_key(subscription)))
    }

    /// The key a held page's record names, as [`Self::hex`] spells it.
    pub(crate) fn decode(text: &str) -> Option<Self> {
        value::Hex::array::<32>(text).map(|digest| Self(Arc::new(digest)))
    }

    pub(crate) fn hex(&self) -> String {
        value::Hex::encode(&*self.0)
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hex())
    }
}

/// The published scope, keyed once by each entry's subscription key when it is written, so no
/// lookup re-encodes an entry, and counted by result key, so whether any entry still reads a
/// retained result is a lookup, never a walk of the scope. The keys no entry reads any more are
/// kept until the rows lane takes them, so a result whose last page left while an entry still
/// read it is swept once that entry leaves or reads another key.
#[derive(Default)]
pub(crate) struct Scope {
    entries: BTreeMap<Key, Arc<RemoteSubscription>>,
    readers: BTreeMap<ResultKey, u32>,
    unread: BTreeSet<String>,
}

impl Scope {
    #[must_use]
    pub(crate) fn get(&self, key: &Key) -> Option<&Arc<RemoteSubscription>> {
        self.entries.get(key)
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether an entry reads the retained result `key`.
    #[must_use]
    pub(crate) fn reads(&self, key: &str) -> bool {
        self.readers.contains_key(key)
    }

    pub(crate) fn insert(&mut self, key: Key, subscription: Arc<RemoteSubscription>) {
        *self
            .readers
            .entry(ResultKey(Arc::clone(&subscription)))
            .or_default() += 1;
        if let Some(before) = self.entries.insert(key, subscription) {
            self.release(&before.result_cache_key);
        }
    }

    pub(crate) fn remove(&mut self, key: &Key) {
        if let Some(before) = self.entries.remove(key) {
            self.release(&before.result_cache_key);
        }
    }

    /// The result keys no entry has read since the last call.
    pub(crate) fn unread(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.unread)
    }

    fn release(&mut self, key: &str) {
        if let Some(count) = self.readers.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                self.readers.remove(key);
                self.unread.insert(key.to_owned());
            }
        }
    }
}

pub(crate) struct ResultKey(pub Arc<RemoteSubscription>);

impl Borrow<str> for ResultKey {
    fn borrow(&self) -> &str {
        &self.0.result_cache_key
    }
}

impl PartialEq for ResultKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.result_cache_key == other.0.result_cache_key
    }
}

impl Eq for ResultKey {}

impl PartialOrd for ResultKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ResultKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.result_cache_key.cmp(&other.0.result_cache_key)
    }
}
