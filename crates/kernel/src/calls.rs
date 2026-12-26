//! docs/spec/runtime/kernel.yaml, Gated

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use storage::EmbeddedStore;
use value::Value;

use crate::broken::Broken;
use crate::handlers::{Parked, Unready};
use crate::identity::Subject;
use crate::outbox::Outbox;

/// docs/spec/runtime/kernel.yaml, Gated
pub(crate) struct Tenure {
    pub(crate) key: String,
    pub(crate) identity: Option<Value>,
}

impl Tenure {
    /// docs/spec/mutations/revisions.yaml, Called
    fn holder(&self) -> Option<((String, String), String)> {
        let subject = Subject::decode(self.identity.as_ref()?)?;
        Some((subject.record(), self.key.clone()))
    }
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
    Awaited,
    Admitted,
    Offline,
}

/// docs/spec/runtime/calls.yaml, Took
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    Provider,
    Loaded,
    Deployment,
}

/// docs/spec/fields/sealed.yaml, Looked
#[derive(Clone, PartialEq, Eq)]
enum Look {
    /// docs/spec/fields/sealed.yaml, Looked
    Unasked(u64),
    Asked,
    Mapped,
    Refused,
    /// docs/spec/fields/sealed.yaml, Looked
    Exceeded(Arc<BTreeSet<(String, String)>>),
}

/// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Looked
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Parks {
    Parked,
    Refused,
    Exceeded,
}

enum Verdict {
    Serve,
    Wait(u32),
    Left,
    Offline,
}

/// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked, Reconcile
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Origin {
    Relaunched,
    Made,
}

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
pub(crate) type Arrival = (Origin, u64);

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CallId {
    Relaunched(u64),
    Made(u32),
}

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
#[derive(Clone)]
pub(crate) enum Account {
    /// docs/spec/runtime/kernel.yaml, Gated
    Unread { provider: u32, generation: u32 },
    /// docs/spec/runtime/kernel.yaml, Gated
    Guessed {
        provider: u32,
        generation: u32,
        subject: Subject,
    },
    /// docs/spec/runtime/kernel.yaml, Gated
    Named(Subject),
    /// docs/spec/runtime/kernel.yaml, Gated
    Nobody,
}

/// docs/spec/fields/sealed.yaml, Laid
pub(crate) enum Author {
    Unnamed,
    Elsewhere,
    Stands(String),
}

impl Account {
    /// docs/spec/storage/outbox.md, Parked
    pub(crate) fn record(&self) -> Option<(String, String)> {
        match self {
            Self::Named(subject) => Some(subject.record()),
            Self::Unread { .. } | Self::Guessed { .. } | Self::Nobody => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    const fn unread(&self) -> Option<u32> {
        match self {
            Self::Unread { provider, .. } | Self::Guessed { provider, .. } => Some(*provider),
            Self::Named(_) | Self::Nobody => None,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Loaded
pub(crate) enum Until {
    Turn,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/mutations/online.yaml, Unheld, Woken
    #[cfg_attr(
        not(feature = "counters"),
        expect(dead_code, reason = "docs/spec/runtime/kernel.yaml, Gauged")
    )]
    Met(Unready),
    /// docs/spec/runtime/kernel.yaml, Loaded
    Unheld,
    /// docs/spec/storage/end.md, Failed
    Store,
    /// docs/spec/runtime/kernel.yaml, Awaited
    Parked(Parked),
}

impl Until {
    pub(crate) fn parked(waiter: Option<Parked>) -> Self {
        waiter.map_or(Self::Turn, Self::Parked)
    }

    fn waiter(self) -> Option<Parked> {
        match self {
            Self::Parked(parked) => Some(parked),
            Self::Turn | Self::Met(_) | Self::Unheld | Self::Store => None,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Loaded, Gauged
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocker {
    Turn,
    Slot,
    Rows,
    Pages,
    Bytes,
    Unheld,
    Store,
    Account,
    Deployment,
}

/// docs/spec/runtime/kernel.yaml, Loaded, Gauged
#[cfg(feature = "counters")]
impl From<&Unready> for Blocker {
    fn from(unready: &Unready) -> Self {
        match unready {
            Unready::Unlanded => Self::Bytes,
            Unready::Unheld => Self::Unheld,
            Unready::Unmapped(_) => Self::Rows,
            Unready::Dormant(_) => Self::Pages,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Gated, Awaited
struct Ticket {
    call: CallId,
    request: CallRequest,
    arrival: Arrival,
    /// docs/spec/runtime/kernel.yaml, Loaded
    until: Until,
    account: Option<Account>,
    /// docs/spec/runtime/kernel.yaml, Gated
    replicated: bool,
}

impl Ticket {
    /// docs/engineering/size.yaml, Generics
    const fn arrival(&self) -> Arrival {
        self.arrival
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn bind(&mut self, account: Account, outbox: &mut Outbox) {
        outbox.bind(self.call, &account);
        self.account = Some(account);
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn read(
        &mut self,
        (provider, generation): (u32, u32),
        named: Option<&Subject>,
        outbox: &mut Outbox,
    ) -> Option<bool> {
        let bound = match &self.account {
            Some(Account::Unread {
                provider: of,
                generation: at,
            }) if *of == provider && *at == generation => {
                let Some(subject) = named else {
                    return Some(false);
                };
                subject.clone()
            }
            Some(Account::Guessed {
                provider: of,
                generation: at,
                subject: guess,
            }) if *of == provider && *at == generation => {
                if named != Some(guess) {
                    return Some(false);
                }
                guess.clone()
            }
            Some(Account::Nobody) => return named.map(|_| false),
            _ => return None,
        };
        self.bind(Account::Named(bound), outbox);
        Some(true)
    }
}

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
#[derive(Default)]
struct Waits {
    by_arrival: BTreeMap<Arrival, Ticket>,
    places: BTreeMap<CallId, Arrival>,
    by_provider: BTreeSet<(u32, Arrival)>,
    by_subject: HashMap<Subject, BTreeSet<Arrival>>,
}

impl Waits {
    fn providers(waiting: &Ticket) -> impl Iterator<Item = u32> {
        let stand = crate::provider_of(&waiting.request.stand);
        let unread = waiting
            .account
            .as_ref()
            .and_then(Account::unread)
            .filter(|provider| Some(*provider) != stand);
        stand.into_iter().chain(unread)
    }

    fn push(&mut self, waiting: Ticket, orphaned: bool) {
        let arrival = waiting.arrival;
        for provider in Self::providers(&waiting) {
            self.by_provider.insert((provider, arrival));
        }
        self.places.insert(waiting.call, arrival);
        self.by_arrival.insert(arrival, waiting);
        if orphaned {
            self.orphan(arrival);
        }
    }

    fn take(&mut self, arrival: Arrival) -> Option<Ticket> {
        self.adopt(arrival);
        let waiting = self.by_arrival.remove(&arrival)?;
        for provider in Self::providers(&waiting) {
            self.by_provider.remove(&(provider, arrival));
        }
        self.places.remove(&waiting.call);
        Some(waiting)
    }

    fn orphan(&mut self, arrival: Arrival) {
        if let Some(Account::Named(subject)) = self
            .by_arrival
            .get(&arrival)
            .and_then(|waiting| waiting.account.as_ref())
        {
            self.by_subject
                .entry(subject.clone())
                .or_default()
                .insert(arrival);
        }
    }

    fn adopt(&mut self, arrival: Arrival) {
        if let Some(Account::Named(subject)) = self
            .by_arrival
            .get(&arrival)
            .and_then(|waiting| waiting.account.as_ref())
            && let Some(arrivals) = self.by_subject.get_mut(subject)
        {
            arrivals.remove(&arrival);
            if arrivals.is_empty() {
                self.by_subject.remove(subject);
            }
        }
    }

    fn remove(&mut self, call: CallId) {
        if let Some(arrival) = self.places.get(&call).copied() {
            self.take(arrival);
        }
    }

    fn get(&self, call: CallId) -> Option<&Ticket> {
        self.by_arrival.get(self.places.get(&call)?)
    }

    fn on(&self, provider: u32) -> Vec<Arrival> {
        waiting_on(&self.by_provider, provider)
    }

    fn of(&self, subject: &Subject) -> Vec<Arrival> {
        self.by_subject
            .get(subject)
            .map_or_else(Vec::new, |arrivals| arrivals.iter().copied().collect())
    }

    fn drain(&mut self) -> Vec<Ticket> {
        self.places.clear();
        self.by_provider.clear();
        self.by_subject.clear();
        std::mem::take(&mut self.by_arrival).into_values().collect()
    }

    fn iter(&self) -> impl Iterator<Item = &Ticket> {
        self.by_arrival.values()
    }

    fn is_empty(&self) -> bool {
        self.by_arrival.is_empty()
    }
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Default)]
struct Blocked {
    by_provider: BTreeMap<(u32, Arrival), Ticket>,
    places: BTreeMap<CallId, (u32, Arrival)>,
}

impl Blocked {
    fn push(&mut self, provider: u32, waiting: Ticket) {
        self.places
            .insert(waiting.call, (provider, waiting.arrival));
        self.by_provider
            .insert((provider, waiting.arrival), waiting);
    }

    fn withdraw(&mut self, call: CallId) -> bool {
        let Some(place) = self.places.get(&call) else {
            return false;
        };
        if self
            .by_provider
            .get(place)
            .is_some_and(|waiting| waiting.request.kind == CallKind::Mutation)
        {
            return false;
        }
        self.remove(call).is_some()
    }

    fn remove(&mut self, call: CallId) -> Option<Ticket> {
        let place = self.places.remove(&call)?;
        self.by_provider.remove(&place)
    }

    fn account(&self, call: CallId) -> Option<&Account> {
        self.by_provider
            .get(self.places.get(&call)?)?
            .account
            .as_ref()
    }

    fn on(&self, provider: u32) -> Vec<CallId> {
        self.by_provider
            .range((provider, (Origin::Relaunched, 0))..)
            .take_while(|((of, _), _)| *of == provider)
            .map(|(_, waiting)| waiting.call)
            .collect()
    }

    fn take(&mut self, provider: u32) -> Vec<Ticket> {
        self.take_if(provider, &|_| true)
    }

    fn take_if(&mut self, provider: u32, taken: &dyn Fn(&Ticket) -> bool) -> Vec<Ticket> {
        let keys: Vec<(u32, Arrival)> = self
            .by_provider
            .range((provider, (Origin::Relaunched, 0))..)
            .take_while(|((of, _), _)| *of == provider)
            .filter(|(_, waiting)| taken(waiting))
            .map(|(key, _)| *key)
            .collect();
        let mut taken = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(held) = self.by_provider.remove(&key) {
                self.places.remove(&held.call);
                taken.push(held);
            }
        }
        taken
    }

    fn drain(&mut self) -> Vec<Ticket> {
        self.places.clear();
        std::mem::take(&mut self.by_provider)
            .into_values()
            .collect()
    }

    fn is_empty(&self) -> bool {
        self.places.is_empty()
    }
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Default)]
struct Readied {
    by_arrival: BTreeMap<Arrival, Ready>,
    places: BTreeMap<CallId, Arrival>,
    by_provider: BTreeSet<(u32, Arrival)>,
}

impl Readied {
    fn push(&mut self, ready: Ready) {
        if let Some(provider) = crate::provider_of(&ready.request.stand) {
            self.by_provider.insert((provider, ready.arrival));
        }
        self.places.insert(ready.call, ready.arrival);
        self.by_arrival.insert(ready.arrival, ready);
    }

    fn remove(&mut self, call: CallId) -> Option<Ready> {
        let arrival = self.places.remove(&call)?;
        let ready = self.by_arrival.remove(&arrival)?;
        if let Some(provider) = crate::provider_of(&ready.request.stand) {
            self.by_provider.remove(&(provider, arrival));
        }
        Some(ready)
    }

    fn withdraw(&mut self, call: CallId) -> bool {
        self.places
            .get(&call)
            .and_then(|arrival| self.by_arrival.get(arrival))
            .is_some_and(|ready| ready.request.kind != CallKind::Mutation)
            && self.remove(call).is_some()
    }

    fn take(&mut self, provider: u32) -> Vec<Ready> {
        let arrivals = waiting_on(&self.by_provider, provider);
        let mut taken = Vec::with_capacity(arrivals.len());
        for arrival in arrivals {
            self.by_provider.remove(&(provider, arrival));
            if let Some(ready) = self.by_arrival.remove(&arrival) {
                self.places.remove(&ready.call);
                taken.push(ready);
            }
        }
        taken
    }

    fn drain(&mut self) -> Vec<Ready> {
        self.places.clear();
        self.by_provider.clear();
        std::mem::take(&mut self.by_arrival).into_values().collect()
    }

    fn iter(&self) -> impl Iterator<Item = &Ready> {
        self.by_arrival.values()
    }

    fn is_empty(&self) -> bool {
        self.by_arrival.is_empty()
    }
}

/// docs/spec/runtime/kernel.yaml, Gated
pub(crate) struct Ready {
    pub(crate) call: CallId,
    pub(crate) request: CallRequest,
    pub(crate) identity: Option<Value>,
    pub(crate) partition: String,
    pub(crate) arrival: Arrival,
    /// docs/spec/runtime/kernel.yaml, Awaited, Loaded
    pub(crate) waiter: Option<Parked>,
    pub(crate) account: Option<Account>,
    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) replicated: bool,
}

/// docs/spec/runtime/kernel.yaml, Gated
impl From<Ready> for Ticket {
    fn from(ready: Ready) -> Self {
        Self {
            call: ready.call,
            request: ready.request,
            arrival: ready.arrival,
            until: Until::parked(ready.waiter),
            account: ready.account,
            replicated: ready.replicated,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
pub(crate) type Laid<'a> = (CallId, &'a CallRequest, Option<(String, String)>);

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/sync/reset.md, Carried
pub(crate) type Bound = (CallId, CallRequest, Option<Account>);

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Default)]
pub(crate) struct Carried {
    pub(crate) calls: Vec<Bound>,
    pub(crate) deferred: Vec<Bound>,
    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) waiters: Vec<Parked>,
}

pub(crate) struct Calls {
    stands: Tenure,
    /// docs/spec/mutations/revisions.yaml, Called
    held: Arc<storage::Held>,
    /// docs/spec/runtime/kernel.yaml, Gated
    moves: u32,
    /// docs/spec/runtime/kernel.yaml, Gated
    changes: u32,
    gates: BTreeMap<u32, Gate>,
    /// docs/spec/runtime/kernel.yaml, Gated
    blocked: Blocked,
    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    unbound: Waits,
    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    renamed: BTreeSet<CallId>,
    ready: Readied,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/disclosure.yaml, Behind
    loading: Waits,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/mutations/online.yaml, Offline
    deferred: BTreeMap<CallId, Ticket>,
    /// docs/spec/runtime/kernel.yaml, Loaded
    landed: bool,
    /// docs/spec/fields/sealed.yaml, Looked
    looked: BTreeMap<(String, String), Look>,
    /// docs/spec/fields/sealed.yaml, Looked
    asks: u64,
    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    untaken: BTreeSet<CallId>,
    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    waited: Vec<(CallId, Wait)>,
    /// docs/spec/runtime/kernel.yaml, Gated
    made: u64,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    relaunched: u64,
    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    visits: u64,
    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    recalls: u64,
    /// docs/spec/runtime/kernel.yaml, Gauged, Gated
    #[cfg(feature = "counters")]
    ungranted: u64,
    /// docs/spec/runtime/kernel.yaml, Gauged, Gated
    #[cfg(feature = "counters")]
    examined: u64,
    /// docs/spec/runtime/kernel.yaml, Gauged, Gated
    #[cfg(feature = "counters")]
    unordered: u64,
}

impl Calls {
    pub(crate) fn new(stands: Tenure) -> Self {
        Self {
            held: Arc::new(stands.holder().into_iter().collect()),
            stands,
            moves: 0,
            changes: 0,
            gates: BTreeMap::new(),
            blocked: Blocked::default(),
            unbound: Waits::default(),
            renamed: BTreeSet::new(),
            ready: Readied::default(),
            loading: Waits::default(),
            deferred: BTreeMap::new(),
            landed: false,
            looked: BTreeMap::new(),
            asks: 0,
            untaken: BTreeSet::new(),
            waited: Vec::new(),
            made: 0,
            relaunched: 0,
            #[cfg(feature = "counters")]
            visits: 0,
            #[cfg(feature = "counters")]
            recalls: 0,
            #[cfg(feature = "counters")]
            ungranted: 0,
            #[cfg(feature = "counters")]
            examined: 0,
            #[cfg(feature = "counters")]
            unordered: 0,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn take(
        &mut self,
        input: CoreInput,
        (account, replicated): (Option<Account>, bool),
        refused: Option<&CoreAnswer>,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        match input {
            CoreInput::Call { call, request } => match refused {
                None => {
                    let arrival = self.made();
                    self.arrive(
                        Ticket {
                            call: CallId::Made(call),
                            request,
                            arrival,
                            until: Until::Turn,
                            account,
                            replicated,
                        },
                        (store, &mut *broken),
                        outbox,
                    );
                }
                Some(refused) => {
                    outbox.settle((store, &mut *broken), CallId::Made(call), refused.clone());
                }
            },
            CoreInput::Abandon { call } => {
                let call = CallId::Made(call);
                if self.blocked.withdraw(call) || self.ready.withdraw(call) {
                    outbox.forget(call);
                }
            }
            _ => {}
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn serve(
        &mut self,
        refused: Option<&CoreAnswer>,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) -> (Vec<Ready>, Vec<Parked>) {
        let mut waiters = Vec::new();
        if let Some(refused) = refused {
            self.unload();
            for waiting in self
                .blocked
                .drain()
                .into_iter()
                .chain(self.unbound.drain())
                .chain(self.loading.drain())
                .chain(std::mem::take(&mut self.deferred).into_values())
            {
                outbox.settle((store, &mut *broken), waiting.call, refused.clone());
                waiters.extend(waiting.until.waiter());
            }
        }
        if std::mem::take(&mut self.landed) && !self.loading.is_empty() {
            self.unload();
            for waiting in self.loading.drain() {
                self.arrive(waiting, (store, &mut *broken), outbox);
            }
        }
        let ready = self.ready.drain();
        #[cfg(feature = "counters")]
        {
            self.unordered += unordered(&ready);
        }
        #[cfg(feature = "counters")]
        {
            let ungranted = ready.iter().filter(|ready| {
                ready.partition != self.stands.key
                    || ready.identity != self.stands.identity
                    || !matches!(self.verdict(&ready.request.stand), Verdict::Serve)
            });
            self.ungranted += u64::try_from(ungranted.count()).unwrap_or(u64::MAX);
        }
        (ready, waiters)
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/sync/reset.md, Carried
    pub(crate) fn carry(&mut self) -> Carried {
        self.unload();
        let mut calls: Vec<Ticket> = self
            .loading
            .drain()
            .into_iter()
            .chain(self.blocked.drain())
            .chain(self.unbound.drain())
            .chain(self.ready.drain().into_iter().map(Ticket::from))
            .collect();
        calls.sort_unstable_by_key(Ticket::arrival);
        let mut deferred: Vec<Ticket> = std::mem::take(&mut self.deferred).into_values().collect();
        deferred.sort_unstable_by_key(Ticket::arrival);
        let mut waiters = Vec::new();
        Carried {
            calls: calls
                .into_iter()
                .map(|waiting| {
                    waiters.extend(waiting.until.waiter());
                    (waiting.call, waiting.request, waiting.account)
                })
                .collect(),
            deferred: deferred
                .into_iter()
                .map(|waiting| (waiting.call, waiting.request, waiting.account))
                .collect(),
            waiters,
        }
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    pub(crate) fn owe(&mut self, call: u32, kind: CallKind) {
        if kind == CallKind::Mutation {
            self.untaken.insert(CallId::Made(call));
        }
    }

    /// docs/spec/runtime/calls.yaml, Took; docs/spec/runtime/kernel.yaml, Reopened
    pub(crate) fn follow(&mut self, ended: &mut Self) {
        self.untaken.append(&mut ended.untaken);
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    pub(crate) fn took(&mut self, settled: &[CallId]) -> u32 {
        let waited = std::mem::take(&mut self.waited);
        if self.untaken.is_empty() {
            return 0;
        }
        #[cfg(feature = "counters")]
        {
            self.visits += u64::try_from(settled.len() + waited.len()).unwrap_or(u64::MAX);
        }
        let before = self.untaken.len();
        for call in settled {
            self.untaken.remove(call);
        }
        for (call, wait) in waited {
            let waits = match wait {
                Wait::Provider => self.blocked.places.contains_key(&call),
                Wait::Loaded | Wait::Deployment => true,
            };
            if waits {
                self.untaken.remove(&call);
            }
        }
        u32::try_from(before - self.untaken.len()).unwrap_or(u32::MAX)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn quiet(&self) -> bool {
        self.blocked.is_empty()
            && self.unbound.is_empty()
            && self.ready.is_empty()
            && self.loading.is_empty()
            && self.deferred.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn load(
        &mut self,
        call: CallId,
        request: CallRequest,
        arrival: Arrival,
        until: Until,
        (account, replicated): (Option<Account>, bool),
    ) {
        self.wait_loading(Ticket {
            call,
            request,
            arrival,
            until,
            account,
            replicated,
        });
        self.wait(call, Wait::Loaded);
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    fn wait(&mut self, call: CallId, wait: Wait) {
        if self.untaken.contains(&call) {
            self.waited.push((call, wait));
        }
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    fn unload(&mut self) {
        self.waited.retain(|(_, wait)| *wait != Wait::Loaded);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded, Gauged
    #[cfg(feature = "counters")]
    pub(crate) fn waits_on(&self, named: &dyn Fn(CallId) -> bool, slot: bool) -> Option<Blocker> {
        if let Some(ticket) = self.loading.iter().find(|ticket| named(ticket.call)) {
            let held = match ticket.until {
                Until::Turn => self.loading.iter().next()?,
                Until::Met(_) | Until::Unheld | Until::Store | Until::Parked(_) => ticket,
            };
            return Some(match &held.until {
                Until::Turn if slot => Blocker::Slot,
                Until::Turn => Blocker::Turn,
                Until::Met(unready) => unready.into(),
                Until::Parked(parked) => (&parked.loading).into(),
                Until::Unheld => Blocker::Unheld,
                Until::Store => Blocker::Store,
            });
        }
        if (self.blocked.by_provider.values().chain(self.unbound.iter()))
            .any(|ticket| named(ticket.call))
        {
            return Some(Blocker::Account);
        }
        (self.deferred.values())
            .any(|ticket| named(ticket.call))
            .then_some(Blocker::Deployment)
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn loading(&self) -> bool {
        !self.loading.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn defer(
        &mut self,
        call: CallId,
        request: CallRequest,
        arrival: Arrival,
        (account, replicated): (Option<Account>, bool),
    ) {
        self.deferred.insert(
            call,
            Ticket {
                call,
                request,
                arrival,
                until: Until::Turn,
                account,
                replicated,
            },
        );
        self.wait(call, Wait::Deployment);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/sync/reset.md, Carried
    pub(crate) fn carried(
        &mut self,
        call: CallId,
        request: CallRequest,
        made: (Option<Account>, bool),
    ) {
        let arrival = self.made();
        self.defer(call, request, arrival, made);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    pub(crate) fn relaunching(&mut self) -> Arrival {
        self.relaunched += 1;
        (Origin::Relaunched, self.relaunched)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn made(&mut self) -> Arrival {
        self.made += 1;
        (Origin::Made, self.made)
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn sent(&mut self, call: CallId) {
        self.deferred.remove(&call);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn recall(&mut self, calls: &[CallId]) {
        let recalled: Vec<Ticket> = calls
            .iter()
            .filter_map(|call| {
                #[cfg(feature = "counters")]
                {
                    self.recalls += 1;
                }
                self.deferred.remove(call)
            })
            .collect();
        if recalled.is_empty() {
            return;
        }
        let back: BTreeSet<CallId> = recalled.iter().map(|waiting| waiting.call).collect();
        self.waited
            .retain(|(call, wait)| *wait != Wait::Deployment || !back.contains(call));
        for waiting in recalled {
            self.wait(waiting.call, Wait::Loaded);
            self.wait_loading(waiting);
        }
        self.landed = true;
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn parks(&mut self, loading: &Unready) -> Parks {
        let rows = match loading {
            Unready::Unlanded | Unready::Dormant(_) => return Parks::Parked,
            Unready::Unheld => return Parks::Refused,
            Unready::Unmapped(rows) => rows,
        };
        let looks = rows.iter().filter_map(|row| self.looked.get(row));
        if looks
            .clone()
            .any(|look| matches!(look, Look::Exceeded(asked) if asked.is_subset(rows)))
        {
            return Parks::Exceeded;
        }
        if looks
            .clone()
            .any(|look| matches!(look, Look::Mapped | Look::Refused))
        {
            return Parks::Refused;
        }
        self.ask(rows.iter().cloned(), false);
        Parks::Parked
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn unasked(&mut self) -> Vec<Vec<(String, String)>> {
        let mut asked: BTreeMap<u64, Vec<(String, String)>> = BTreeMap::new();
        for (row, looking) in &mut self.looked {
            if let Look::Unasked(ask) = *looking {
                *looking = Look::Asked;
                asked.entry(ask).or_default().push(row.clone());
            }
        }
        asked.into_values().collect()
    }

    /// docs/spec/fields/sealed.yaml, Looked
    fn ask(&mut self, rows: impl Iterator<Item = (String, String)>, again: bool) {
        let ask = self.asks;
        self.asks += 1;
        for row in rows {
            let looking = self.looked.entry(row).or_insert(Look::Unasked(ask));
            if again || matches!(looking, Look::Exceeded(_)) {
                *looking = Look::Unasked(ask);
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn looked(&mut self, rows: Vec<((String, String), bool)>) {
        for (row, mapped) in rows {
            let looking = if mapped { Look::Mapped } else { Look::Refused };
            self.looked.insert(row, looking);
        }
        self.landed |= !self.loading.is_empty();
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn exceeded(&mut self, rows: Vec<(String, String)>) {
        let asked = Arc::new(rows.iter().cloned().collect::<BTreeSet<_>>());
        for row in rows {
            self.looked.insert(row, Look::Exceeded(Arc::clone(&asked)));
        }
        self.landed |= !self.loading.is_empty();
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn unlooked(&mut self, rows: Vec<(String, String)>) {
        self.ask(rows.into_iter(), true);
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn judged(&mut self) {
        self.looked
            .retain(|_, looking| matches!(looking, Look::Unasked(_) | Look::Asked));
        if self.loading.is_empty() {
            self.looked.clear();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked, Reconcile
    pub(crate) fn reload(&mut self, calls: Vec<(CallId, CallRequest, Arrival)>) {
        if calls.is_empty() {
            return;
        }
        for (call, request, arrival) in calls {
            self.wait_loading(Ticket {
                call,
                request,
                arrival,
                until: Until::Turn,
                account: None,
                replicated: true,
            });
        }
        self.landed = true;
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn regate(
        &mut self,
        calls: Vec<(Bound, Arrival)>,
        live: &[(u32, Subject)],
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let naming = self.naming(live, None);
        for ((call, mut request, account), arrival) in calls {
            let Some(account) = account else {
                outbox.settle((store, &mut *broken), call, signed_out());
                continue;
            };
            let named = match &account {
                Account::Named(subject) => Some(subject.clone()),
                Account::Unread { .. } | Account::Guessed { .. } | Account::Nobody => None,
            };
            if named.is_some() {
                request.stand = Stand::Any;
            }
            let waiting = Ticket {
                call,
                request,
                arrival,
                account: Some(account),
                until: Until::Turn,
                replicated: true,
            };
            match named {
                Some(subject) => {
                    let to = naming.get(&subject).copied();
                    self.rehome(waiting, to, (store, &mut *broken), outbox);
                }
                None => self.arrive(waiting, (store, &mut *broken), outbox),
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn renamed(&mut self) -> BTreeSet<CallId> {
        std::mem::take(&mut self.renamed)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn named(
        &mut self,
        (provider, generation): (u32, u32),
        named: Option<&Subject>,
        live: &[(u32, Subject)],
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let naming = self.naming(live, Some(provider));
        let (mut bound, mut refused) = (Vec::new(), Vec::new());
        for waiting in self
            .blocked
            .by_provider
            .range_mut((provider, (Origin::Relaunched, 0))..)
            .take_while(|((of, _), _)| *of == provider)
            .map(|(_, waiting)| waiting)
        {
            match waiting.read((provider, generation), named, outbox) {
                Some(true) => bound.push(waiting.call),
                Some(false) => refused.push(waiting.call),
                None => {}
            }
        }
        for call in refused {
            self.blocked.remove(call);
            outbox.settle((store, &mut *broken), call, signed_out());
        }
        self.renamed.extend(bound.iter().copied());
        // docs/spec/runtime/kernel.yaml, Gated
        if self.gates.get(&provider) != Some(&Gate::Awaited) {
            for call in bound {
                if let Some(waiting) = self.blocked.remove(call) {
                    self.arrive(waiting, (store, &mut *broken), outbox);
                }
            }
        }
        let on = self.loading.on(provider);
        #[cfg(feature = "counters")]
        self.visited(on.len());
        for arrival in on {
            let Some(mut waiting) = self.loading.take(arrival) else {
                continue;
            };
            match waiting.read((provider, generation), named, outbox) {
                Some(true) => {
                    self.renamed.insert(waiting.call);
                }
                Some(false) => {
                    outbox.settle((store, &mut *broken), waiting.call, signed_out());
                    continue;
                }
                None => {}
            }
            if let Some(subject) = named
                && let Some(Account::Named(of)) = &waiting.account
                && of != subject
                && crate::provider_of(&waiting.request.stand) == Some(provider)
            {
                let Some(other) = naming.get(of) else {
                    self.unbound.push(waiting, true);
                    continue;
                };
                waiting.request.stand = Stand::Provider { provider: *other };
            }
            self.wait_loading(waiting);
        }
        if let Some(subject) = named {
            let of = self.loading.of(subject);
            #[cfg(feature = "counters")]
            self.visited(of.len());
            for arrival in of {
                self.restand(arrival, provider);
            }
        }
        for call in self.blocked.on(provider) {
            let Some(Account::Named(subject)) = self.blocked.account(call) else {
                continue;
            };
            if Some(subject) == named {
                continue;
            }
            let to = naming.get(subject).copied();
            let Some(waiting) = self.blocked.remove(call) else {
                continue;
            };
            match (named, to) {
                (None, None) => outbox.settle((store, &mut *broken), call, signed_out()),
                _ => self.rehome(waiting, to, (store, &mut *broken), outbox),
            }
        }
        match named {
            Some(subject) => self.bind(provider, subject, (store, broken), outbox),
            None => self.signed_off(provider, &naming, (store, broken), outbox),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn signed_off(
        &mut self,
        provider: u32,
        naming: &HashMap<&Subject, u32>,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let on = self.loading.on(provider);
        #[cfg(feature = "counters")]
        self.visited(on.len());
        let mut ended = Vec::new();
        for arrival in on {
            let Some(waiting) = self.loading.by_arrival.get(&arrival) else {
                continue;
            };
            let Some(Account::Named(subject)) = &waiting.account else {
                continue;
            };
            if crate::provider_of(&waiting.request.stand) != Some(provider) {
                continue;
            }
            match naming.get(subject) {
                Some(other) => self.restand(arrival, *other),
                None => ended.extend(self.loading.take(arrival).map(|waiting| waiting.call)),
            }
        }
        for call in ended {
            outbox.settle((store, &mut *broken), call, signed_out());
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn end_unread(
        &mut self,
        (provider, nobody): (u32, bool),
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let unread = |waiting: &Ticket| match &waiting.account {
            Some(Account::Nobody) => nobody,
            account => account.as_ref().and_then(Account::unread) == Some(provider),
        };
        self.end(provider, &unread, (store, broken), outbox);
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(crate) fn given_up(
        &mut self,
        provider: u32,
        given: Option<&Subject>,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        if let Some(subject) = given {
            for arrival in self.unbound.of(subject) {
                if self
                    .unbound
                    .by_arrival
                    .get(&arrival)
                    .is_some_and(|waiting| {
                        crate::provider_of(&waiting.request.stand) == Some(provider)
                    })
                    && let Some(waiting) = self.unbound.take(arrival)
                {
                    outbox.settle((store, &mut *broken), waiting.call, signed_out());
                }
            }
        }
        let ended = |waiting: &Ticket| match &waiting.account {
            Some(Account::Named(subject)) => Some(subject) == given,
            account => account.as_ref().and_then(Account::unread) == Some(provider),
        };
        self.end(provider, &ended, (store, broken), outbox);
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn end(
        &mut self,
        provider: u32,
        ended: &dyn Fn(&Ticket) -> bool,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let mut taken = self.blocked.take_if(provider, ended);
        let on = self.loading.on(provider);
        #[cfg(feature = "counters")]
        self.visited(on.len());
        for arrival in on {
            if self.loading.by_arrival.get(&arrival).is_some_and(ended) {
                taken.extend(self.loading.take(arrival));
            }
        }
        for waiting in taken {
            outbox.settle((store, &mut *broken), waiting.call, signed_out());
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn bind(
        &mut self,
        provider: u32,
        subject: &Subject,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let of = self.unbound.of(subject);
        #[cfg(feature = "counters")]
        self.visited(of.len());
        for arrival in of {
            if let Some(mut waiting) = self.unbound.take(arrival) {
                waiting.request.stand = Stand::Provider { provider };
                self.arrive(waiting, (store, &mut *broken), outbox);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    #[cfg_attr(
        not(feature = "counters"),
        expect(clippy::unused_self, reason = "docs/spec/runtime/kernel.yaml, Gauged")
    )]
    fn naming<'a>(
        &mut self,
        live: &'a [(u32, Subject)],
        but: Option<u32>,
    ) -> HashMap<&'a Subject, u32> {
        #[cfg(feature = "counters")]
        {
            self.examined += u64::try_from(live.len()).unwrap_or(u64::MAX);
        }
        let mut naming = HashMap::new();
        for (other, named) in live.iter().filter(|(other, _)| Some(*other) != but) {
            naming.entry(named).or_insert(*other);
        }
        naming
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn rehome(
        &mut self,
        mut waiting: Ticket,
        to: Option<u32>,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        match to {
            Some(other) => {
                waiting.request.stand = Stand::Provider { provider: other };
                self.arrive(waiting, (store, broken), outbox);
            }
            None => self.unbound.push(waiting, true),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn gates(&self, stand: &Stand, made: Option<&Account>) -> bool {
        match self.verdict(stand) {
            Verdict::Wait(_) => true,
            Verdict::Serve => match made {
                Some(Account::Named(_)) => self.misbound(made),
                Some(Account::Guessed { .. }) => true,
                Some(Account::Unread { .. } | Account::Nobody) => self.stands.identity.is_some(),
                None => false,
            },
            Verdict::Offline | Verdict::Left => false,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn gated_of(&self, calls: &BTreeSet<CallId>) -> Vec<Laid<'_>> {
        let mut found = Vec::with_capacity(calls.len());
        let mut rest = BTreeSet::new();
        for call in calls {
            let held = self
                .blocked
                .places
                .get(call)
                .and_then(|place| self.blocked.by_provider.get(place))
                .map(|waiting| (&waiting.request, waiting.account.as_ref()))
                .or_else(|| {
                    let ready = self.ready.by_arrival.get(self.ready.places.get(call)?)?;
                    Some((&ready.request, ready.account.as_ref()))
                });
            match held {
                Some(held) => found.push((*call, held)),
                None => {
                    rest.insert(*call);
                }
            }
        }
        if !rest.is_empty() {
            found.extend(
                rest.iter()
                    .filter_map(|call| self.unbound.get(*call).or_else(|| self.loading.get(*call)))
                    .map(|waiting| (waiting.call, (&waiting.request, waiting.account.as_ref()))),
            );
        }
        found
            .into_iter()
            .filter(|(_, (request, account))| {
                request.kind == CallKind::Mutation && account.is_some()
            })
            .map(|(call, (request, account))| (call, request, account.and_then(Account::record)))
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn gated(&self) -> impl Iterator<Item = Laid<'_>> {
        let ready = self
            .ready
            .iter()
            .filter(|ready| ready.account.is_some())
            .map(|ready| (ready.call, &ready.request, ready.account.as_ref()));
        self.blocked
            .by_provider
            .values()
            .chain(self.unbound.iter())
            .chain(
                self.loading
                    .iter()
                    .filter(|waiting| waiting.account.is_some()),
            )
            .map(|waiting| (waiting.call, &waiting.request, waiting.account.as_ref()))
            .chain(ready)
            .filter(|(_, request, _)| request.kind == CallKind::Mutation)
            .map(|(call, request, account)| (call, request, account.and_then(Account::record)))
    }

    /// docs/spec/storage/outbox.md, Parked
    pub(crate) fn unblock(&mut self, call: CallId) {
        self.blocked.remove(call);
        self.unbound.remove(call);
        self.loading.remove(call);
        self.ready.remove(call);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn landed(&mut self) {
        self.landed |= !self.loading.is_empty();
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn owed(&self) -> bool {
        self.landed
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn partition(&self) -> &str {
        self.stands.key.as_str()
    }

    pub(crate) fn serves(&self, stand: &Stand) -> bool {
        matches!(self.verdict(stand), Verdict::Serve)
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn refuses(&self, stand: &Stand) -> bool {
        matches!(self.verdict(stand), Verdict::Offline)
    }

    pub(crate) const fn moves(&self) -> u32 {
        self.moves
    }

    pub(crate) const fn changes(&self) -> u32 {
        self.changes
    }

    pub(crate) const fn standing(&self) -> &Tenure {
        &self.stands
    }

    /// docs/spec/mutations/revisions.yaml, Called
    pub(crate) const fn held(&self) -> &Arc<storage::Held> {
        &self.held
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn identity(&self) -> Option<Value> {
        self.stands.identity.clone()
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn stood(
        &mut self,
        stands: Tenure,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) -> bool {
        let moved = self.stands.key != stands.key;
        if moved {
            self.moves = self.moves.wrapping_add(1);
        }
        let named = self.stands.identity != stands.identity;
        self.changes = self.changes.wrapping_add(1);
        Arc::make_mut(&mut self.held).extend(stands.holder());
        self.stands = stands;
        if moved || named {
            for waiting in self.unready(None) {
                self.arrive(waiting, (store, &mut *broken), outbox);
            }
        }
        if named
            && !moved
            && let Some(subject) = self.stands.identity.as_ref().and_then(Subject::decode)
        {
            for arrival in self.unbound.of(&subject) {
                if self
                    .unbound
                    .by_arrival
                    .get(&arrival)
                    .is_some_and(|waiting| crate::provider_of(&waiting.request.stand).is_some())
                    && let Some(waiting) = self.unbound.take(arrival)
                {
                    self.arrive(waiting, (store, &mut *broken), outbox);
                }
            }
        }
        moved
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn unready(&mut self, provider: Option<u32>) -> Vec<Ticket> {
        let ended = match provider {
            Some(provider) => self.ready.take(provider),
            None => self.ready.drain(),
        };
        #[cfg(feature = "counters")]
        {
            self.visits += u64::try_from(ended.len()).unwrap_or(u64::MAX);
        }
        ended.into_iter().map(Ticket::from).collect()
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn gate(
        &mut self,
        provider: u32,
        gate: Gate,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        if self.gates.insert(provider, gate).is_none() {
            let on = self.loading.on(provider);
            #[cfg(feature = "counters")]
            self.visited(on.len());
            for arrival in on {
                self.loading.adopt(arrival);
            }
        }
        self.changes = self.changes.wrapping_add(1);
        for waiting in self.unready(Some(provider)) {
            self.arrive(waiting, (store, &mut *broken), outbox);
        }
        if gate == Gate::Awaited {
            return;
        }
        for waiting in self.blocked.take(provider) {
            self.arrive(waiting, (store, &mut *broken), outbox);
        }
        if gate == Gate::Admitted
            && let Some(subject) = self.stands.identity.as_ref().and_then(Subject::decode)
        {
            self.bind(provider, &subject, (store, broken), outbox);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    fn admitted(&mut self, waiting: &mut Ticket, outbox: &mut Outbox) {
        if waiting.account.is_some() {
            return;
        }
        let Some(account) = self.made_as(waiting) else {
            return;
        };
        waiting.bind(account, outbox);
        if outbox.waited(waiting.call).is_some() {
            self.renamed.insert(waiting.call);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn made_as(&self, waiting: &Ticket) -> Option<Account> {
        if !waiting.replicated || crate::provider_of(&waiting.request.stand).is_none() {
            return None;
        }
        self.stands
            .identity
            .as_ref()
            .and_then(Subject::decode)
            .map(Account::Named)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    const fn outlived(&self, waiting: &Ticket) -> bool {
        matches!(waiting.account, Some(Account::Nobody)) && self.stands.identity.is_some()
    }

    /// docs/spec/fields/sealed.yaml, Laid; docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn author(&self, stand: &Stand, account: Option<&Account>) -> Author {
        let stands = match account {
            None if !self.serves(stand) => return Author::Unnamed,
            None => true,
            Some(Account::Named(_)) => !self.misbound(account),
            Some(Account::Unread { .. } | Account::Guessed { .. } | Account::Nobody) => {
                return Author::Unnamed;
            }
        };
        if stands {
            Author::Stands(self.partition().to_owned())
        } else {
            Author::Elsewhere
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn misbound(&self, account: Option<&Account>) -> bool {
        matches!(account, Some(Account::Named(subject))
            if !self.stands.identity.as_ref().is_some_and(|identity| subject.names(identity)))
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn forget(
        &mut self,
        provider: u32,
        live: &[(u32, Subject)],
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        self.end_unread((provider, true), (store, &mut *broken), outbox);
        let naming = self.naming(live, Some(provider));
        let on = self.loading.on(provider);
        #[cfg(feature = "counters")]
        self.visited(on.len());
        for arrival in on {
            let Some(waiting) = self.loading.by_arrival.get(&arrival) else {
                continue;
            };
            if crate::provider_of(&waiting.request.stand) != Some(provider) {
                continue;
            }
            let other = match &waiting.account {
                Some(Account::Named(subject)) => naming.get(subject).copied(),
                _ => None,
            };
            match other {
                Some(other) => self.restand(arrival, other),
                None => self.loading.orphan(arrival),
            }
        }
        self.gates.remove(&provider);
        self.changes = self.changes.wrapping_add(1);
        let ended = self.unready(Some(provider));
        for waiting in self.blocked.take(provider).into_iter().chain(ended) {
            match &waiting.account {
                Some(Account::Named(subject)) => {
                    let to = naming.get(subject).copied();
                    self.rehome(waiting, to, (store, &mut *broken), outbox);
                }
                Some(Account::Unread { .. } | Account::Guessed { .. } | Account::Nobody) => {
                    outbox.settle((store, &mut *broken), waiting.call, signed_out());
                }
                None => self.arrive(waiting, (store, &mut *broken), outbox),
            }
        }
    }

    fn verdict(&self, stand: &Stand) -> Verdict {
        match stand {
            Stand::Any => Verdict::Serve,
            Stand::Provider { provider } => match self.gates.get(provider) {
                Some(Gate::Admitted) => Verdict::Serve,
                Some(Gate::Awaited) => Verdict::Wait(*provider),
                Some(Gate::Offline) => Verdict::Offline,
                None => Verdict::Left,
            },
            Stand::Partition { key } => {
                if self.stands.key == *key {
                    Verdict::Serve
                } else {
                    Verdict::Left
                }
            }
        }
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn ungranted(&self) -> u64 {
        self.ungranted
    }

    #[cfg(feature = "counters")]
    fn visit(&mut self) {
        self.visits += 1;
    }

    #[cfg(feature = "counters")]
    fn visited(&mut self, waiting: usize) {
        self.visits += u64::try_from(waiting).unwrap_or(u64::MAX);
    }

    /// docs/spec/runtime/kernel.yaml, Gated, Loaded
    fn wait_loading(&mut self, waiting: Ticket) {
        let orphaned = crate::provider_of(&waiting.request.stand)
            .is_some_and(|provider| !self.gates.contains_key(&provider));
        self.loading.push(waiting, orphaned);
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn restand(&mut self, arrival: Arrival, provider: u32) {
        if let Some(mut waiting) = self.loading.take(arrival) {
            waiting.request.stand = Stand::Provider { provider };
            self.wait_loading(waiting);
        }
    }

    fn arrive(
        &mut self,
        mut waiting: Ticket,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        #[cfg(feature = "counters")]
        self.visit();
        let verdict = self.verdict(&waiting.request.stand);
        // docs/spec/runtime/kernel.yaml, Gated
        let unbound = if self.outlived(&waiting) {
            crate::provider_of(&waiting.request.stand)
        } else {
            waiting.account.as_ref().and_then(Account::unread)
        };
        if matches!(verdict, Verdict::Serve)
            && let Some(provider) = unbound
        {
            let call = waiting.call;
            self.blocked.push(provider, waiting);
            return self.wait(call, Wait::Provider);
        }
        match verdict {
            Verdict::Serve if self.misbound(waiting.account.as_ref()) => {
                self.unbound.push(waiting, true);
            }
            Verdict::Serve => {
                let identity = self.identity();
                self.admitted(&mut waiting, outbox);
                self.ready.push(Ready {
                    call: waiting.call,
                    request: waiting.request,
                    identity,
                    partition: self.stands.key.clone(),
                    arrival: waiting.arrival,
                    waiter: waiting.until.waiter(),
                    account: waiting.account,
                    replicated: waiting.replicated,
                });
            }
            Verdict::Wait(provider) => {
                let call = waiting.call;
                self.blocked.push(provider, waiting);
                self.wait(call, Wait::Provider);
            }
            // docs/spec/runtime/kernel.yaml, Gated
            Verdict::Left if matches!(waiting.account, Some(Account::Named(_))) => {
                self.unbound.push(waiting, true);
            }
            Verdict::Left => outbox.settle((store, &mut *broken), waiting.call, CoreAnswer::Left),
            // docs/spec/runtime/kernel.yaml, Admitted
            Verdict::Offline => match crate::provider_of(&waiting.request.stand) {
                Some(provider) if outbox.waited(waiting.call).is_some() => {
                    let call = waiting.call;
                    self.admitted(&mut waiting, outbox);
                    self.blocked.push(provider, waiting);
                    self.wait(call, Wait::Provider);
                }
                _ => outbox.settle((store, &mut *broken), waiting.call, offline()),
            },
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Gated
fn waiting_on(by_provider: &BTreeSet<(u32, Arrival)>, provider: u32) -> Vec<Arrival> {
    by_provider
        .range((provider, (Origin::Relaunched, 0))..)
        .take_while(|(of, _)| *of == provider)
        .map(|(_, arrival)| *arrival)
        .collect()
}

/// docs/spec/runtime/kernel.yaml, Gauged, Gated
#[cfg(feature = "counters")]
fn unordered(ready: &[Ready]) -> u64 {
    let behind = ready
        .windows(2)
        .filter(|pair| matches!(pair, [first, second] if second.arrival < first.arrival));
    u64::try_from(behind.count()).unwrap_or(u64::MAX)
}

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/errors/codes.yaml, Rejected
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn signed_out() -> CoreAnswer {
    let mut failure = binding::Failure::coded(
        "EMBEDDED_REJECTED",
        "The account this call was made as signed out on this device before the call ran.",
    );
    failure.data = Some(Value::Object(value::Object::from([(
        "reason",
        Value::String("signedOut".to_owned()),
    )])));
    CoreAnswer::Failed { failure }
}

/// docs/spec/runtime/kernel.yaml, Gated
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn offline() -> CoreAnswer {
    crate::failed(&unadmitted())
}

/// docs/spec/runtime/kernel.yaml, Gated
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unadmitted() -> binding::Failure {
    binding::Failure::coded(
        "EMBEDDED_OFFLINE",
        "The token provider names an identity this device has not accepted, and no deployment of this build can accept it now.",
    )
}
