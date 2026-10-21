//! The host's subscribers of the watched queries (docs/laws/pages.md, "Watched answers"). A
//! subscriber names a provider and a query request; every subscriber of the same pair shares the
//! one watch the core runs, which reads the deployment's copy while any of them asks it to and
//! closes with the last of them. The core runs and encodes each answer once, and hands it to the
//! subscribers it reaches with the edits from the answer they hold; a subscriber that joins a
//! watch with an answer is handed that answer whole at once. A store reopened under the core
//! opens the same watches again under the same ids.

use std::collections::BTreeMap;

use binding::{CallRequest, CoreAnswer, CoreInput, Writer};

/// The watches the core opens for itself to answer a query call carry this bit, which no host's
/// subscriber numbering reaches, and no watch a subscriber shares.
pub(crate) const FIRST: u32 = 1 << 31;

struct Shared {
    key: Vec<u8>,
    provider: u32,
    request: CallRequest,
    /// Its subscribers, each with whether it asks for the deployment's copy.
    subscribers: BTreeMap<u32, bool>,
    /// How many of them do.
    hosted: usize,
    /// What it last published, which every subscriber holds; none while it loads.
    last: Option<(i64, CoreAnswer)>,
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

#[derive(Default)]
pub(crate) struct Fan {
    by_subscriber: BTreeMap<u32, u32>,
    by_key: BTreeMap<Vec<u8>, u32>,
    shared: BTreeMap<u32, Shared>,
    next: u32,
    /// The subscribers made as the store's own identity because their provider had no source
    /// yet, by that provider, with what they asked: its first source makes them again as it.
    early: BTreeMap<(u32, u32), (CallRequest, bool)>,
    early_of: BTreeMap<u32, u32>,
}

impl Fan {
    /// Files `subscriber` under the watch of `provider` and `request`.
    pub(crate) fn join(
        &mut self,
        subscriber: u32,
        provider: u32,
        request: &CallRequest,
        hosted: bool,
    ) -> Joined {
        if self.by_subscriber.contains_key(&subscriber) {
            return Joined::Held;
        }
        let mut key = Writer::default();
        key.u32(provider);
        request.encode(&mut key);
        let key = key.finish();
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
        self.by_key.insert(key.clone(), watch);
        self.shared.insert(
            watch,
            Shared {
                key,
                provider,
                request: request.clone(),
                subscribers: BTreeMap::from([(subscriber, hosted)]),
                hosted: usize::from(hosted),
                last: None,
            },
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
        let Some(watch) = self.by_subscriber.remove(&subscriber) else {
            return Left::Unknown;
        };
        let Some(shared) = self.shared.get_mut(&watch) else {
            return Left::Unknown;
        };
        let hosted = shared.subscribers.remove(&subscriber).unwrap_or(false);
        if shared.subscribers.is_empty() {
            if let Some(shared) = self.shared.remove(&watch) {
                self.by_key.remove(&shared.key);
            }
            return Left::Closed(watch);
        }
        shared.hosted -= usize::from(hosted);
        let scoped = (hosted && shared.hosted == 0).then_some(false);
        Left::Stays { watch, scoped }
    }

    /// The answer `subscriber`'s watch last published, which the subscriber that just joined it
    /// is handed whole.
    pub(crate) fn held(&self, subscriber: u32) -> Option<(u32, i64, CoreAnswer)> {
        let watch = *self.by_subscriber.get(&subscriber)?;
        let (at, answer) = self.shared.get(&watch)?.last.as_ref()?;
        Some((watch, *at, answer.clone()))
    }

    /// Whether any subscriber of `watch` asks for the deployment's copy; `None` for a watch no
    /// subscriber holds.
    pub(crate) fn hosted(&self, watch: u32) -> Option<bool> {
        Some(self.shared.get(&watch)?.hosted > 0)
    }

    /// Forgets the answer `subscriber`'s watch last published: the watch and the sequence it
    /// stood at, when it had one.
    pub(crate) fn forget(&mut self, subscriber: u32) -> Option<(u32, i64)> {
        let watch = *self.by_subscriber.get(&subscriber)?;
        let (at, _) = self.shared.get_mut(&watch)?.last.take()?;
        Some((watch, at))
    }

    /// The subscribers of `watch` and the answer they hold, as it publishes: `None` for a watch
    /// no subscriber holds.
    pub(crate) fn reach(&self, watch: u32) -> Option<(Vec<u32>, Option<&CoreAnswer>)> {
        let shared = self.shared.get(&watch)?;
        Some((shared.ids(), shared.last.as_ref().map(|(_, answer)| answer)))
    }

    /// `watch` published `answer` at `at`, which each of its subscribers holds from now on.
    pub(crate) fn published(&mut self, watch: u32, at: i64, answer: Option<CoreAnswer>) {
        if let Some(shared) = self.shared.get_mut(&watch) {
            shared.last = answer.map(|answer| (at, answer));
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
