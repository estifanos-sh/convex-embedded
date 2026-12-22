//! docs/spec/runtime/dispatch.yaml, Scoped

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use std::sync::Arc;

use remote::{Key, RemoteScope, RemoteSubscription, ResultKey};
use value::Digest;

use crate::few::Few;

pub(super) type Watch = u32;

/// docs/spec/runtime/dispatch.yaml, Scoped
pub(super) struct Held {
    pull: Key,
    canonical: Canonical,
}

impl Held {
    pub(super) fn new(subscription: RemoteSubscription) -> Self {
        Self {
            pull: Key::of(&subscription),
            canonical: Canonical {
                pin: subscription.pin().map(Arc::new),
                subscription: Arc::new(subscription),
            },
        }
    }

    pub(super) fn subscription(&self) -> &RemoteSubscription {
        &self.canonical.subscription
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    pub(super) fn shared(&self) -> Arc<RemoteSubscription> {
        Arc::clone(&self.canonical.subscription)
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn same(&self, other: &Self) -> bool {
        self.pull == other.pull && self.canonical == other.canonical
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn key(&self) -> &str {
        self.canonical.key()
    }
}

/// docs/spec/runtime/dispatch.yaml, Scoped
#[derive(Clone)]
struct Canonical {
    subscription: Arc<RemoteSubscription>,
    pin: Option<Arc<Digest>>,
}

impl Canonical {
    fn key(&self) -> &str {
        &self.subscription.result_cache_key
    }
}

impl PartialEq for Canonical {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Canonical {}

impl PartialOrd for Canonical {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Canonical {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key()
            .cmp(other.key())
            .then_with(|| self.pin.cmp(&other.pin))
    }
}

/// docs/spec/runtime/dispatch.yaml, Scoped
struct Subscribed {
    canonical: Canonical,
    holders: NonZeroU32,
}

impl Borrow<Canonical> for Subscribed {
    fn borrow(&self) -> &Canonical {
        &self.canonical
    }
}

impl PartialEq for Subscribed {
    fn eq(&self, other: &Self) -> bool {
        self.canonical == other.canonical
    }
}

impl Eq for Subscribed {}

impl PartialOrd for Subscribed {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Subscribed {
    fn cmp(&self, other: &Self) -> Ordering {
        self.canonical.cmp(&other.canonical)
    }
}

/// docs/spec/runtime/dispatch.yaml, Scoped
#[derive(Default)]
struct Pull {
    held: Few<Subscribed>,
    sent: Option<Canonical>,
}

/// docs/spec/runtime/dispatch.yaml, Scoped
#[derive(Default)]
struct Read {
    watches: Few<Watch>,
    told: Told,
}

/// docs/spec/runtime/dispatch.yaml, Scoped
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Told {
    #[default]
    Unsent,
    Sent(NonZeroU32),
    /// docs/spec/queries/watches.yaml, Call
    Landed(NonZeroU32),
}

impl Told {
    const fn send(self) -> Self {
        match self {
            Self::Unsent => Self::Sent(NonZeroU32::MIN),
            Self::Sent(count) => Self::Sent(count.saturating_add(1)),
            Self::Landed(count) => Self::Landed(count.saturating_add(1)),
        }
    }

    /// docs/spec/queries/watches.yaml, Replaced
    fn unsend(self) -> Self {
        let less = |count: NonZeroU32| NonZeroU32::new(count.get() - 1);
        match self {
            Self::Unsent => Self::Unsent,
            Self::Sent(count) => less(count).map_or(Self::Unsent, Self::Sent),
            Self::Landed(count) => less(count).map_or(Self::Unsent, Self::Landed),
        }
    }

    const fn land(self) -> Self {
        match self {
            Self::Unsent => Self::Unsent,
            Self::Sent(count) | Self::Landed(count) => Self::Landed(count),
        }
    }
}

#[derive(Default)]
pub(super) struct Scope {
    /// docs/spec/runtime/dispatch.yaml, Scoped
    pulls: BTreeMap<Key, Pull>,
    /// docs/spec/runtime/dispatch.yaml, Scoped
    results: BTreeMap<ResultKey, Read>,
    /// docs/spec/runtime/dispatch.yaml, Scoped
    dirty: BTreeSet<Key>,
}

impl Scope {
    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn moved(&self) -> bool {
        !self.dirty.is_empty()
    }

    pub(super) fn hold(&mut self, watch: Watch, held: &Held) {
        let pull = self.pulls.entry(held.pull.clone()).or_default();
        let subscribed = if let Some(subscribed) = pull.held.take(&held.canonical) {
            Subscribed {
                holders: subscribed.holders.saturating_add(1),
                ..subscribed
            }
        } else {
            self.dirty.insert(held.pull.clone());
            Subscribed {
                canonical: held.canonical.clone(),
                holders: NonZeroU32::MIN,
            }
        };
        pull.held.insert(subscribed);
        self.results
            .entry(ResultKey(held.shared()))
            .or_default()
            .watches
            .insert(watch);
    }

    pub(super) fn release(&mut self, watch: Watch, held: &Held) {
        if let Some(pull) = self.pulls.get_mut(&held.pull)
            && let Some(subscribed) = pull.held.take(&held.canonical)
        {
            match NonZeroU32::new(subscribed.holders.get() - 1) {
                Some(holders) => {
                    pull.held.insert(Subscribed {
                        holders,
                        ..subscribed
                    });
                }
                None => {
                    self.dirty.insert(held.pull.clone());
                }
            }
        }
        self.read(held.key(), |read| {
            read.watches.remove(&watch);
        });
    }

    fn read(&mut self, key: &str, change: impl FnOnce(&mut Read)) {
        if let Some(read) = self.results.get_mut(key) {
            change(read);
            if read.watches.is_empty() && read.told == Told::Unsent {
                self.results.remove(key);
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn land(&mut self, key: &str) {
        self.read(key, |read| {
            if !read.watches.is_empty() {
                read.told = read.told.land();
            }
        });
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn landed(&self, key: &str) -> bool {
        self.results
            .get(key)
            .is_some_and(|read| matches!(read.told, Told::Landed(_)))
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn holders(&self, key: &str) -> impl Iterator<Item = Watch> + use<'_> {
        self.results
            .get(key)
            .into_iter()
            .flat_map(|read| &read.watches)
            .copied()
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn spanning<'a>(
        &'a self,
        key: &'a str,
        span: usize,
    ) -> impl Iterator<Item = (&'a str, Watch)> + 'a {
        let span = key.get(..span).unwrap_or(key);
        self.results
            .range::<str, _>((std::ops::Bound::Included(span), std::ops::Bound::Unbounded))
            .map(|(held, read)| (&*held.0.result_cache_key, read))
            .take_while(move |(held, _)| held.starts_with(span))
            .flat_map(|(held, read)| read.watches.iter().map(move |watch| (held, *watch)))
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn write(&mut self, whole: bool) -> RemoteScope {
        if whole {
            for pull in self.pulls.values_mut() {
                pull.sent = None;
            }
            self.results.retain(|_, read| {
                read.told = Told::Unsent;
                !read.watches.is_empty()
            });
            self.dirty.extend(self.pulls.keys().cloned());
        }
        let mut scope = RemoteScope::default();
        for key in std::mem::take(&mut self.dirty) {
            let Some(pull) = self.pulls.get_mut(&key) else {
                continue;
            };
            let least = pull.held.first().map(|held| held.canonical.clone());
            if least.is_some() && least == pull.sent {
                continue;
            }
            let replaced = std::mem::replace(&mut pull.sent, least.clone());
            if let Some(least) = least {
                self.read(least.key(), |read| read.told = read.told.send());
                scope.hold.push(least.subscription);
            } else {
                self.pulls.remove(&key);
                // docs/spec/sync/pages.yaml, Held
                scope
                    .leave
                    .extend(replaced.iter().map(|sent| Arc::clone(&sent.subscription)));
            }
            if let Some(replaced) = replaced {
                self.read(replaced.key(), |read| read.told = read.told.unsend());
            }
        }
        scope
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/dispatch.yaml, Scoped
#[cfg(feature = "counters")]
pub struct Pinned {
    watches: u32,
}

#[cfg(feature = "counters")]
impl Pinned {
    #[must_use]
    pub const fn new(watches: u32) -> Self {
        Self { watches }
    }

    fn held(end: String) -> Held {
        Held::new(remote::Unpinned::ending(end))
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    #[must_use]
    pub fn encoded(&self) -> u64 {
        let encoded = || value::ENCODED.load(std::sync::atomic::Ordering::Relaxed);
        let before = encoded();
        let mut scope = Scope::default();
        let wide = Self::held("w".repeat(self.watches as usize));
        scope.hold(0, &wide);
        for watch in 1..=self.watches {
            scope.hold(watch, &Self::held("s".to_owned()));
        }
        for watch in 1..=self.watches {
            scope.release(watch, &Self::held("s".to_owned()));
        }
        encoded() - before
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/dispatch.yaml, Scoped
#[cfg(feature = "counters")]
pub struct Unpinned {
    _scope: Scope,
}

#[cfg(feature = "counters")]
impl Unpinned {
    /// docs/spec/runtime/dispatch.yaml, Scoped
    #[must_use]
    pub fn new(width: usize) -> Self {
        let mut scope = Scope::default();
        let wide = Pinned::held("w".repeat(width));
        scope.hold(0, &wide);
        scope.write(false);
        scope.hold(1, &Pinned::held("s".to_owned()));
        scope.release(0, &wide);
        scope.write(false);
        Self { _scope: scope }
    }
}
