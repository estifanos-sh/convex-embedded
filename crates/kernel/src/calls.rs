//! docs/spec/runtime/kernel.yaml, Gated

mod call;
mod door;
mod step;
mod waits;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use storage::EmbeddedStore;
use value::Value;

pub(crate) use call::{Met, Until};

use call::{Call, Does, Facts, Next, Stage};
use door::{Door, Verdict, hold, start, verdict};
use step::{Event, step};
use waits::{Key, Waits};

use crate::broken::Broken;
use crate::handlers::{Parked, Unready};
use crate::identity::Subject;
use crate::land::Tail;
use crate::outbox::Outbox;
use crate::sealer::Sealer;

/// docs/spec/runtime/kernel.yaml, Gated
pub(crate) struct Tenure {
    pub(crate) key: String,
    pub(crate) identity: Option<Value>,
}

impl Tenure {
    pub(crate) fn subject(&self) -> Option<Subject> {
        Subject::decode(self.identity.as_ref()?)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn stands_as(&self, subject: &Subject) -> bool {
        self.identity
            .as_ref()
            .is_some_and(|identity| subject.names(identity))
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn standing_as(&self, stand: &Stand) -> Option<Account> {
        crate::provider_of(stand)?;
        self.subject().map(Account::Named)
    }

    /// docs/spec/mutations/revisions.yaml, Called
    fn holder(&self) -> Option<((String, String), String)> {
        Some((self.subject()?.record(), self.key.clone()))
    }
}

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
    Awaited,
    Admitted,
    Offline,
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

/// docs/spec/fields/disclosure.yaml, Behind; docs/spec/sync/keys.yaml, Approved
fn approval(request: &CallRequest) -> bool {
    request.name == "_embedded/keys:unlock"
        && matches!(
            value::Value::decode(&request.args),
            Ok(value::Value::Object(args)) if matches!(
                args.get("value"),
                Some(value::Value::String(text)) if seal::Request::decode(text).is_some()
            )
        )
}

/// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Looked
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Parks {
    Parked,
    Refused,
    Exceeded,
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

/// docs/spec/runtime/kernel.yaml, Loaded, Gauged
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocker {
    Turn,
    Slot,
    Rows,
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
            Unready::Unmapped(_) | Unready::Dormant { .. } => Self::Rows,
        }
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

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
pub(crate) type Laid<'a> = (CallId, &'a CallRequest, Option<&'a Account>);

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/sync/reset.md, Carried
pub(crate) type Bound = (CallId, CallRequest, Option<Account>);

pub(crate) struct Calls {
    /// docs/spec/runtime/kernel.yaml, Recorded
    pub(crate) landings: VecDeque<Tail>,
    stands: Tenure,
    /// docs/spec/mutations/revisions.yaml, Called
    held: Arc<storage::Held>,
    /// docs/spec/runtime/kernel.yaml, Gated
    moves: u32,
    /// docs/spec/runtime/kernel.yaml, Gated
    changes: u32,
    gates: BTreeMap<u32, Gate>,
    /// docs/spec/runtime/kernel.yaml, Gated, Loaded
    table: BTreeMap<CallId, Call>,
    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Carried
    aside: BTreeMap<CallId, Call>,
    /// docs/spec/runtime/kernel.yaml, Gated, Loaded
    waits: Waits,
    /// docs/spec/queries/watches.yaml, Taken
    owed: BTreeSet<CallId>,
    /// docs/spec/runtime/calls.yaml, Took
    stood: BTreeSet<CallId>,
    /// docs/spec/fields/sealed.yaml, Relaid
    renamed: BTreeSet<CallId>,
    /// docs/spec/runtime/kernel.yaml, Loaded
    landed: bool,
    /// docs/spec/fields/sealed.yaml, Looked
    looked: BTreeMap<(String, String), Look>,
    /// docs/spec/fields/sealed.yaml, Looked
    asks: u64,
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
}

impl Calls {
    pub(crate) fn new(stands: Tenure) -> Self {
        Self {
            landings: VecDeque::new(),
            held: Arc::new(stands.holder().into_iter().collect()),
            stands,
            moves: 0,
            changes: 0,
            gates: BTreeMap::new(),
            table: BTreeMap::new(),
            aside: BTreeMap::new(),
            waits: Waits::default(),
            owed: BTreeSet::new(),
            stood: BTreeSet::new(),
            renamed: BTreeSet::new(),
            landed: false,
            looked: BTreeMap::new(),
            asks: 0,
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
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn take(
        &mut self,
        input: CoreInput,
        (account, replicated): (Option<Account>, bool),
        refused: Option<&CoreAnswer>,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        outbox: &mut Outbox,
    ) {
        match input {
            CoreInput::Call { call, request } => match refused {
                None => {
                    let taken = Call {
                        stage: start(account.as_ref()),
                        request,
                        arrival: self.made(),
                        by: None,
                        subject: account,
                        replicated,
                    };
                    self.apply(
                        CallId::Made(call),
                        taken,
                        Event::Judge,
                        &HashMap::new(),
                        outbox,
                    );
                }
                // docs/spec/sync/sealer.yaml, Withheld
                Some(answered) => {
                    outbox.settle(
                        (store, &mut *broken, sealer),
                        CallId::Made(call),
                        answered.clone(),
                    );
                }
            },
            CoreInput::Abandon { call } => {
                let call = CallId::Made(call);
                if self.withdraw(call) {
                    outbox.forget(call);
                }
            }
            _ => {}
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated, Awaited, Reopened
    pub(crate) fn serve(
        &mut self,
        refused: Option<&CoreAnswer>,
        _: (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) -> Vec<Parked> {
        let mut waiters: Vec<Parked> = self
            .aside
            .values_mut()
            .filter_map(|call| call.by.take().map(|by| *by))
            .collect();
        if let Some(refused) = refused {
            for (_, call) in self.arrivals(|stage| !matches!(stage, Stage::Waits(Until::Turn))) {
                outbox.settle_refused(call, refused.clone());
                waiters.extend(self.lift(call).and_then(|call| call.by).map(|by| *by));
            }
        }
        if std::mem::take(&mut self.landed) && self.loading() {
            self.deliver(Door::Moved, &HashMap::new(), outbox);
        }
        waiters
    }

    /// docs/spec/runtime/kernel.yaml, Gated, Dispatched
    pub(crate) fn ready(&mut self) -> Option<Ready> {
        let (_, id) = self.waits.under(&Key::Turn).next()?;
        let call = self.lift(id)?;
        #[cfg(feature = "counters")]
        {
            self.ungranted += u64::from(
                !self.serves(&call.request.stand) || self.misbound(call.subject.as_ref()),
            );
        }
        Some(Ready {
            call: id,
            identity: self.identity(),
            partition: self.stands.key.clone(),
            request: call.request,
            arrival: call.arrival,
            waiter: call.by.map(|by| *by),
            account: call.subject,
            replicated: call.replicated,
        })
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Carried
    pub(crate) fn set_all_aside(&mut self) {
        let table = &self.table;
        // docs/spec/runtime/calls.yaml, Took
        self.stood.retain(|id| {
            table
                .get(id)
                .is_none_or(|call| matches!(call.stage, Stage::Goes))
        });
        self.aside.append(&mut self.table);
        self.waits = Waits::default();
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Carried
    pub(crate) fn set_aside(&mut self, call: CallId, request: CallRequest) {
        let made = Call {
            request,
            arrival: self.made(),
            by: None,
            subject: None,
            replicated: false,
            stage: Stage::Waits(Until::Turn),
        };
        self.aside.insert(call, made);
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Carried
    fn take_aside(&mut self) -> Vec<(CallId, Call)> {
        let mut aside: Vec<_> = std::mem::take(&mut self.aside).into_iter().collect();
        aside.sort_unstable_by_key(|(_, call)| call.arrival);
        aside
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Corrupt
    pub(crate) fn drop_aside(&mut self) -> impl Iterator<Item = CallId> + use<> {
        self.take_aside().into_iter().map(|(id, _)| id)
    }

    /// docs/spec/runtime/kernel.yaml, Reopened, Gated; docs/spec/sync/reset.md, Carried
    pub(crate) fn emptied(
        &mut self,
        live: &[(u32, Subject)],
        lent: (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) -> Vec<(CallId, CallRequest)> {
        let (mut bound, mut unread, mut admitted) = (Vec::new(), Vec::new(), Vec::new());
        for (id, call) in self.take_aside() {
            // docs/spec/storage/outbox.md, Crossed
            outbox.cross(id);
            let Call {
                request,
                subject,
                replicated,
                stage,
                ..
            } = call;
            match (stage, id, subject) {
                (Stage::Goes, _, subject) => self.carried(id, request, (subject, replicated)),
                (Stage::Waits(_), _, Some(account)) if request.job.is_none() => {
                    bound.push(((id, request, Some(account)), self.relaunching(), replicated));
                }
                (Stage::Waits(_), CallId::Relaunched(_), None) => {
                    unread.push((id, request, self.relaunching()));
                }
                (Stage::Waits(_), ..) => admitted.push((id, request)),
            }
        }
        self.reload(unread);
        self.regate(bound, live, lent, outbox);
        admitted
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    pub(crate) fn owe(&mut self, call: u32, kind: CallKind) {
        if kind == CallKind::Mutation {
            self.owed.insert(CallId::Made(call));
        }
    }

    /// docs/spec/runtime/calls.yaml, Took; docs/spec/runtime/kernel.yaml, Reopened
    pub(crate) fn follow(&mut self, ended: &mut Self) {
        self.owed.append(&mut ended.owed);
        self.aside.append(&mut ended.aside);
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    pub(crate) fn took(&mut self, settled: &[CallId]) -> u32 {
        let stood = std::mem::take(&mut self.stood);
        #[cfg(feature = "counters")]
        {
            self.visits += u64::try_from(settled.len() + stood.len()).unwrap_or(u64::MAX);
        }
        let took = settled
            .iter()
            .chain(&stood)
            .filter(|call| self.owed.remove(call))
            .count();
        u32::try_from(took).unwrap_or(u32::MAX)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn quiet(&self) -> bool {
        self.table.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn load(
        &mut self,
        call: CallId,
        request: CallRequest,
        arrival: Arrival,
        (until, by): (Until, Option<Parked>),
        (account, replicated): (Option<Account>, bool),
    ) {
        let loaded = Call {
            request,
            arrival,
            by: by.map(Box::new),
            subject: account,
            replicated,
            stage: Stage::Waits(until),
        };
        self.put(call, loaded);
    }

    /// docs/spec/mutations/online.yaml, Woken
    pub(crate) fn dormant(&self) -> Vec<(String, String)> {
        self.loaded()
            .filter_map(|(_, call)| match call.met()? {
                Unready::Dormant { rows, .. } => Some(rows),
                _ => None,
            })
            .flatten()
            .cloned()
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Loaded, Gauged
    #[cfg(feature = "counters")]
    pub(crate) fn waits_on(&self, named: &dyn Fn(CallId) -> bool, slot: bool) -> Option<Blocker> {
        if let Some((_, call)) = self.loaded().find(|(id, _)| named(*id)) {
            let held = match (&call.stage, &call.by) {
                (Stage::Waits(Until::Loaded(Met::Behind)), None) => self.loaded().next()?.1,
                _ => call,
            };
            return Some(match (held.met(), &held.stage) {
                (Some(unready), _) => unready.into(),
                (None, Stage::Waits(Until::Store)) => Blocker::Store,
                (None, _) if slot => Blocker::Slot,
                (None, _) => Blocker::Turn,
            });
        }
        self.table
            .iter()
            .filter(|(id, _)| named(**id))
            .find_map(|(_, call)| match call.stage {
                Stage::Waits(Until::Source | Until::Gate | Until::Account) => {
                    Some(Blocker::Account)
                }
                Stage::Goes => Some(Blocker::Deployment),
                Stage::Waits(_) => None,
            })
    }

    /// docs/spec/fields/disclosure.yaml, Behind
    pub(crate) fn held_behind(&self) -> bool {
        self.loaded().any(|(_, call)| !approval(&call.request))
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn loading(&self) -> bool {
        self.loaded().next().is_some()
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn defer(
        &mut self,
        call: CallId,
        request: CallRequest,
        arrival: Arrival,
        (account, replicated): (Option<Account>, bool),
    ) {
        let deferred = Call {
            request,
            arrival,
            by: None,
            subject: account,
            replicated,
            stage: Stage::Goes,
        };
        self.put(call, deferred);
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
        self.aside.remove(&call);
        if let Some(Stage::Goes) = self.table.get(&call).map(|call| &call.stage) {
            drop(self.lift(call));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn recall(&mut self, calls: &[CallId]) {
        for id in calls {
            #[cfg(feature = "counters")]
            {
                self.recalls += 1;
            }
            let Some(mut call) = self.lift(*id) else {
                continue;
            };
            if matches!(call.stage, Stage::Goes) {
                call.stage = Stage::Waits(Until::Loaded(Met::Behind));
                self.landed = true;
            }
            self.put(*id, call);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn parks(&mut self, loading: &Unready) -> Parks {
        let rows = match loading {
            Unready::Unlanded | Unready::Dormant { .. } => return Parks::Parked,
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
        self.landed |= self.loading();
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn exceeded(&mut self, rows: Vec<(String, String)>) {
        let asked = Arc::new(rows.iter().cloned().collect::<BTreeSet<_>>());
        for row in rows {
            self.looked.insert(row, Look::Exceeded(Arc::clone(&asked)));
        }
        self.landed |= self.loading();
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn unlooked(&mut self, rows: Vec<(String, String)>) {
        self.ask(rows.into_iter(), true);
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn judged(&mut self) {
        self.looked
            .retain(|_, looking| matches!(looking, Look::Unasked(_) | Look::Asked));
        if !self.loading() {
            self.looked.clear();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked, Reconcile
    pub(crate) fn reload(&mut self, calls: Vec<(CallId, CallRequest, Arrival)>) {
        self.landed |= !calls.is_empty();
        for (call, request, arrival) in calls {
            let behind = (Until::Loaded(Met::Behind), None);
            self.load(call, request, arrival, behind, (None, true));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn regate(
        &mut self,
        calls: Vec<(Bound, Arrival, bool)>,
        live: &[(u32, Subject)],
        _: (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let naming = self.naming(live, None);
        for ((id, mut request, account), arrival, replicated) in calls {
            let Some(account) = account else {
                outbox.settle_refused(id, signed_out());
                continue;
            };
            let named = match &account {
                Account::Named(subject) => {
                    request.stand = Stand::Any;
                    Some(naming.get(subject).copied())
                }
                Account::Unread { .. } | Account::Guessed { .. } | Account::Nobody => None,
            };
            if let Some(Some(provider)) = named {
                request.stand = Stand::Provider { provider };
            }
            let call = Call {
                stage: start(Some(&account)),
                request,
                arrival,
                by: None,
                subject: Some(account),
                replicated,
            };
            // docs/spec/runtime/kernel.yaml, Gated
            if let Some(None) = named {
                let facts = self.facts(&naming, outbox.waited(id).is_some());
                let next = hold(Until::Account, call, &facts);
                self.keep(id, next, outbox);
            } else {
                self.apply(id, call, Event::Judge, &naming, outbox);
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
        source: (u32, u32),
        names: Option<&Subject>,
        live: &[(u32, Subject)],
        _: (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let naming = self.naming(live, Some(source.0));
        self.deliver(Door::Read { source, names }, &naming, outbox);
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn end_unread(
        &mut self,
        (provider, nobody): (u32, bool),
        _: (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let door = Door::EndUnread { provider, nobody };
        self.deliver(door, &HashMap::new(), outbox);
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(crate) fn given_up(
        &mut self,
        provider: u32,
        given: Option<&Subject>,
        _: (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let door = Door::GivenUp {
            provider,
            who: given,
        };
        self.deliver(door, &HashMap::new(), outbox);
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
    pub(crate) fn gates(&self, stand: &Stand, made: Option<&Account>) -> bool {
        match verdict(&self.gates, &self.stands, stand) {
            Verdict::Wait => true,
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
        calls
            .iter()
            .filter_map(|id| {
                let call = self.table.get(id)?;
                matches!(call.stage, Stage::Waits(_))
                    .then(|| (*id, &call.request, call.subject.as_ref()))
            })
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn gated(&self) -> impl Iterator<Item = Laid<'_>> {
        self.table
            .iter()
            .filter(|(_, call)| {
                call.request.kind == CallKind::Mutation
                    && match &call.stage {
                        Stage::Waits(Until::Source | Until::Gate) => true,
                        Stage::Waits(_) => call.subject.is_some(),
                        Stage::Goes => false,
                    }
            })
            .map(|(id, call)| (*id, &call.request, call.subject.as_ref()))
    }

    /// docs/spec/storage/outbox.md, Parked
    pub(crate) fn unblock(&mut self, call: CallId) {
        if let Some(Stage::Waits(_)) = self.table.get(&call).map(|call| &call.stage) {
            drop(self.lift(call));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn landed(&mut self) {
        self.landed |= self.loading();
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
        matches!(verdict(&self.gates, &self.stands, stand), Verdict::Serve)
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn refuses(&self, stand: &Stand) -> bool {
        matches!(verdict(&self.gates, &self.stands, stand), Verdict::Offline)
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
        _: (&EmbeddedStore, &mut Broken),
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
        self.deliver(Door::Stood { moved, named }, &HashMap::new(), outbox);
        moved
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn gate(
        &mut self,
        provider: u32,
        gate: Gate,
        _: (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        self.gates.insert(provider, gate);
        self.changes = self.changes.wrapping_add(1);
        self.deliver(Door::Gate(provider, gate), &HashMap::new(), outbox);
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn standing_as(&self, stand: &Stand) -> Option<Account> {
        self.stands.standing_as(stand)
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
        matches!(account, Some(Account::Named(subject)) if !self.stands.stands_as(subject))
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn forget(
        &mut self,
        provider: u32,
        live: &[(u32, Subject)],
        _: (&EmbeddedStore, &mut Broken),
        outbox: &mut Outbox,
    ) {
        let naming = self.naming(live, Some(provider));
        self.gates.remove(&provider);
        self.changes = self.changes.wrapping_add(1);
        self.deliver(Door::Retired(provider), &naming, outbox);
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn ungranted(&self) -> u64 {
        self.ungranted
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn withdraw(&mut self, call: CallId) -> bool {
        let found = self.table.get(&call).or_else(|| self.aside.get(&call));
        let held = found.is_some_and(|call| {
            call.request.kind != CallKind::Mutation && matches!(call.stage, Stage::Waits(_))
        });
        held && (self.lift(call).is_some() || self.aside.remove(&call).is_some())
    }

    fn facts<'a>(&'a self, naming: &'a HashMap<&'a Subject, u32>, laid: bool) -> Facts<'a> {
        Facts {
            stand: &self.stands,
            gates: &self.gates,
            naming,
            laid,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated, Loaded
    fn deliver(&mut self, door: Door<'_>, naming: &HashMap<&Subject, u32>, outbox: &mut Outbox) {
        let woken = self.waits.wake(&door.reach(&self.stands));
        #[cfg(feature = "counters")]
        {
            self.visits += u64::try_from(woken.len()).unwrap_or(u64::MAX);
        }
        for id in woken {
            if let Some(call) = self.lift(id) {
                self.apply(id, call, Event::Door(door), naming, outbox);
            }
        }
    }

    fn apply(
        &mut self,
        id: CallId,
        call: Call,
        event: Event<'_>,
        naming: &HashMap<&Subject, u32>,
        outbox: &mut Outbox,
    ) {
        let facts = self.facts(naming, outbox.waited(id).is_some());
        let next = step(call, event, &facts);
        self.keep(id, next, outbox);
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn keep(&mut self, id: CallId, next: Next, outbox: &mut Outbox) {
        if let Some(call) = next.call {
            match next.does {
                Does::Nothing => {}
                Does::Lay => {
                    self.renamed.insert(id);
                }
                Does::Regate => {
                    if let Some(account) = &call.subject {
                        outbox.bind(id, account);
                    }
                    self.renamed.insert(id);
                }
            }
            self.put(id, call);
        }
        if let Some(answer) = next.told {
            outbox.settle_refused(id, answer);
        }
    }

    /// docs/spec/runtime/calls.yaml, Took
    fn put(&mut self, id: CallId, call: Call) {
        drop(self.lift(id));
        if self.owed.contains(&id) && call.stage.stands() {
            self.stood.insert(id);
        } else {
            self.stood.remove(&id);
        }
        self.waits.file(id, &call);
        self.table.insert(id, call);
    }

    fn lift(&mut self, id: CallId) -> Option<Call> {
        let call = self.table.remove(&id)?;
        self.waits.unfile(id, &call);
        Some(call)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    fn arrivals(&self, of: impl Fn(&Stage) -> bool) -> BTreeSet<(Arrival, CallId)> {
        self.table
            .iter()
            .filter(|(_, call)| of(&call.stage))
            .map(|(id, call)| (call.arrival, *id))
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    fn loaded(&self) -> impl Iterator<Item = (CallId, &Call)> {
        self.waits
            .under(&Key::Loaded)
            .filter_map(|(_, id)| Some((id, self.table.get(&id)?)))
    }
}

impl Call {
    /// docs/spec/runtime/kernel.yaml, Loaded, Awaited
    fn met(&self) -> Option<&Unready> {
        match (&self.by, &self.stage) {
            (Some(parked), _) => Some(&parked.loading),
            (None, Stage::Waits(Until::Loaded(Met::Read(unready)))) => Some(unready),
            (None, _) => None,
        }
    }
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
