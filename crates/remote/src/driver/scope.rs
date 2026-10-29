//! The scope a host publishes: its entries by subscription key, and how many read each retained
//! result.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::RemoteSubscription;

/// The published scope, keyed once by each entry's subscription key when it is written, so no
/// lookup re-encodes an entry, and counted by result key, so whether any entry still reads a
/// retained result is a lookup, never a walk of the scope. The keys no entry reads any more are
/// kept until the rows lane takes them, so a result whose last page left while an entry still
/// read it is swept once that entry leaves or reads another key.
#[derive(Default)]
pub(crate) struct Scope {
    entries: BTreeMap<String, Arc<RemoteSubscription>>,
    readers: BTreeMap<String, usize>,
    unread: BTreeSet<String>,
}

impl Scope {
    #[must_use]
    pub(crate) fn get(&self, key: &str) -> Option<&Arc<RemoteSubscription>> {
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

    pub(crate) fn insert(&mut self, key: String, subscription: Arc<RemoteSubscription>) {
        *self
            .readers
            .entry(subscription.result_cache_key.clone())
            .or_default() += 1;
        if let Some(before) = self.entries.insert(key, subscription) {
            self.release(&before.result_cache_key);
        }
    }

    pub(crate) fn remove(&mut self, key: &str) {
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
