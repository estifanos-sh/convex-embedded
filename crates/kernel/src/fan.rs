//! The host's subscribers of the watched queries (docs/spec/queries/watches.yaml, Fan). A store
//! reopened under the core opens the same watches again under the same ids.

use std::collections::{BTreeMap, BTreeSet};

use binding::{CallRequest, CoreAnswer, CoreInput, Writer};
use value::{Digest, Domain};

use crate::edits::Shape;

/// A watch's subscribers, and the value they hold with its shape.
type Reached<'a> = (Vec<u32>, Option<(&'a [u8], Option<Shape>)>);

/// The watches the core opens for itself to answer a query call carry this bit, which no host's
/// subscriber numbering reaches, and no watch a subscriber shares.
pub(crate) const FIRST: u32 = 1 << 31;

struct Shared {
    provider: u32,
    request: CallRequest,
    /// Its subscribers, each with whether it asks for the deployment's copy.
    subscribers: BTreeMap<u32, bool>,
    /// How many of them do.
    hosted: usize,
    /// What it last published, which every subscriber holds; none while it loads.
    last: Option<(i64, Last)>,
}

enum Last {
    /// A value, with its shape when it has one, which the next publication's edits read it by.
    Value(Vec<u8>, Option<Shape>),
    Other(Box<CoreAnswer>),
}

impl Last {
    fn new(answer: CoreAnswer, shape: Option<Shape>) -> Self {
        match answer {
            CoreAnswer::Returned { value } => {
                let shape = shape.or_else(|| Shape::of(&value));
                Self::Value(value, shape)
            }
            answer => Self::Other(Box::new(answer)),
        }
    }

    fn answer(&self) -> CoreAnswer {
        match self {
            Self::Value(value, _) => CoreAnswer::Returned {
                value: value.clone(),
            },
            Self::Other(answer) => (**answer).clone(),
        }
    }
}

impl Shared {
    fn ids(&self) -> Vec<u32> {
        self.subscribers.keys().copied().collect()
    }
}

/// What a subscriber's arrival asks of the core.
pub(crate) enum Joined {
    /// It opened the watch `watch`, which the core runs.
    Opened(u32),
    /// It joined the watch `watch`, which reads the deployment's copy from now on when `scoped`.
    Shared { watch: u32, scoped: Option<bool> },
    /// It is already subscribed.
    Held,
}

/// What a subscriber's leaving asks of the core.
pub(crate) enum Left {
    /// It was the last of the watch `watch`, which closes.
    Closed(u32),
    /// The watch `watch` reads the deployment's copy now when `scoped`.
    Stays { watch: u32, scoped: Option<bool> },
    /// It held no watch.
    Unknown,
}

/// The key a watch is shared under: a digest of its provider and its request's encoding.
fn key(provider: u32, request: &CallRequest) -> Digest {
    let mut key = Writer::default();
    key.u32(provider);
    request.encode(&mut key);
    Domain::VALUE.hash(&key.finish())
}

#[derive(Default)]
pub(crate) struct Fan {
    by_subscriber: BTreeMap<u32, u32>,
    by_key: BTreeMap<Digest, u32>,
    /// Boxed, as `Watches` holds its watches: the ids only grow, so inline its nodes would sit
    /// half full.
    shared: BTreeMap<u32, Box<Shared>>,
    next: u32,
    /// The subscribers made as the store's own identity because their provider had no source
    /// yet, by that provider, with what they asked: its first source makes them again as it.
    early: BTreeMap<(u32, u32), (CallRequest, bool)>,
    early_of: BTreeMap<u32, u32>,
    /// The provider of the client each subscriber is, whatever identity its watch reads as.
    clients: BTreeMap<u32, u32>,
    by_client: BTreeSet<(u32, u32)>,
}

impl Fan {
    /// Files `subscriber`, a subscriber of `client`'s, under the watch of `provider` and `request`.
    pub(crate) fn join(
        &mut self,
        (subscriber, client): (u32, u32),
        provider: u32,
        request: &CallRequest,
        hosted: bool,
    ) -> Joined {
        if self.by_subscriber.contains_key(&subscriber) {
            return Joined::Held;
        }
        self.clients.insert(subscriber, client);
        self.by_client.insert((client, subscriber));
        let key = key(provider, request);
        if let Some(&watch) = self.by_key.get(&key) {
            self.by_subscriber.insert(subscriber, watch);
            let Some(shared) = self.shared.get_mut(&watch) else {
                return Joined::Held;
            };
            shared.subscribers.insert(subscriber, hosted);
            shared.hosted += usize::from(hosted);
            let scoped = (hosted && shared.hosted == 1).then_some(true);
            return Joined::Shared { watch, scoped };
        }
        self.next = self.next.wrapping_add(1) & !FIRST;
        let watch = self.next;
        self.by_subscriber.insert(subscriber, watch);
        self.by_key.insert(key, watch);
        self.shared.insert(
            watch,
            Box::new(Shared {
                provider,
                request: request.clone(),
                subscribers: BTreeMap::from([(subscriber, hosted)]),
                hosted: usize::from(hosted),
                last: None,
            }),
        );
        Joined::Opened(watch)
    }

    /// `subscriber` of `provider`, asking `request`, was made as the store's own identity, its
    /// provider having no source yet.
    pub(crate) fn early(
        &mut self,
        subscriber: u32,
        provider: u32,
        request: CallRequest,
        hosted: bool,
    ) {
        self.early.insert((provider, subscriber), (request, hosted));
        self.early_of.insert(subscriber, provider);
    }

    /// `provider` set its first source: the subscribers made as the store's own identity before
    /// it, each with the input that subscribes it again as `provider`.
    pub(crate) fn sourced(&mut self, provider: u32) -> Vec<(u32, CoreInput<'static>)> {
        let mut theirs = Vec::new();
        while let Some(key) = self
            .early
            .range((provider, 0)..)
            .next()
            .map(|(key, _)| *key)
            .filter(|(of, _)| *of == provider)
        {
            let Some((request, hosted)) = self.early.remove(&key) else {
                break;
            };
            let subscriber = key.1;
            self.early_of.remove(&subscriber);
            theirs.push((
                subscriber,
                CoreInput::Watch {
                    watch: subscriber,
                    provider,
                    request,
                    hosted,
                },
            ));
        }
        theirs
    }

    /// Takes `subscriber` off its watch.
    pub(crate) fn leave(&mut self, subscriber: u32) -> Left {
        if let Some(provider) = self.early_of.remove(&subscriber) {
            self.early.remove(&(provider, subscriber));
        }
        if let Some(client) = self.clients.remove(&subscriber) {
            self.by_client.remove(&(client, subscriber));
        }
        let Some(watch) = self.by_subscriber.remove(&subscriber) else {
            return Left::Unknown;
        };
        let Some(shared) = self.shared.get_mut(&watch) else {
            return Left::Unknown;
        };
        let hosted = shared.subscribers.remove(&subscriber).unwrap_or(false);
        if shared.subscribers.is_empty() {
            if let Some(shared) = self.shared.remove(&watch) {
                self.by_key.remove(&key(shared.provider, &shared.request));
            }
            return Left::Closed(watch);
        }
        shared.hosted -= usize::from(hosted);
        let scoped = (hosted && shared.hosted == 0).then_some(false);
        Left::Stays { watch, scoped }
    }

    /// docs/spec/runtime/tabs.yaml, Leave
    pub(crate) fn depart(&mut self, client: u32) -> Vec<Left> {
        let mut left = Vec::new();
        while let Some(&(_, subscriber)) = self
            .by_client
            .range((client, 0)..=(client, u32::MAX))
            .next()
        {
            self.by_client.remove(&(client, subscriber));
            left.push(self.leave(subscriber));
        }
        left
    }

    /// The answer `subscriber`'s watch last published, which the subscriber that just joined it
    /// is handed whole.
    pub(crate) fn held(&self, subscriber: u32) -> Option<(u32, i64, CoreAnswer)> {
        let watch = *self.by_subscriber.get(&subscriber)?;
        let (at, last) = self.shared.get(&watch)?.last.as_ref()?;
        Some((watch, *at, last.answer()))
    }

    /// The provider of the client `subscriber` is, 0 for one no provider made.
    pub(crate) fn client(&self, subscriber: u32) -> u32 {
        self.clients.get(&subscriber).copied().unwrap_or(0)
    }

    /// The providers of the clients that subscribe to `watch`.
    pub(crate) fn clients(&self, watch: u32) -> impl Iterator<Item = u32> + '_ {
        self.shared
            .get(&watch)
            .into_iter()
            .flat_map(|shared| shared.subscribers.keys())
            .filter_map(|subscriber| self.clients.get(subscriber).copied())
    }

    /// Whether any subscriber of `watch` asks for the deployment's copy; `None` for a watch no
    /// subscriber holds.
    pub(crate) fn hosted(&self, watch: u32) -> Option<bool> {
        Some(self.shared.get(&watch)?.hosted > 0)
    }

    #[cfg(feature = "bench")]
    pub(crate) fn watch_of(&self, subscriber: u32) -> Option<u32> {
        self.by_subscriber.get(&subscriber).copied()
    }

    #[cfg(feature = "bench")]
    pub(crate) fn shed_answers(&mut self) {
        for shared in self.shared.values_mut() {
            shared.last = None;
        }
    }

    /// Forgets the answer `subscriber`'s watch last published: the watch and the sequence it
    /// stood at, when it had one.
    pub(crate) fn forget(&mut self, subscriber: u32) -> Option<(u32, i64)> {
        let watch = *self.by_subscriber.get(&subscriber)?;
        let (at, _) = self.shared.get_mut(&watch)?.last.take()?;
        Some((watch, at))
    }

    /// The subscribers of `watch` and the value they hold with its shape, which the shape is
    /// taken from, as it publishes: `None` for a watch no subscriber holds.
    pub(crate) fn reach(&mut self, watch: u32) -> Option<Reached<'_>> {
        let shared = self.shared.get_mut(&watch)?;
        let ids = shared.ids();
        let value = match &mut shared.last {
            Some((_, Last::Value(value, shape))) => Some((value.as_slice(), shape.take())),
            _ => None,
        };
        Some((ids, value))
    }

    /// `watch` published `answer` at `at`, which each of its subscribers holds from now on, of
    /// `shape` when the edits that published it left it one.
    pub(crate) fn published(
        &mut self,
        watch: u32,
        at: i64,
        answer: Option<CoreAnswer>,
        shape: Option<Shape>,
    ) {
        if let Some(shared) = self.shared.get_mut(&watch) {
            shared.last = answer.map(|answer| (at, Last::new(answer, shape)));
        }
    }

    /// The watches the subscribers share, as the inputs that open them in a reopened store: each
    /// keeps its id, and the answer its subscribers hold, which its next publication edits.
    pub(crate) fn reopened(&self) -> Vec<CoreInput<'static>> {
        self.shared
            .iter()
            .map(|(watch, shared)| CoreInput::Watch {
                watch: *watch,
                provider: shared.provider,
                request: shared.request.clone(),
                hosted: shared.hosted > 0,
            })
            .collect()
    }
}
