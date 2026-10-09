//! The scope a host publishes: its entries by subscription key, and how many read each retained
//! result.

use std::collections::BTreeMap;

use super::RemoteSubscription;

/// The published scope, keyed once by each entry's subscription key when it is written, so no
/// lookup re-encodes an entry, and counted by result key, so whether any entry still reads a
/// retained result is a lookup, never a walk of the scope.
#[derive(Default)]
pub(crate) struct Scope {
    entries: BTreeMap<String, RemoteSubscription>,
    readers: BTreeMap<String, usize>,
}

impl Scope {
    #[must_use]
    pub(crate) fn get(&self, key: &str) -> Option<&RemoteSubscription> {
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

    pub(crate) fn insert(&mut self, key: String, subscription: RemoteSubscription) {
        *self
            .readers
            .entry(subscription.result_cache_key.clone())
            .or_default() += 1;
        if let Some(before) = self.entries.insert(key, subscription) {
            self.unread(&before.result_cache_key);
        }
    }

    pub(crate) fn remove(&mut self, key: &str) {
        if let Some(before) = self.entries.remove(key) {
            self.unread(&before.result_cache_key);
        }
    }

    fn unread(&mut self, key: &str) {
        if let Some(count) = self.readers.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                self.readers.remove(key);
            }
        }
    }
}
