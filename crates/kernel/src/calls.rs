//! docs/spec/runtime/kernel.yaml, Gated

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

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
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    /// docs/spec/fields/sealed.yaml, Looked
    Unasked(u64),
    Asked,
    Mapped,
    Refused,
    /// docs/spec/fields/sealed.yaml, Looked
    Exceeded,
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
    Unread { provider: u32 },
    /// docs/spec/runtime/kernel.yaml, Gated
    Named(Subject),
}

/// docs/spec/runtime/kernel.yaml, Gated, Awaited
struct Ticket {
    call: CallId,
    request: CallRequest,
    arrival: Arrival,
    /// docs/spec/runtime/kernel.yaml, Awaited, Loaded
    waiter: Option<Parked>,
    account: Option<Account>,
}

impl Ticket {
    /// docs/engineering/size.yaml, Generics
    const fn arrival(&self) -> Arrival {
        self.arrival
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

    fn withdraw(&mut self, call: CallId) {
        let Some(place) = self.places.get(&call) else {
            return;
        };
        if self
            .by_provider
            .get(place)
            .is_some_and(|waiting| waiting.request.kind == CallKind::Mutation)
        {
            return;
        }
        self.remove(call);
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

    fn account_mut(&mut self, call: CallId) -> Option<&mut Option<Account>> {
        Some(&mut self.by_provider.get_mut(self.places.get(&call)?)?.account)
    }

    fn on(&self, provider: u32) -> Vec<CallId> {
        self.places
            .iter()
            .filter(|(_, (of, _))| *of == provider)
            .map(|(call, _)| *call)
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

    fn withdraw(&mut self, call: CallId) {
        if self
            .places
            .get(&call)
            .and_then(|arrival| self.by_arrival.get(arrival))
            .is_some_and(|ready| ready.request.kind != CallKind::Mutation)
        {
            self.remove(call);
        }
    }

    fn take(&mut self, provider: u32) -> Vec<Ready> {
        let arrivals: Vec<Arrival> = self
            .by_provider
            .range((provider, (Origin::Relaunched, 0))..)
            .take_while(|(of, _)| *of == provider)
            .map(|(_, arrival)| *arrival)
            .collect();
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
}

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
    /// docs/spec/runtime/kernel.yaml, Gated
    moves: u32,
    /// docs/spec/runtime/kernel.yaml, Gated
    changes: u32,
    gates: BTreeMap<u32, Gate>,
    /// docs/spec/runtime/kernel.yaml, Gated
    blocked: Blocked,
    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    unbound: Vec<Ticket>,
    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    renamed: Vec<CallId>,
    ready: Readied,
    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/disclosure.yaml, Behind
    loading: VecDeque<Ticket>,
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
    unordered: u64,
}

impl Calls {
    pub(crate) fn new(stands: Tenure) -> Self {
        Self {
            stands,
            moves: 0,
            changes: 0,
            gates: BTreeMap::new(),
            blocked: Blocked::default(),
            unbound: Vec::new(),
            renamed: Vec::new(),
            ready: Readied::default(),
            loading: VecDeque::new(),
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
            unordered: 0,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn take(
        &mut self,
        input: CoreInput,
        account: Option<Account>,
        refused: Option<&CoreAnswer>,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        if let CoreInput::Call { call, request } = &input
            && request.kind == CallKind::Mutation
        {
            self.untaken.insert(CallId::Made(*call));
        }
        match input {
            CoreInput::Call { call, request } => match refused {
                None => {
                    let arrival = self.made();
                    self.arrive(
                        Ticket {
                            call: CallId::Made(call),
                            request,
                            arrival,
                            waiter: None,
                            account,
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
                self.blocked.withdraw(call);
                self.ready.withdraw(call);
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
                .chain(self.unbound.drain(..))
                .chain(self.loading.drain(..))
                .chain(std::mem::take(&mut self.deferred).into_values())
            {
                outbox.settle((store, &mut *broken), waiting.call, refused.clone());
                waiters.extend(waiting.waiter);
            }
        }
        let landed = std::mem::take(&mut self.landed);
        let arrived = if landed && !self.loading.is_empty() {
            self.unload();
            let arrived = self.ready.drain();
            for waiting in std::mem::take(&mut self.loading) {
                self.arrive(waiting, (store, &mut *broken), outbox);
            }
            arrived
        } else {
            Vec::new()
        };
        let mut ready = self.ready.drain();
        #[cfg(feature = "counters")]
        {
            self.unordered += unordered(&ready) + unordered(&arrived);
        }
        ready.extend(arrived);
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
            .drain(..)
            .chain(self.blocked.drain())
            .chain(self.unbound.drain(..))
            .chain(self.ready.drain().into_iter().map(|ready| Ticket {
                call: ready.call,
                request: ready.request,
                arrival: ready.arrival,
                waiter: ready.waiter,
                account: ready.account,
            }))
            .collect();
        calls.sort_unstable_by_key(Ticket::arrival);
        let mut deferred: Vec<Ticket> = std::mem::take(&mut self.deferred).into_values().collect();
        deferred.sort_unstable_by_key(Ticket::arrival);
        let mut waiters = Vec::new();
        Carried {
            calls: calls
                .into_iter()
                .map(|waiting| {
                    waiters.extend(waiting.waiter);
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
        waiter: Option<Parked>,
        account: Option<Account>,
    ) {
        self.loading.push_back(Ticket {
            call,
            request,
            arrival,
            waiter,
            account,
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
        account: Option<Account>,
    ) {
        self.deferred.insert(
            call,
            Ticket {
                call,
                request,
                arrival,
                waiter: None,
                account,
            },
        );
        self.wait(call, Wait::Deployment);
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/sync/reset.md, Carried
    pub(crate) fn carried(&mut self, call: CallId, request: CallRequest, account: Option<Account>) {
        let arrival = self.made();
        self.defer(call, request, arrival, account);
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
        let mut recalled: Vec<Ticket> = calls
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
        recalled.sort_unstable_by_key(Ticket::arrival);
        let back: BTreeSet<CallId> = recalled.iter().map(|waiting| waiting.call).collect();
        self.waited
            .retain(|(call, wait)| *wait != Wait::Deployment || !back.contains(call));
        for waiting in &recalled {
            self.wait(waiting.call, Wait::Loaded);
        }
        let mut loading = VecDeque::from(recalled);
        loading.append(&mut self.loading);
        self.loading = loading;
        self.landed = true;
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn parks(&mut self, loading: &Unready) -> Parks {
        let rows = match loading {
            Unready::Unlanded => return Parks::Parked,
            Unready::Unheld => return Parks::Refused,
            Unready::Unmapped(rows) => rows,
        };
        let looks = rows.iter().filter_map(|row| self.looked.get(row));
        if looks.clone().any(|look| *look == Look::Exceeded) {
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
            if again {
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
        for row in rows {
            self.looked.insert(row, Look::Exceeded);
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
    pub(crate) fn reload(&mut self, calls: Vec<(CallId, CallRequest)>) {
        if calls.is_empty() {
            return;
        }
        let mut loading = VecDeque::with_capacity(calls.len() + self.loading.len());
        for (call, request) in calls {
            self.relaunched += 1;
            loading.push_back(Ticket {
                call,
                request,
                arrival: (Origin::Relaunched, self.relaunched),
                waiter: None,
                account: None,
            });
        }
        loading.append(&mut self.loading);
        self.loading = loading;
        self.landed = true;
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn regate(
        &mut self,
        calls: Vec<Bound>,
        live: &[(u32, Subject)],
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        for (call, mut request, account) in calls {
            self.relaunched += 1;
            let arrival = (Origin::Relaunched, self.relaunched);
            let account = if let Some(account) = account {
                account
            } else {
                let Some(parted) = self.stands.identity.as_ref().and_then(Subject::decode) else {
                    outbox.settle((store, &mut *broken), call, signed_out());
                    continue;
                };
                self.renamed.push(call);
                Account::Named(parted)
            };
            let named = match &account {
                Account::Named(subject) => Some(subject.clone()),
                Account::Unread { .. } => None,
            };
            if named.is_some() {
                request.stand = Stand::Any;
            }
            let waiting = Ticket {
                call,
                request,
                arrival,
                account: Some(account),
                waiter: None,
            };
            match named {
                Some(subject) => {
                    self.rebind(waiting, &subject, live, (store, &mut *broken), outbox);
                }
                None => self.arrive(waiting, (store, &mut *broken), outbox),
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn renamed(&mut self) -> Vec<CallId> {
        std::mem::take(&mut self.renamed)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn named(
        &mut self,
        provider: u32,
        named: Option<&Subject>,
        live: &[(u32, Subject)],
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        if let Some(subject) = named {
            for waiting in self
                .blocked
                .by_provider
                .values_mut()
                .chain(self.loading.iter_mut())
            {
                if matches!(waiting.account, Some(Account::Unread { provider: of }) if of == provider)
                {
                    waiting.account = Some(Account::Named(subject.clone()));
                    self.renamed.push(waiting.call);
                }
            }
            let gates = &self.gates;
            for waiting in &mut self.loading {
                if matches!(&waiting.account, Some(Account::Named(of)) if of == subject)
                    && crate::provider_of(&waiting.request.stand)
                        .is_some_and(|of| !gates.contains_key(&of))
                {
                    waiting.request.stand = Stand::Provider { provider };
                }
            }
        }
        for call in self.blocked.on(provider) {
            if let Some(Account::Named(subject)) = self.blocked.account(call)
                && Some(subject) != named
            {
                let subject = subject.clone();
                if named.is_none() {
                    self.left(
                        call,
                        provider,
                        &subject,
                        live,
                        (store, &mut *broken),
                        outbox,
                    );
                } else if let Some(waiting) = self.blocked.remove(call) {
                    self.rebind(waiting, &subject, live, (store, &mut *broken), outbox);
                }
            }
        }
        match named {
            Some(subject) => self.bind(provider, &|of| of == subject, (store, broken), outbox),
            None => self.signed_off(provider, live, (store, broken), outbox),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn signed_off(
        &mut self,
        provider: u32,
        live: &[(u32, Subject)],
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let naming = naming(live, provider);
        let mut ended = Vec::new();
        for mut waiting in std::mem::take(&mut self.loading) {
            if crate::provider_of(&waiting.request.stand) == Some(provider)
                && let Some(Account::Named(subject)) = &waiting.account
            {
                let Some(other) = naming.get(subject) else {
                    ended.push(waiting.call);
                    continue;
                };
                waiting.request.stand = Stand::Provider { provider: *other };
            }
            self.loading.push_back(waiting);
        }
        for call in ended {
            outbox.settle((store, &mut *broken), call, signed_out());
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn end_unread(
        &mut self,
        provider: u32,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let unread = |waiting: &Ticket| matches!(waiting.account, Some(Account::Unread { provider: of }) if of == provider);
        let mut ended = self.blocked.take_if(provider, &unread);
        let (loading, kept): (VecDeque<Ticket>, VecDeque<Ticket>) =
            std::mem::take(&mut self.loading)
                .into_iter()
                .partition(|waiting| unread(waiting));
        self.loading = kept;
        ended.extend(loading);
        for waiting in ended {
            outbox.settle((store, &mut *broken), waiting.call, signed_out());
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn bind(
        &mut self,
        provider: u32,
        names: &dyn Fn(&Subject) -> bool,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let (bound, unbound): (Vec<Ticket>, Vec<Ticket>) = std::mem::take(&mut self.unbound)
            .into_iter()
            .partition(|waiting| matches!(&waiting.account, Some(Account::Named(of)) if names(of)));
        self.unbound = unbound;
        for mut waiting in bound {
            waiting.request.stand = Stand::Provider { provider };
            self.arrive(waiting, (store, &mut *broken), outbox);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn replaced(
        &mut self,
        provider: u32,
        cleared: bool,
        live: &[(u32, Subject)],
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        if cleared {
            self.end_unread(provider, (store, &mut *broken), outbox);
            self.signed_off(provider, live, (store, &mut *broken), outbox);
        } else {
            for waiting in self.loading.iter_mut().filter(|waiting| {
                crate::provider_of(&waiting.request.stand) == Some(provider)
                    && matches!(waiting.account, Some(Account::Named(_)))
            }) {
                waiting.account = Some(Account::Unread { provider });
                self.renamed.push(waiting.call);
            }
        }
        for call in self.blocked.on(provider) {
            if !cleared {
                if let Some(account @ Some(Account::Named(_))) = self.blocked.account_mut(call) {
                    *account = Some(Account::Unread { provider });
                    self.renamed.push(call);
                }
                continue;
            }
            if let Some(Account::Named(subject)) = self.blocked.account(call) {
                let subject = subject.clone();
                self.left(
                    call,
                    provider,
                    &subject,
                    live,
                    (store, &mut *broken),
                    outbox,
                );
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn left(
        &mut self,
        call: CallId,
        provider: u32,
        subject: &Subject,
        live: &[(u32, Subject)],
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let Some(waiting) = self.blocked.remove(call) else {
            return;
        };
        if live
            .iter()
            .any(|(other, named)| *other != provider && named == subject)
        {
            self.rebind(waiting, subject, live, (store, broken), outbox);
        } else {
            outbox.settle((store, broken), waiting.call, signed_out());
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn rebind(
        &mut self,
        waiting: Ticket,
        subject: &Subject,
        live: &[(u32, Subject)],
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let to = live
            .iter()
            .find(|(other, named)| {
                named == subject && Some(*other) != crate::provider_of(&waiting.request.stand)
            })
            .map(|(other, _)| *other);
        self.rehome(waiting, to, (store, broken), outbox);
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
            None => self.unbound.push(waiting),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn gates(&self, stand: &Stand) -> bool {
        matches!(self.verdict(stand), Verdict::Wait(_))
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn gated(
        &self,
    ) -> impl Iterator<Item = (CallId, &CallRequest, Option<(String, String)>)> {
        let ready = self
            .ready
            .iter()
            .filter(|ready| ready.account.is_some())
            .map(|ready| (ready.call, &ready.request, ready.account.as_ref()));
        self.blocked
            .by_provider
            .values()
            .chain(&self.unbound)
            .chain(
                self.loading
                    .iter()
                    .filter(|waiting| waiting.account.is_some()),
            )
            .map(|waiting| (waiting.call, &waiting.request, waiting.account.as_ref()))
            .chain(ready)
            .filter(|(_, request, _)| request.kind == CallKind::Mutation)
            .map(|(call, request, account)| {
                let account = match account {
                    Some(Account::Named(subject)) => Some(subject.record()),
                    Some(Account::Unread { .. }) | None => None,
                };
                (call, request, account)
            })
    }

    /// docs/spec/storage/outbox.md, Parked
    pub(crate) fn unblock(&mut self, call: CallId) {
        self.blocked.remove(call);
        self.unbound.retain(|waiting| waiting.call != call);
        self.loading.retain(|waiting| waiting.call != call);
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
        self.stands = stands;
        if moved || named {
            for waiting in self.unready(None) {
                self.arrive(waiting, (store, &mut *broken), outbox);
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
        ended
            .into_iter()
            .map(|ready| Ticket {
                call: ready.call,
                request: ready.request,
                arrival: ready.arrival,
                waiter: ready.waiter,
                account: ready.account,
            })
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn gate(
        &mut self,
        provider: u32,
        gate: Gate,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        self.gates.insert(provider, gate);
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
            && let Some(identity) = self.stands.identity.clone()
        {
            self.bind(provider, &|of| of.names(&identity), (store, broken), outbox);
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
        self.end_unread(provider, (store, &mut *broken), outbox);
        let naming = naming(live, provider);
        for waiting in &mut self.loading {
            if crate::provider_of(&waiting.request.stand) == Some(provider)
                && let Some(Account::Named(subject)) = &waiting.account
                && let Some(other) = naming.get(subject)
            {
                waiting.request.stand = Stand::Provider { provider: *other };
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
                Some(Account::Unread { .. }) => {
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
    pub(crate) const fn visits(&self) -> u64 {
        self.visits
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn recalls(&self) -> u64 {
        self.recalls
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn ungranted(&self) -> u64 {
        self.ungranted
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn unordered(&self) -> u64 {
        self.unordered
    }

    #[cfg(feature = "counters")]
    fn visit(&mut self) {
        self.visits += 1;
    }

    fn arrive(
        &mut self,
        mut waiting: Ticket,
        (store, broken): (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        #[cfg(feature = "counters")]
        self.visit();
        match self.verdict(&waiting.request.stand) {
            Verdict::Serve if self.misbound(waiting.account.as_ref()) => {
                self.unbound.push(waiting);
            }
            Verdict::Serve => {
                let identity = self.identity();
                // docs/spec/runtime/kernel.yaml, Gated
                let made = waiting.request.kind == CallKind::Mutation
                    && crate::provider_of(&waiting.request.stand).is_some();
                let account = waiting.account.or_else(|| {
                    identity
                        .as_ref()
                        .filter(|_| made)
                        .and_then(Subject::decode)
                        .map(Account::Named)
                });
                self.ready.push(Ready {
                    call: waiting.call,
                    request: waiting.request,
                    identity,
                    partition: self.stands.key.clone(),
                    arrival: waiting.arrival,
                    waiter: waiting.waiter,
                    account,
                });
            }
            Verdict::Wait(provider) => {
                let call = waiting.call;
                self.blocked.push(provider, waiting);
                self.wait(call, Wait::Provider);
            }
            // docs/spec/runtime/kernel.yaml, Gated
            Verdict::Left if matches!(waiting.account, Some(Account::Named(_))) => {
                self.unbound.push(waiting);
            }
            Verdict::Left => outbox.settle((store, &mut *broken), waiting.call, CoreAnswer::Left),
            // docs/spec/runtime/kernel.yaml, Admitted
            Verdict::Offline => match crate::provider_of(&waiting.request.stand) {
                Some(provider) if outbox.waited(waiting.call).is_some() => {
                    let call = waiting.call;
                    if waiting.account.is_none() {
                        waiting.account = self
                            .stands
                            .identity
                            .as_ref()
                            .and_then(Subject::decode)
                            .map(Account::Named);
                    }
                    self.blocked.push(provider, waiting);
                    self.wait(call, Wait::Provider);
                }
                _ => outbox.settle((store, &mut *broken), waiting.call, offline()),
            },
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged, Loaded; docs/spec/runtime/calls.yaml, Took
#[cfg(feature = "counters")]
pub struct Untaken {
    calls: Calls,
    count: u32,
}

#[cfg(feature = "counters")]
impl Untaken {
    #[must_use]
    pub fn new(count: u32) -> Self {
        Self {
            calls: Calls::new(Tenure {
                key: String::new(),
                identity: None,
            }),
            count,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged, Loaded; docs/spec/runtime/calls.yaml, Took
    pub fn took(&mut self) -> u64 {
        for made in 1..=self.count {
            let call = CallId::Made(made);
            self.calls.untaken.insert(call);
            self.calls.load(
                call,
                Self::request(),
                (Origin::Made, u64::from(made)),
                None,
                None,
            );
            self.calls.took(&[]);
        }
        self.calls.visits
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    pub fn reloaded(&mut self) -> bool {
        for made in 1..=self.count {
            let arrival = self.calls.made();
            self.calls
                .load(CallId::Made(made), Self::request(), arrival, None, None);
        }
        self.calls
            .reload(vec![(CallId::Relaunched(1), Self::request())]);
        let carried = self.calls.carry();
        matches!(carried.calls.first(), Some((CallId::Relaunched(_), ..)))
    }

    fn request() -> CallRequest {
        CallRequest {
            kind: CallKind::Mutation,
            name: "notes:create".to_owned(),
            args: Vec::new(),
            stand: Stand::Any,
            internal: false,
            replay: None,
            job: None,
            landed: None,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged, Gated
#[cfg(feature = "counters")]
fn unordered(ready: &[Ready]) -> u64 {
    let behind = ready
        .windows(2)
        .filter(|pair| matches!(pair, [first, second] if second.arrival < first.arrival));
    u64::try_from(behind.count()).unwrap_or(u64::MAX)
}

/// docs/spec/runtime/kernel.yaml, Gated
fn naming(live: &[(u32, Subject)], but: u32) -> HashMap<&Subject, u32> {
    let mut naming = HashMap::new();
    for (other, named) in live.iter().filter(|(other, _)| *other != but) {
        naming.entry(named).or_insert(*other);
    }
    naming
}

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/errors/codes.yaml, Rejected
#[cold]
#[optimize(size)]
#[inline(never)]
fn signed_out() -> CoreAnswer {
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
