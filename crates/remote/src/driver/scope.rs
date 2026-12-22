//! docs/spec/sync/remote.yaml, Scoped

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use super::RemoteSubscription;

/// docs/spec/sync/remote.yaml, Scoped
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(Arc<value::Digest>);

impl Key {
    #[must_use]
    pub fn of(subscription: &RemoteSubscription) -> Self {
        Self(Arc::new(super::remote_subscription_key(subscription)))
    }

    /// docs/spec/sync/remote.yaml, Scoped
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

/// docs/spec/sync/remote.yaml, Scoped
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

    /// docs/spec/sync/remote.yaml, Scoped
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

    /// docs/spec/sync/remote.yaml, Scoped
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

/// docs/spec/sync/remote.yaml, Scoped
pub struct ResultKey(pub Arc<RemoteSubscription>);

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

/// docs/spec/sync/remote.yaml, Scoped
#[cfg(feature = "counters")]
pub struct Unpinned {
    _scope: Scope,
}

#[cfg(feature = "counters")]
impl Unpinned {
    /// docs/spec/sync/remote.yaml, Scoped
    #[must_use]
    pub fn ending(end: String) -> RemoteSubscription {
        RemoteSubscription {
            pull_fn: "pages:list".into(),
            pull_args: value::Value::Null,
            result_cache_key: "result".into(),
            cursor: None,
            end: Some(Box::new(value::Value::String(end))),
        }
    }

    /// docs/spec/sync/remote.yaml, Scoped
    #[must_use]
    pub fn new(width: usize) -> Self {
        let mut scope = Scope::default();
        for end in ["w".repeat(width), "s".to_owned()] {
            let subscription = Arc::new(Self::ending(end));
            scope.insert(Key::of(&subscription), subscription);
        }
        Self { _scope: scope }
    }
}
