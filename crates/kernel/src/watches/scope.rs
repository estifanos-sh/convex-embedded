//! docs/spec/runtime/dispatch.yaml, Scoped

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use remote::{RemoteScope, RemoteSubscription};
use value::{Digest, Domain, Value};

use crate::few::Few;

pub(super) type Watch = u32;

/// docs/spec/runtime/dispatch.yaml, Scoped
pub(super) struct Held {
    canonical: Digest,
    pull: Digest,
    subscription: Arc<RemoteSubscription>,
    key: Arc<str>,
}

impl Held {
    pub(super) fn new(subscription: RemoteSubscription) -> Self {
        let cursor = || {
            subscription.cursor.as_ref().map_or(Value::Null, |cursor| {
                Value::Array(vec![
                    Value::String(cursor.path.clone()),
                    cursor.boundary.clone(),
                ])
            })
        };
        let pull = Value::Array(vec![
            Value::String(subscription.pull_fn.to_string()),
            subscription.pull_args.clone(),
            cursor(),
        ]);
        let canonical = Value::Array(vec![
            pull.clone(),
            subscription.end.as_deref().cloned().unwrap_or(Value::Null),
            Value::String(subscription.result_cache_key.to_string()),
        ]);
        Self {
            canonical: digest(&canonical),
            pull: digest(&pull),
            key: Arc::from(&*subscription.result_cache_key),
            subscription: Arc::new(subscription),
        }
    }

    pub(super) fn subscription(&self) -> &RemoteSubscription {
        &self.subscription
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn same(&self, other: &Self) -> bool {
        self.canonical == other.canonical
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn key(&self) -> &str {
        &self.key
    }
}

fn digest(value: &Value) -> Digest {
    Domain::VALUE.hash(&value.encode())
}

#[derive(Default)]
pub(super) struct Scope {
    /// docs/spec/runtime/dispatch.yaml, Scoped
    held: BTreeMap<Digest, Subscribed>,
    /// docs/spec/runtime/dispatch.yaml, Scoped
    pulls: BTreeMap<Digest, Few<Digest>>,
    /// docs/spec/runtime/dispatch.yaml, Scoped
    sent: BTreeMap<Digest, (Digest, Arc<RemoteSubscription>, Arc<str>)>,
    /// docs/spec/runtime/dispatch.yaml, Scoped
    sending: BTreeMap<Arc<str>, usize>,
    /// docs/spec/runtime/dispatch.yaml, Scoped
    dirty: BTreeSet<Digest>,
    /// docs/spec/sync/pages.yaml, Closed
    left: BTreeSet<Digest>,
    /// docs/spec/runtime/dispatch.yaml, Scoped
    results: BTreeMap<Arc<str>, Few<Watch>>,
    /// docs/spec/queries/watches.yaml, Call
    landed: BTreeSet<Arc<str>>,
}

struct Subscribed {
    holders: Few<Watch>,
    subscription: Arc<RemoteSubscription>,
    key: Arc<str>,
}

impl Scope {
    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn moved(&self) -> bool {
        !self.dirty.is_empty()
    }

    pub(super) fn hold(&mut self, watch: Watch, held: &Held) {
        let entry = self.held.entry(held.canonical).or_insert_with(|| {
            self.pulls
                .entry(held.pull)
                .or_default()
                .insert(held.canonical);
            self.dirty.insert(held.pull);
            self.left.remove(&held.pull);
            Subscribed {
                holders: Few::default(),
                subscription: Arc::clone(&held.subscription),
                key: Arc::clone(&held.key),
            }
        });
        entry.holders.insert(watch);
        self.results
            .entry(Arc::clone(&held.key))
            .or_default()
            .insert(watch);
    }

    pub(super) fn release(&mut self, watch: Watch, held: &Held, left: bool) {
        if let Some(subscribed) = self.held.get_mut(&held.canonical) {
            subscribed.holders.remove(&watch);
            if subscribed.holders.is_empty() {
                self.held.remove(&held.canonical);
                if let Some(canonicals) = self.pulls.get_mut(&held.pull) {
                    canonicals.remove(&held.canonical);
                    if canonicals.is_empty() {
                        self.pulls.remove(&held.pull);
                        if left {
                            self.left.insert(held.pull);
                        } else {
                            self.left.remove(&held.pull);
                        }
                    }
                }
                self.dirty.insert(held.pull);
            }
        }
        if let Some(watches) = self.results.get_mut(held.key()) {
            watches.remove(&watch);
            if watches.is_empty() {
                self.results.remove(held.key());
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn land(&mut self, key: &str) {
        if let (true, Some((key, _))) = (
            self.results.contains_key(key),
            self.sending.get_key_value(key),
        ) {
            self.landed.insert(Arc::clone(key));
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn landed(&self, key: &str) -> bool {
        self.landed.contains(key)
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn holders(&self, key: &str) -> impl Iterator<Item = Watch> + use<'_> {
        self.results.get(key).into_iter().flatten().copied()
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
            .take_while(move |(held, _)| held.starts_with(span))
            .flat_map(|(held, watches)| watches.iter().map(move |watch| (&**held, *watch)))
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn write(&mut self, whole: bool) -> RemoteScope {
        if whole {
            self.sent.clear();
            self.sending.clear();
            self.landed.clear();
            self.dirty.extend(self.pulls.keys().copied());
        }
        let mut scope = RemoteScope::default();
        for pull in std::mem::take(&mut self.dirty) {
            let left = self.left.remove(&pull);
            let least = self
                .pulls
                .get(&pull)
                .and_then(|canonicals| canonicals.first())
                .and_then(|canonical| Some((*canonical, self.held.get(canonical)?)));
            match least {
                Some((canonical, subscribed)) => {
                    if self
                        .sent
                        .get(&pull)
                        .is_some_and(|(sent, _, _)| *sent == canonical)
                    {
                        continue;
                    }
                    scope.hold.push(Arc::clone(&subscribed.subscription));
                    *self.sending.entry(Arc::clone(&subscribed.key)).or_default() += 1;
                    if let Some((_, _, replaced)) = self.sent.insert(
                        pull,
                        (
                            canonical,
                            Arc::clone(&subscribed.subscription),
                            Arc::clone(&subscribed.key),
                        ),
                    ) {
                        Self::unsend(&mut self.sending, &mut self.landed, &replaced);
                    }
                }
                None => {
                    if let Some((_, sent, key)) = self.sent.remove(&pull) {
                        Self::unsend(&mut self.sending, &mut self.landed, &key);
                        if left {
                            scope.leave.push(sent);
                        } else {
                            scope.release.push(sent);
                        }
                    }
                }
            }
        }
        scope
    }

    /// docs/spec/queries/watches.yaml, Replaced
    fn unsend(sending: &mut BTreeMap<Arc<str>, usize>, landed: &mut BTreeSet<Arc<str>>, key: &str) {
        if let Some(count) = sending.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                sending.remove(key);
                landed.remove(key);
            }
        }
    }
}
