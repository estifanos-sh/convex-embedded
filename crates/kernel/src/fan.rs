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
    /// How often the answer its subscribers were handed last names each file.
    files: BTreeMap<String, u32>,
    /// How many of its subscribers each client has.
    clients: BTreeMap<u32, u32>,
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

/// What a watch's next answer names of files, against the one its subscribers were handed last.
pub(crate) enum Named {
    /// A whole answer, and every file it names; none for loading or an error.
    Whole(Vec<String>),
    /// Edits: the files what they put names, and those they took out.
    Edited {
        put: Vec<String>,
        dropped: Vec<String>,
    },
}

/// docs/spec/queries/watches.yaml, Urls
#[derive(Default)]
pub(crate) struct Leases {
    pub(crate) held: Vec<String>,
    pub(crate) released: Vec<String>,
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
    /// docs/spec/queries/watches.yaml, Urls
    leased: BTreeMap<(u32, String), u32>,
    /// What a join or a leave moved of the clients' leases, until the outbox hands it.
    moved: Vec<(u32, Leases)>,
}

fn lease(
    leased: &mut BTreeMap<(u32, String), u32>,
    client: u32,
    file: &str,
    up: bool,
    out: &mut Vec<String>,
) {
    let key = (client, file.to_owned());
    if up {
        let count = leased.entry(key).or_default();
        *count += 1;
        if *count == 1 {
            out.push(file.to_owned());
        }
        return;
    }
    let Some(count) = leased.get_mut(&key) else {
        return;
    };
    *count -= 1;
    if *count == 0 {
        leased.remove(&key);
        out.push(file.to_owned());
    }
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
            let count = shared.clients.entry(client).or_default();
            *count += 1;
            if *count == 1 && !shared.files.is_empty() {
                let mut held = Vec::new();
                for file in shared.files.keys() {
                    lease(&mut self.leased, client, file, true, &mut held);
                }
                self.moved.push((
                    client,
                    Leases {
                        held,
                        released: Vec::new(),
                    },
                ));
            }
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
                files: BTreeMap::new(),
                clients: BTreeMap::from([(client, 1)]),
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
        let client = self.clients.remove(&subscriber);
        if let Some(client) = client {
            self.by_client.remove(&(client, subscriber));
        }
        let Some(watch) = self.by_subscriber.remove(&subscriber) else {
            return Left::Unknown;
        };
        let Some(shared) = self.shared.get_mut(&watch) else {
            return Left::Unknown;
        };
        if let Some(client) = client
            && let Some(count) = shared.clients.get_mut(&client)
        {
            *count -= 1;
            if *count == 0 {
                shared.clients.remove(&client);
                let mut released = Vec::new();
                for file in shared.files.keys() {
                    lease(&mut self.leased, client, file, false, &mut released);
                }
                if !released.is_empty() {
                    self.moved.push((
                        client,
                        Leases {
                            held: Vec::new(),
                            released,
                        },
                    ));
                }
            }
        }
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

    #[cfg(feature = "counters")]
    pub(crate) fn watch_of(&self, subscriber: u32) -> Option<u32> {
        self.by_subscriber.get(&subscriber).copied()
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

    /// What joins and leaves moved of the clients' leases since the last ask.
    pub(crate) fn moved(&mut self) -> Vec<(u32, Leases)> {
        std::mem::take(&mut self.moved)
    }

    /// `watch`'s next answer names `named`: what each client that subscribes to it holds of
    /// local URLs from now on, and what it gives up once that answer is delivered.
    pub(crate) fn name(&mut self, watch: u32, named: Named) -> BTreeMap<u32, Leases> {
        let mut moved = BTreeMap::new();
        let Some(shared) = self.shared.get_mut(&watch) else {
            return moved;
        };
        let (added, gone): (Vec<String>, Vec<String>) = match named {
            Named::Whole(next) => {
                let mut files = BTreeMap::<String, u32>::new();
                for file in next {
                    *files.entry(file).or_default() += 1;
                }
                let added = files
                    .keys()
                    .filter(|file| !shared.files.contains_key(*file))
                    .cloned()
                    .collect();
                let gone = shared
                    .files
                    .keys()
                    .filter(|file| !files.contains_key(*file))
                    .cloned()
                    .collect();
                shared.files = files;
                (added, gone)
            }
            Named::Edited { put, dropped } => {
                let touched: BTreeSet<String> = put.iter().chain(&dropped).cloned().collect();
                let was: BTreeSet<&String> = touched
                    .iter()
                    .filter(|file| shared.files.contains_key(*file))
                    .collect();
                for file in dropped {
                    if let Some(count) = shared.files.get_mut(&file) {
                        *count -= 1;
                        if *count == 0 {
                            shared.files.remove(&file);
                        }
                    }
                }
                for file in put {
                    *shared.files.entry(file).or_default() += 1;
                }
                touched
                    .iter()
                    .filter(|file| was.contains(file) != shared.files.contains_key(*file))
                    .cloned()
                    .partition(|file| shared.files.contains_key(file))
            }
        };
        if added.is_empty() && gone.is_empty() {
            return moved;
        }
        for &client in shared.clients.keys() {
            let mut leases = Leases::default();
            for file in &added {
                lease(&mut self.leased, client, file, true, &mut leases.held);
            }
            for file in &gone {
                lease(&mut self.leased, client, file, false, &mut leases.released);
            }
            moved.insert(client, leases);
        }
        moved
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

/// The fan's lease accounting driven by seeded random histories, as the bench's `urls` gate
/// counts it (docs/spec/queries/watches.yaml, Urls).
#[cfg(feature = "counters")]
pub struct Bench;

#[cfg(feature = "counters")]
impl Bench {
    /// Histories of subscribers of three clients joining and leaving two watches whose answers
    /// are published whole or as edits naming, dropping and moving files, counted when after any
    /// step the URLs a client holds differ from those its subscribers' answers name, or the core
    /// told it to hold one held or give up one not held; and the leases a publish that changed no
    /// file moved.
    #[must_use]
    pub fn urls(cases: u32) -> (u32, usize) {
        let mut seed: u32 = 4_241;
        let mut draw = move |below: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 8) % below.max(1)
        };
        let request = CallRequest {
            kind: binding::CallKind::Query,
            name: "q".to_owned(),
            args: Vec::new(),
            stand: binding::Stand::Any,
            internal: false,
            replay: None,
            job: None,
            landed: None,
        };
        let mut differ = 0;
        let mut idle = 0;
        for _ in 0..cases {
            let mut fan = Fan::default();
            let mut answers: BTreeMap<u32, Vec<String>> = BTreeMap::new();
            let mut held: BTreeMap<(u32, String), u32> = BTreeMap::new();
            let mut open: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
            let mut next = 0;
            let mut wrong = false;
            let apply = |held: &mut BTreeMap<(u32, String), u32>, client: u32, leases: Leases| {
                let mut wrong = false;
                for file in leases.held {
                    let count = held.entry((client, file)).or_default();
                    wrong |= *count > 0;
                    *count += 1;
                }
                for file in leases.released {
                    wrong |= held.remove(&(client, file)).is_none();
                }
                wrong
            };
            for _ in 0..24 {
                match draw(5) {
                    0 | 1 => {
                        next += 1;
                        let client = 1 + draw(3);
                        let provider = 1 + draw(2);
                        fan.join((next, client), provider, &request, false);
                        if let Some(&watch) = fan.by_subscriber.get(&next) {
                            open.insert(next, (client, watch));
                        }
                    }
                    2 if !open.is_empty() => {
                        let at = draw(u32::try_from(open.len()).unwrap_or(u32::MAX));
                        if let Some(subscriber) = open.keys().nth(at as usize).copied() {
                            open.remove(&subscriber);
                            if let Left::Closed(watch) = fan.leave(subscriber) {
                                answers.remove(&watch);
                            }
                        }
                    }
                    _ => {
                        for (client, leases) in
                            Self::publish(&mut fan, &mut answers, &mut draw, &mut idle)
                        {
                            wrong |= apply(&mut held, client, leases);
                        }
                    }
                }
                for (client, leases) in fan.moved() {
                    wrong |= apply(&mut held, client, leases);
                }
                let mut named: BTreeSet<(u32, String)> = BTreeSet::new();
                for (client, watch) in open.values() {
                    for file in answers.get(watch).into_iter().flatten() {
                        named.insert((*client, file.clone()));
                    }
                }
                wrong |= !held.keys().cloned().eq(named);
            }
            for &subscriber in open.keys() {
                fan.leave(subscriber);
            }
            for (client, leases) in fan.moved() {
                wrong |= apply(&mut held, client, leases);
            }
            wrong |= !held.is_empty() || !fan.leased.is_empty();
            differ += u32::from(wrong);
        }
        (differ, idle)
    }

    /// Publishes one of `fan`'s watches whole or as edits, `answers` holding what each names:
    /// what it moved of the clients' leases, an edit naming no file counted in `idle` by what it
    /// moved.
    fn publish(
        fan: &mut Fan,
        answers: &mut BTreeMap<u32, Vec<String>>,
        draw: &mut dyn FnMut(u32) -> u32,
        idle: &mut usize,
    ) -> BTreeMap<u32, Leases> {
        let watches: Vec<u32> = fan.shared.keys().copied().collect();
        let Some(&watch) = watches.get(draw(2) as usize) else {
            return BTreeMap::new();
        };
        let current = answers.entry(watch).or_default();
        let named = if draw(3) == 0 || current.is_empty() {
            let whole: Vec<String> = (0..draw(5)).map(|_| format!("f{}", draw(6))).collect();
            current.clone_from(&whole);
            Named::Whole(whole)
        } else {
            let mut dropped = Vec::new();
            for _ in 0..draw(3) {
                if current.is_empty() {
                    break;
                }
                let at = draw(u32::try_from(current.len()).unwrap_or(1)) as usize;
                dropped.push(current.remove(at));
            }
            let put: Vec<String> = (0..draw(3)).map(|_| format!("f{}", draw(6))).collect();
            current.extend(put.iter().cloned());
            if put.is_empty() && dropped.is_empty() {
                let before = fan.leased.len();
                let moved = fan.name(watch, Named::Edited { put, dropped });
                *idle += moved.len() + fan.leased.len() - before;
                return BTreeMap::new();
            }
            Named::Edited { put, dropped }
        };
        fan.name(watch, named)
    }
}
