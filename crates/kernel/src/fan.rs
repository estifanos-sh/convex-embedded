//! docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan

use std::collections::{BTreeMap, BTreeSet};

use binding::{CallRequest, CoreAnswer, CoreInput, Writer};
use value::{Digest, Domain};

use crate::edits::Shape;

/// docs/spec/runtime/kernel.yaml, Subscribed
type Reached<'a> = (Vec<u32>, Option<(&'a [u8], Option<Shape>)>);

/// docs/spec/runtime/kernel.yaml, Found
pub(crate) const FIRST: u32 = 1 << 31;

struct Shared {
    provider: u32,
    request: CallRequest,
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan
    hosted: BTreeSet<u32>,
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan
    unhosted: BTreeSet<u32>,
    /// docs/spec/runtime/kernel.yaml, Subscribed
    last: Option<(i64, Last)>,
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
    files: BTreeMap<String, u32>,
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
    clients: BTreeMap<u32, Shown>,
}

/// docs/spec/queries/watches.yaml, Urls
#[derive(Default)]
struct Shown {
    subscribers: u32,
    next: u32,
    owed: Vec<Owed>,
}

/// docs/spec/queries/watches.yaml, Urls
struct Owed {
    id: u32,
    files: Vec<String>,
    waiting: BTreeSet<u32>,
}

enum Last {
    /// docs/spec/runtime/kernel.yaml, Subscribed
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
        let mut ids: Vec<u32> = self.hosted.iter().chain(&self.unhosted).copied().collect();
        ids.sort_unstable();
        ids
    }

    fn subscribe(&mut self, subscriber: u32, hosted: bool) {
        if hosted {
            self.hosted.insert(subscriber);
        } else {
            self.unhosted.insert(subscriber);
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
pub(crate) enum Named {
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
    Whole(Vec<String>),
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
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
    pub(crate) owed: Option<u32>,
}

/// docs/spec/runtime/kernel.yaml, Subscribed
pub(crate) enum Joined {
    /// docs/spec/runtime/kernel.yaml, Subscribed
    Opened(u32),
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan
    Shared { watch: u32, scoped: Option<bool> },
    /// docs/spec/runtime/kernel.yaml, Subscribed
    Held,
}

/// docs/spec/runtime/kernel.yaml, Subscribed
pub(crate) enum Left {
    /// docs/spec/runtime/kernel.yaml, Subscribed
    Closed(u32),
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan
    Stays { watch: u32, scoped: Option<bool> },
    /// docs/spec/runtime/kernel.yaml, Subscribed
    Unknown,
}

/// docs/spec/runtime/kernel.yaml, Subscribed
fn key(provider: u32, request: &CallRequest) -> Digest {
    let mut key = Writer::default();
    key.u32(provider);
    request.encode(&mut key);
    Domain::VALUE.hash(&key.finish())
}

#[derive(Default)]
pub(crate) struct Fan {
    /// docs/spec/runtime/kernel.yaml, Subscribed
    subscribers: BTreeMap<u32, Subscribed>,
    by_key: BTreeMap<Digest, u32>,
    /// docs/spec/runtime/kernel.yaml, Boxed
    shared: BTreeMap<u32, Box<Shared>>,
    next: u32,
    /// docs/spec/runtime/kernel.yaml, Subscribed
    early: BTreeMap<(u32, u32), (CallRequest, bool)>,
    early_of: BTreeMap<u32, u32>,
    by_client: BTreeSet<(u32, u32)>,
    /// docs/spec/queries/watches.yaml, Urls
    leased: BTreeMap<(u32, String), u32>,
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
    moved: Vec<(u32, Leases)>,
}

/// docs/spec/runtime/kernel.yaml, Subscribed
#[derive(Clone, Copy)]
struct Subscribed {
    client: u32,
    watch: u32,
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
    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn join(
        &mut self,
        (subscriber, client): (u32, u32),
        provider: u32,
        request: &CallRequest,
        hosted: bool,
    ) -> Joined {
        if self.subscribers.contains_key(&subscriber) {
            return Joined::Held;
        }
        self.by_client.insert((client, subscriber));
        let key = key(provider, request);
        if let Some(&watch) = self.by_key.get(&key) {
            self.subscribers
                .insert(subscriber, Subscribed { client, watch });
            let Some(shared) = self.shared.get_mut(&watch) else {
                return Joined::Held;
            };
            shared.subscribe(subscriber, hosted);
            let shown = shared.clients.entry(client).or_default();
            shown.subscribers += 1;
            if shown.subscribers == 1 && !shared.files.is_empty() {
                let mut held = Vec::new();
                for file in shared.files.keys() {
                    lease(&mut self.leased, client, file, true, &mut held);
                }
                self.moved.push((
                    client,
                    Leases {
                        held,
                        ..Leases::default()
                    },
                ));
            }
            let scoped = (hosted && shared.hosted.len() == 1).then_some(true);
            return Joined::Shared { watch, scoped };
        }
        self.next = self.next.wrapping_add(1) & !FIRST;
        let watch = self.next;
        self.subscribers
            .insert(subscriber, Subscribed { client, watch });
        self.by_key.insert(key, watch);
        self.shared.insert(
            watch,
            Box::new(Shared {
                provider,
                request: request.clone(),
                hosted: BTreeSet::from_iter(hosted.then_some(subscriber)),
                unhosted: BTreeSet::from_iter((!hosted).then_some(subscriber)),
                last: None,
                files: BTreeMap::new(),
                clients: BTreeMap::from([(
                    client,
                    Shown {
                        subscribers: 1,
                        ..Shown::default()
                    },
                )]),
            }),
        );
        Joined::Opened(watch)
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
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

    /// docs/spec/runtime/kernel.yaml, Subscribed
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

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn leave(&mut self, subscriber: u32) -> Left {
        self.told(subscriber, None);
        if let Some(provider) = self.early_of.remove(&subscriber) {
            self.early.remove(&(provider, subscriber));
        }
        let Some(Subscribed { client, watch }) = self.subscribers.remove(&subscriber) else {
            return Left::Unknown;
        };
        self.by_client.remove(&(client, subscriber));
        let Some(shared) = self.shared.get_mut(&watch) else {
            return Left::Unknown;
        };
        if let Some(shown) = shared.clients.get_mut(&client) {
            shown.subscribers -= 1;
            if shown.subscribers == 0 {
                shared.clients.remove(&client);
                let mut released = Vec::new();
                for file in shared.files.keys() {
                    lease(&mut self.leased, client, file, false, &mut released);
                }
                if !released.is_empty() {
                    self.moved.push((
                        client,
                        Leases {
                            released,
                            ..Leases::default()
                        },
                    ));
                }
            }
        }
        let hosted = shared.hosted.remove(&subscriber);
        if !hosted {
            shared.unhosted.remove(&subscriber);
        }
        if shared.hosted.is_empty() && shared.unhosted.is_empty() {
            if let Some(shared) = self.shared.remove(&watch) {
                self.by_key.remove(&key(shared.provider, &shared.request));
            }
            return Left::Closed(watch);
        }
        let scoped = (hosted && shared.hosted.is_empty()).then_some(false);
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

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn held(&self, subscriber: u32) -> Option<(u32, i64, CoreAnswer)> {
        let watch = self.subscribers.get(&subscriber)?.watch;
        let (at, last) = self.shared.get(&watch)?.last.as_ref()?;
        Some((watch, *at, last.answer()))
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn client(&self, subscriber: u32) -> u32 {
        self.subscribers
            .get(&subscriber)
            .map_or_default(|subscribed| subscribed.client)
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn clients(&self, watch: u32) -> impl Iterator<Item = u32> + '_ {
        self.shared
            .get(&watch)
            .into_iter()
            .flat_map(|shared| shared.hosted.iter().chain(&shared.unhosted))
            .filter_map(|subscriber| self.subscribers.get(subscriber))
            .map(|subscribed| subscribed.client)
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan
    pub(crate) fn hosted(&self, watch: u32) -> Option<bool> {
        Some(!self.shared.get(&watch)?.hosted.is_empty())
    }

    #[cfg(feature = "counters")]
    pub(crate) fn watch_of(&self, subscriber: u32) -> Option<u32> {
        self.subscribers
            .get(&subscriber)
            .map(|subscribed| subscribed.watch)
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn forget(&mut self, subscriber: u32) -> Option<(u32, i64)> {
        let watch = self.subscribers.get(&subscriber)?.watch;
        let (at, _) = self.shared.get_mut(&watch)?.last.take()?;
        Some((watch, at))
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn reach(&mut self, watch: u32) -> Option<Reached<'_>> {
        let shared = self.shared.get_mut(&watch)?;
        let ids = shared.ids();
        let value = match &mut shared.last {
            Some((_, Last::Value(value, shape))) => Some((value.as_slice(), shape.take())),
            _ => None,
        };
        Some((ids, value))
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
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

    /// docs/spec/queries/watches.yaml, Urls
    pub(crate) fn owe(&mut self, subscriber: u32) -> Option<u32> {
        let Subscribed { client, watch } = *self.subscribers.get(&subscriber)?;
        let shown = self.shared.get_mut(&watch)?.clients.get_mut(&client)?;
        if !shown
            .owed
            .iter()
            .any(|owed| owed.waiting.contains(&subscriber))
        {
            return None;
        }
        shown.next = shown.next.wrapping_add(1);
        Some(shown.next)
    }

    /// docs/spec/queries/watches.yaml, Urls
    pub(crate) fn told(&mut self, subscriber: u32, through: Option<u32>) {
        let Some(&Subscribed { client, watch }) = self.subscribers.get(&subscriber) else {
            return;
        };
        let Some(shown) = self
            .shared
            .get_mut(&watch)
            .and_then(|shared| shared.clients.get_mut(&client))
        else {
            return;
        };
        let leased = &mut self.leased;
        let mut released = Vec::new();
        let next = shown.next;
        shown.owed.retain_mut(|owed| {
            if through
                .is_none_or(|through| next.wrapping_sub(owed.id) >= next.wrapping_sub(through))
            {
                owed.waiting.remove(&subscriber);
            }
            if !owed.waiting.is_empty() {
                return true;
            }
            for file in owed.files.drain(..) {
                lease(leased, client, &file, false, &mut released);
            }
            false
        });
        if !released.is_empty() {
            self.moved.push((
                client,
                Leases {
                    released,
                    ..Leases::default()
                },
            ));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
    pub(crate) fn moved(&mut self) -> Vec<(u32, Leases)> {
        std::mem::take(&mut self.moved)
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
    pub(crate) fn name(
        &mut self,
        watch: u32,
        named: Named,
        reached: &BTreeMap<u32, Vec<u32>>,
    ) -> BTreeMap<u32, Leases> {
        let mut moved = BTreeMap::new();
        let Some(shared) = self.shared.get_mut(&watch) else {
            return moved;
        };
        let edited = matches!(named, Named::Edited { .. });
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
        for (&client, shown) in &mut shared.clients {
            let mut leases = Leases::default();
            for file in &added {
                lease(&mut self.leased, client, file, true, &mut leases.held);
            }
            let waiting: BTreeSet<u32> = reached
                .get(&client)
                .into_iter()
                .flatten()
                .copied()
                .collect();
            if edited && !gone.is_empty() && !waiting.is_empty() {
                shown.next = shown.next.wrapping_add(1);
                shown.owed.push(Owed {
                    id: shown.next,
                    files: gone.clone(),
                    waiting,
                });
                leases.owed = Some(shown.next);
            } else {
                for file in &gone {
                    lease(&mut self.leased, client, file, false, &mut leases.released);
                }
            }
            moved.insert(client, leases);
        }
        moved
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn reopened(&self) -> Vec<CoreInput<'static>> {
        self.shared
            .iter()
            .map(|(watch, shared)| CoreInput::Watch {
                watch: *watch,
                provider: shared.provider,
                request: shared.request.clone(),
                hosted: !shared.hosted.is_empty(),
            })
            .collect()
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/queries/watches.yaml, Urls
#[cfg(feature = "counters")]
pub struct Bench;

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/queries/watches.yaml, Urls
#[cfg(feature = "counters")]
enum Viewed {
    Empty,
    Value(Vec<String>),
    /// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/queries/watches.yaml, Urls
    Unheld(Vec<String>),
}

#[cfg(feature = "counters")]
impl Viewed {
    fn files(&self) -> &[String] {
        match self {
            Self::Empty => &[],
            Self::Value(files) | Self::Unheld(files) => files,
        }
    }
}

#[cfg(feature = "counters")]
struct Viewer {
    client: u32,
    watch: u32,
    viewed: Viewed,
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/queries/watches.yaml, Urls
#[cfg(feature = "counters")]
#[derive(Default)]
struct Host {
    held: BTreeMap<(u32, String), u32>,
    open: BTreeMap<u32, Viewer>,
    wrong: bool,
    revoked: usize,
}

#[cfg(feature = "counters")]
impl Host {
    fn hold(&mut self, client: u32, held: Vec<String>) {
        for file in held {
            let count = self.held.entry((client, file)).or_default();
            self.wrong |= *count > 0;
            *count += 1;
        }
    }

    fn check(&mut self, answers: &BTreeMap<u32, Vec<String>>) {
        let mut named: BTreeSet<(u32, String)> = BTreeSet::new();
        for viewer in self.open.values() {
            for file in answers.get(&viewer.watch).into_iter().flatten() {
                named.insert((viewer.client, file.clone()));
            }
        }
        self.wrong |= !self.held.keys().cloned().eq(named);
    }

    fn release(&mut self, client: u32, released: Vec<String>) {
        for file in released {
            self.revoked += self
                .open
                .values()
                .filter(|viewer| viewer.client == client && viewer.viewed.files().contains(&file))
                .count();
            self.wrong |= self.held.remove(&(client, file)).is_none();
        }
    }
}

#[cfg(feature = "counters")]
impl Bench {
    /// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/queries/watches.yaml, Urls
    #[must_use]
    pub fn urls(cases: u32) -> (u32, usize, usize) {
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
        let mut revoked = 0;
        for _ in 0..cases {
            let mut fan = Fan::default();
            let mut answers: BTreeMap<u32, Vec<String>> = BTreeMap::new();
            let mut host = Host::default();
            let mut told: std::collections::VecDeque<(u32, Option<u32>)> =
                std::collections::VecDeque::new();
            let mut next = 0;
            for _ in 0..24 {
                match draw(5) {
                    0 | 1 => {
                        next += 1;
                        let client = 1 + draw(3);
                        let provider = 1 + draw(2);
                        fan.join((next, client), provider, &request, false);
                        for (client, leases) in fan.moved() {
                            host.hold(client, leases.held);
                            host.release(client, leases.released);
                        }
                        if let Some(&Subscribed { watch, .. }) = fan.subscribers.get(&next) {
                            let viewed = answers
                                .get(&watch)
                                .map_or(Viewed::Empty, |files| Viewed::Value(files.clone()));
                            host.open.insert(
                                next,
                                Viewer {
                                    client,
                                    watch,
                                    viewed,
                                },
                            );
                        }
                    }
                    2 if !host.open.is_empty() => {
                        let at = draw(u32::try_from(host.open.len()).unwrap_or(u32::MAX));
                        if let Some(subscriber) = host.open.keys().nth(at as usize).copied() {
                            host.open.remove(&subscriber);
                            if let Left::Closed(watch) = fan.leave(subscriber) {
                                answers.remove(&watch);
                            }
                        }
                    }
                    _ => {
                        if let Some((watch, edited, moved)) =
                            Self::publish(&mut fan, &mut answers, &mut draw, &mut idle)
                        {
                            Self::deliver(
                                &mut host, &answers, &mut told, &mut draw, watch, edited, moved,
                            );
                        }
                    }
                }
                while draw(2) == 0
                    && let Some(next) = told.pop_front()
                {
                    Self::told(&mut fan, &mut host, &answers, &mut told, next);
                }
                for (client, leases) in fan.moved() {
                    host.hold(client, leases.held);
                    host.release(client, leases.released);
                }
                if told.is_empty() {
                    host.check(&answers);
                }
            }
            while let Some(next) = told.pop_front() {
                Self::told(&mut fan, &mut host, &answers, &mut told, next);
            }
            let open: Vec<u32> = host.open.keys().copied().collect();
            for subscriber in open {
                host.open.remove(&subscriber);
                fan.leave(subscriber);
            }
            for (client, leases) in fan.moved() {
                host.hold(client, leases.held);
                host.release(client, leases.released);
            }
            host.wrong |= !host.held.is_empty() || !fan.leased.is_empty();
            differ += u32::from(host.wrong);
            revoked += host.revoked;
        }
        (differ, idle, revoked)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/queries/watches.yaml, Urls
    fn told(
        fan: &mut Fan,
        host: &mut Host,
        answers: &BTreeMap<u32, Vec<String>>,
        told: &mut std::collections::VecDeque<(u32, Option<u32>)>,
        (subscriber, shown): (u32, Option<u32>),
    ) {
        if let Some(owed) = shown {
            fan.told(subscriber, Some(owed));
            return;
        }
        let owed = fan.owe(subscriber);
        if let Some(viewer) = host.open.get_mut(&subscriber)
            && let Some(files) = answers.get(&viewer.watch)
        {
            viewer.viewed = Viewed::Value(files.clone());
            if let Some(owed) = owed {
                told.push_back((subscriber, Some(owed)));
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/queries/watches.yaml, Urls
    fn deliver(
        host: &mut Host,
        answers: &BTreeMap<u32, Vec<String>>,
        told: &mut std::collections::VecDeque<(u32, Option<u32>)>,
        draw: &mut dyn FnMut(u32) -> u32,
        watch: u32,
        edited: bool,
        mut moved: BTreeMap<u32, Leases>,
    ) {
        for (client, leases) in &mut moved {
            host.hold(*client, std::mem::take(&mut leases.held));
        }
        let files = answers.get(&watch).cloned().unwrap_or_default();
        for (&subscriber, viewer) in &mut host.open {
            if viewer.watch != watch {
                continue;
            }
            let viewed = std::mem::replace(&mut viewer.viewed, Viewed::Empty);
            viewer.viewed = match viewed {
                Viewed::Value(_) if edited && draw(4) == 0 => {
                    told.push_back((subscriber, None));
                    Viewed::Unheld(viewed.files().to_vec())
                }
                Viewed::Empty if edited => {
                    told.push_back((subscriber, None));
                    Viewed::Unheld(Vec::new())
                }
                Viewed::Unheld(_) if edited => viewed,
                _ => {
                    if let Some(owed) = moved.get(&viewer.client).and_then(|leases| leases.owed) {
                        told.push_back((subscriber, Some(owed)));
                    }
                    Viewed::Value(files.clone())
                }
            };
        }
        for (client, leases) in moved {
            host.release(client, leases.released);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/queries/watches.yaml, Urls
    fn publish(
        fan: &mut Fan,
        answers: &mut BTreeMap<u32, Vec<String>>,
        draw: &mut dyn FnMut(u32) -> u32,
        idle: &mut usize,
    ) -> Option<(u32, bool, BTreeMap<u32, Leases>)> {
        let watches: Vec<u32> = fan.shared.keys().copied().collect();
        let &watch = watches.get(draw(2) as usize)?;
        let mut reached: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for subscriber in fan.shared.get(&watch)?.ids() {
            reached
                .entry(fan.client(subscriber))
                .or_default()
                .push(subscriber);
        }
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
                let moved = fan.name(watch, Named::Edited { put, dropped }, &reached);
                *idle += moved.len() + fan.leased.len() - before;
                return None;
            }
            Named::Edited { put, dropped }
        };
        let edited = matches!(named, Named::Edited { .. });
        Some((watch, edited, fan.name(watch, named, &reached)))
    }
}
