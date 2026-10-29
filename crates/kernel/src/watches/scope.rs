//! The hosted subscriptions the watches form, each with the watches holding it, and what the
//! replication client was last told of them. The client keys a subscription by its function,
//! arguments and cursor (its pull key), so a pull key gathers every subscription held as one: a
//! write holds or releases exactly the pull keys that moved since the last, and costs what moved,
//! never the scope held.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use remote::{RemoteScope, RemoteSubscription};
use value::{Digest, Domain, Value};

pub(super) type Watch = u32;

/// One subscription a watch formed, under its canonical form and its pull key: the scope holds
/// and sends the one copy.
pub(super) struct Held {
    canonical: Digest,
    pull: Digest,
    subscription: Arc<RemoteSubscription>,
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
            Value::String(subscription.pull_fn.clone()),
            subscription.pull_args.clone(),
            cursor(),
        ]);
        let canonical = Value::Array(vec![
            pull.clone(),
            subscription.end.clone().unwrap_or(Value::Null),
            Value::String(subscription.result_cache_key.clone()),
        ]);
        Self {
            canonical: digest(&canonical),
            pull: digest(&pull),
            subscription: Arc::new(subscription),
        }
    }

    /// Whether `other` is this subscription, formed again.
    pub(super) fn same(&self, other: &Self) -> bool {
        self.canonical == other.canonical
    }

    /// The retained result the subscription answers into.
    pub(super) fn key(&self) -> &str {
        &self.subscription.result_cache_key
    }
}

fn digest(value: &Value) -> Digest {
    Domain::VALUE.hash(&value.encode())
}

#[derive(Default)]
pub(super) struct Scope {
    /// Each subscription held, by its canonical form, with the watches holding it.
    held: BTreeMap<Digest, (BTreeSet<Watch>, Arc<RemoteSubscription>)>,
    /// The canonical forms held under each pull key.
    pulls: BTreeMap<Digest, BTreeSet<Digest>>,
    /// The subscription the client holds under each pull key, with its canonical form.
    sent: BTreeMap<Digest, (Digest, Arc<RemoteSubscription>)>,
    /// How many of `sent` file their result under each key: a page lands for no other.
    sending: BTreeMap<String, usize>,
    /// The pull keys whose holding moved since the client was last told.
    dirty: BTreeSet<Digest>,
    /// The watches answering into each retained result.
    results: BTreeMap<String, BTreeSet<Watch>>,
    /// The retained results whose page the client has landed since it was told to hold them: a
    /// result kept from a hold since released is no copy the deployment answers now
    /// (docs/spec/queries/watches.yaml, Call).
    landed: BTreeSet<String>,
}

impl Scope {
    /// Whether the scope differs from what the client was last told.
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
            (BTreeSet::new(), Arc::clone(&held.subscription))
        });
        entry.0.insert(watch);
        self.results
            .entry(held.key().to_owned())
            .or_default()
            .insert(watch);
    }

    pub(super) fn release(&mut self, watch: Watch, held: &Held) {
        if let Some((holders, _)) = self.held.get_mut(&held.canonical) {
            holders.remove(&watch);
            if holders.is_empty() {
                self.held.remove(&held.canonical);
                if let Some(canonicals) = self.pulls.get_mut(&held.pull) {
                    canonicals.remove(&held.canonical);
                    if canonicals.is_empty() {
                        self.pulls.remove(&held.pull);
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

    /// The client landed the page of the retained result `key`. A page of a subscription it was
    /// told to let go of, landed before it heard so, is no copy the deployment answers now.
    pub(super) fn land(&mut self, key: &str) {
        if self.results.contains_key(key) && self.sending.contains_key(key) {
            self.landed.insert(key.to_owned());
        }
    }

    /// Whether the client landed the page of the retained result `key` since it held it.
    pub(super) fn landed(&self, key: &str) -> bool {
        self.landed.contains(key)
    }

    /// The watches whose subscription answers into the retained result `key`.
    pub(super) fn holders(&self, key: &str) -> impl Iterator<Item = Watch> + '_ {
        self.results.get(key).into_iter().flatten().copied()
    }

    /// What the client must hear to hold the scope: the pull keys that moved since it was last
    /// told, or with `whole`, for a client that holds nothing yet, every pull key held. Under a
    /// pull key it holds the least canonical subscription held, and releases what it was sent.
    pub(super) fn write(&mut self, whole: bool) -> RemoteScope {
        if whole {
            self.sent.clear();
            self.sending.clear();
            self.landed.clear();
            self.dirty.extend(self.pulls.keys().copied());
        }
        let mut scope = RemoteScope::default();
        for pull in std::mem::take(&mut self.dirty) {
            let least = self
                .pulls
                .get(&pull)
                .and_then(|canonicals| canonicals.first())
                .and_then(|canonical| Some((*canonical, &self.held.get(canonical)?.1)));
            match least {
                Some((canonical, subscription)) => {
                    if self
                        .sent
                        .get(&pull)
                        .is_some_and(|(sent, _)| *sent == canonical)
                    {
                        continue;
                    }
                    scope.hold.push(RemoteSubscription::clone(subscription));
                    *self
                        .sending
                        .entry(subscription.result_cache_key.clone())
                        .or_default() += 1;
                    if let Some((_, replaced)) = self
                        .sent
                        .insert(pull, (canonical, Arc::clone(subscription)))
                    {
                        Self::unsend(&mut self.sending, &mut self.landed, &replaced);
                    }
                }
                None => {
                    if let Some((_, sent)) = self.sent.remove(&pull) {
                        Self::unsend(&mut self.sending, &mut self.landed, &sent);
                        scope
                            .release
                            .push(Arc::try_unwrap(sent).unwrap_or_else(|sent| (*sent).clone()));
                    }
                }
            }
        }
        scope
    }

    /// The client lets go of `sent`: its result key has landed for none it holds.
    fn unsend(
        sending: &mut BTreeMap<String, usize>,
        landed: &mut BTreeSet<String>,
        sent: &RemoteSubscription,
    ) {
        let key = &sent.result_cache_key;
        landed.remove(key);
        if let Some(count) = sending.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                sending.remove(key);
            }
        }
    }
}
