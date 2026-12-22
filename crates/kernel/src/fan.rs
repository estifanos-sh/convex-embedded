//! docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use binding::{CallRequest, CoreAnswer, CoreInput, Stand, Writer};
use value::{Digest, Domain};

use crate::edits::Shape;
use crate::few::Few;
use crate::watch::Routed;

/// docs/spec/runtime/kernel.yaml, Subscribed
type Reached<'a> = (Vec<u32>, Option<(&'a [u8], Option<Shape>)>);

/// docs/spec/runtime/kernel.yaml, Found
pub(crate) const FIRST: u32 = 1 << 31;

struct Shared {
    provider: u32,
    /// docs/spec/runtime/kernel.yaml, Subscribed
    request: Arc<CallRequest>,
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan
    hosted: Few<u32>,
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan
    unhosted: Few<u32>,
    /// docs/spec/runtime/kernel.yaml, Subscribed
    last: Option<(i64, Last)>,
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
    files: BTreeMap<String, u32>,
    /// docs/spec/queries/watches.yaml, Urls
    debts: BTreeMap<u32, Debts>,
}

/// docs/spec/queries/watches.yaml, Urls
#[derive(Default)]
struct Debts {
    next: u32,
    /// docs/spec/queries/watches.yaml, Urls
    untold: BTreeMap<u32, VecDeque<Arc<Owed>>>,
}

/// docs/spec/queries/watches.yaml, Urls
struct Owed {
    id: u32,
    files: Vec<String>,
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
    early: BTreeMap<(u32, u32), Stand>,
    by_client: BTreeSet<(u32, u32, u32)>,
    /// docs/spec/queries/watches.yaml, Urls
    leased: BTreeMap<(u32, String), u32>,
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
    moved: Vec<(u32, Leases)>,
    #[cfg(feature = "counters")]
    visits: u64,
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
    fn holds(by_client: &BTreeSet<(u32, u32, u32)>, client: u32, watch: u32) -> bool {
        by_client
            .range((client, watch, 0)..=(client, watch, u32::MAX))
            .next()
            .is_some()
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn join(
        &mut self,
        (subscriber, client): (u32, u32),
        provider: u32,
        request: &Arc<CallRequest>,
        hosted: bool,
    ) -> Joined {
        if self.subscribers.contains_key(&subscriber) {
            return Joined::Held;
        }
        let key = key(provider, request);
        if let Some(&watch) = self.by_key.get(&key) {
            self.subscribers
                .insert(subscriber, Subscribed { client, watch });
            let Some(shared) = self.shared.get_mut(&watch) else {
                return Joined::Held;
            };
            let scoped = (hosted && shared.hosted.is_empty()).then_some(true);
            shared.subscribe(subscriber, hosted);
            let first = !Self::holds(&self.by_client, client, watch);
            self.by_client.insert((client, watch, subscriber));
            if first && !shared.files.is_empty() {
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
            return Joined::Shared { watch, scoped };
        }
        self.next = self.next.wrapping_add(1) & !FIRST;
        let watch = self.next;
        self.subscribers
            .insert(subscriber, Subscribed { client, watch });
        self.by_client.insert((client, watch, subscriber));
        self.by_key.insert(key, watch);
        let mut shared = Box::new(Shared {
            provider,
            request: Arc::clone(request),
            hosted: Few::default(),
            unhosted: Few::default(),
            last: None,
            files: BTreeMap::new(),
            debts: BTreeMap::new(),
        });
        shared.subscribe(subscriber, hosted);
        self.shared.insert(watch, shared);
        Joined::Opened(watch)
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn early(&mut self, subscriber: u32, client: u32, stand: Stand) {
        self.early.insert((client, subscriber), stand);
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn sourced(&mut self, client: u32) -> Vec<(u32, Stand)> {
        let mut theirs = Vec::new();
        while let Some(key) = self
            .early
            .range((client, 0)..=(client, u32::MAX))
            .next()
            .map(|(key, _)| *key)
        {
            if let Some(stand) = self.early.remove(&key) {
                theirs.push((key.1, stand));
            }
        }
        theirs
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn remade(&self, subscriber: u32, stand: Stand) -> Option<CoreInput<'static>> {
        let Subscribed { client, watch } = *self.subscribers.get(&subscriber)?;
        let shared = self.shared.get(&watch)?;
        Some(CoreInput::Watch {
            watch: subscriber,
            provider: client,
            request: CallRequest {
                stand,
                ..(*shared.request).clone()
            },
            hosted: shared.hosted.get(&subscriber).is_some(),
        })
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed
    pub(crate) fn leave(&mut self, subscriber: u32) -> Left {
        self.told(subscriber, None);
        let Some(Subscribed { client, watch }) = self.subscribers.remove(&subscriber) else {
            return Left::Unknown;
        };
        self.early.remove(&(client, subscriber));
        self.by_client.remove(&(client, watch, subscriber));
        let last = !Self::holds(&self.by_client, client, watch);
        let Some(shared) = self.shared.get_mut(&watch) else {
            return Left::Unknown;
        };
        if last {
            shared.debts.remove(&client);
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
        while let Some(&(_, watch, subscriber)) = self
            .by_client
            .range((client, 0, 0)..=(client, u32::MAX, u32::MAX))
            .next()
        {
            self.by_client.remove(&(client, watch, subscriber));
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

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    pub(crate) const fn visits(&self) -> u64 {
        self.visits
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
        let shown = self.shared.get_mut(&watch)?.debts.get_mut(&client)?;
        if !shown.untold.contains_key(&subscriber) {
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
            .and_then(|shared| shared.debts.get_mut(&client))
        else {
            return;
        };
        let next = shown.next;
        let Some(untold) = shown.untold.get_mut(&subscriber) else {
            return;
        };
        let mut released = Vec::new();
        while let Some(owed) = untold.pop_front_if(|owed| {
            #[cfg(feature = "counters")]
            {
                self.visits += 1;
            }
            through.is_none_or(|through| next.wrapping_sub(owed.id) >= next.wrapping_sub(through))
        }) {
            let Some(owed) = Arc::into_inner(owed) else {
                continue;
            };
            for file in owed.files {
                lease(&mut self.leased, client, &file, false, &mut released);
            }
        }
        if untold.is_empty() {
            shown.untold.remove(&subscriber);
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
        for (&client, subscribers) in reached {
            let mut leases = Leases::default();
            for file in &added {
                lease(&mut self.leased, client, file, true, &mut leases.held);
            }
            if edited && !gone.is_empty() {
                let shown = shared.debts.entry(client).or_default();
                shown.next = shown.next.wrapping_add(1);
                let owed = Arc::new(Owed {
                    id: shown.next,
                    files: gone.clone(),
                });
                for &subscriber in subscribers {
                    let untold = shown.untold.entry(subscriber).or_default();
                    untold.push_back(Arc::clone(&owed));
                }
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
    pub(crate) fn reopened(&self) -> Vec<Routed> {
        self.shared
            .iter()
            .map(|(watch, shared)| Routed::Open {
                watch: *watch,
                provider: shared.provider,
                request: Arc::clone(&shared.request),
                hosted: !shared.hosted.is_empty(),
            })
            .collect()
    }
}
