//! docs/spec/runtime/kernel.yaml, Released; docs/spec/queries/watches.yaml, Landed

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::quoted::{Recorded, Told};
use binding::{CallRequest, CoreAnswer, CoreEffect, HostFailure, Reported, Stand, Writer};
use storage::EmbeddedStore;
use value::Value;

use crate::acks::Acks;
use crate::broken::Broken;
use crate::calls::{Account, CallId};
use crate::edits;
use crate::fan::{FIRST, Fan, Named};
use crate::sealer::{Sealer, Withheld};
use crate::spans::{Spans, Trace};

/// docs/spec/runtime/kernel.yaml, Released
type Client = u32;

/// docs/spec/runtime/kernel.yaml, Released
type Held = (u64, CallId, CoreAnswer, On);

/// docs/spec/runtime/kernel.yaml, Released
pub(crate) enum On {
    Device(Option<String>),
    Deployment,
}

/// docs/spec/storage/durability.md, Marker
struct Mark {
    op: u32,
    reply: Reply,
    count: u32,
    fence: u64,
}

/// docs/spec/storage/durability.md, Marker
enum Reply {
    Unneeded,
    Owed(String),
    Answered(String),
}

impl Mark {
    fn ask(&self, out: &mut Writer<'static>) {
        if let Reply::Owed(name) | Reply::Answered(name) = &self.reply {
            sized(
                &CoreEffect::Mark {
                    op: self.op,
                    name: name.clone(),
                    count: self.count,
                },
                out,
            );
        }
    }

    const fn ready(&self, fences: u64) -> bool {
        !matches!(self.reply, Reply::Owed(_)) && self.fence <= fences
    }
}

/// docs/spec/storage/durability.md, Marker
type Queued = Box<Writer<'static>>;

/// docs/spec/mutations/online.yaml, Offline
/// docs/spec/mutations/online.yaml, Offline
pub(crate) enum Ended {
    Called(CallId),
    /// docs/spec/storage/outbox.md, Late
    Heard(CallId),
    /// docs/spec/storage/outbox.md, Late
    Answered {
        call: CallId,
        durable: Option<String>,
    },
    Forwarded {
        call: CallId,
        durable: String,
        told: Told,
        reopened: bool,
    },
}

/// docs/spec/mutations/revisions.yaml, Called
#[derive(Clone, Copy, PartialEq, Eq)]
enum Caller {
    Live(Client),
    Gone(Client),
}

impl Caller {
    const fn client(self) -> Client {
        match self {
            Self::Live(client) | Self::Gone(client) => client,
        }
    }
}

enum Tracked {
    /// docs/spec/mutations/online.yaml, Offline
    Called,
    /// docs/spec/storage/outbox.md, Forwarded
    Forwarded(String),
    /// docs/spec/storage/outbox.md, Forwarded, Reconcile
    Reopened(String),
    /// docs/spec/storage/outbox.md, Late
    Answered { reopened: bool },
    /// docs/spec/storage/outbox.md, Parked; docs/spec/fields/sealed.yaml, Laid
    Parked { durable: String, laid: Value },
    /// docs/spec/storage/outbox.md, Parked, Reconcile; docs/spec/fields/sealed.yaml, Laid
    Reparked { durable: String, laid: Value },
}

impl Tracked {
    /// docs/spec/storage/outbox.md, Parked, Forwarded
    fn durable(&self) -> Option<&str> {
        match self {
            Self::Called | Self::Answered { .. } => None,
            Self::Forwarded(durable)
            | Self::Reopened(durable)
            | Self::Parked { durable, .. }
            | Self::Reparked { durable, .. } => Some(durable),
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Released
#[derive(Default)]
pub(crate) struct Call {
    caller: Option<Caller>,
    /// docs/spec/mutations/online.yaml, Offline
    tracked: Option<Tracked>,
    /// docs/spec/storage/outbox.md, Crossed; docs/spec/sync/reset.md, Carried
    witness: storage::Witness,
    /// docs/spec/fields/sealed.yaml, Quoted
    sealed: bool,
    /// docs/spec/mutations/online.yaml, Barrier
    barred: Option<remote::Refusal>,
    /// docs/spec/runtime/kernel.yaml, Found
    first: Option<u32>,
}

/// docs/spec/runtime/kernel.yaml, Released; docs/spec/queries/watches.yaml, Landed
enum Gate {
    Waits(BTreeMap<Option<Client>, Writer<'static>>),
    /// docs/spec/storage/close.md, Drained
    Drained,
}

impl Default for Gate {
    fn default() -> Self {
        Self::Waits(BTreeMap::new())
    }
}

/// docs/spec/storage/end.md, Watches
enum Push {
    Held,
    Lost { call: CallId, answer: CoreAnswer },
}

/// docs/spec/storage/durability.md, Marker
enum Hold {
    Free(Queued),
    Asked {
        asked: Mark,
        held: Queued,
    },
    Behind {
        asked: Mark,
        held: Queued,
        next: Mark,
        after: Queued,
    },
}

impl Default for Hold {
    fn default() -> Self {
        Self::Free(Box::default())
    }
}

/// docs/spec/sync/sealer.yaml, Withheld
#[derive(Clone, Copy)]
enum Wait {
    Run,
    Key,
}

#[derive(Default)]
pub struct Outbox {
    released: Writer<'static>,
    hold: Hold,
    gate: Gate,
    /// docs/spec/runtime/kernel.yaml, Found
    found: BTreeMap<u32, (CallId, CoreAnswer)>,
    /// docs/spec/runtime/kernel.yaml, Released
    stamps: BTreeMap<Client, u64>,
    /// docs/spec/runtime/kernel.yaml, Acked
    pub(crate) acks: Acks,
    /// docs/spec/runtime/kernel.yaml, Released
    stamped: Option<u64>,
    /// docs/spec/runtime/kernel.yaml, Released
    calls: BTreeMap<CallId, Call>,
    /// docs/spec/principles.yaml, Cost, Explicit
    tracking: BTreeSet<CallId>,
    /// docs/spec/runtime/kernel.yaml, Released
    owed: BTreeMap<u32, (u64, Vec<Client>, Wait)>,
    /// docs/spec/runtime/kernel.yaml, Released
    oldest: BTreeMap<u64, usize>,
    /// docs/spec/runtime/kernel.yaml, Released
    owing: BTreeMap<Client, BTreeMap<u64, usize>>,
    /// docs/spec/runtime/kernel.yaml, Released
    held: BTreeMap<Option<Client>, VecDeque<Held>>,
    /// docs/spec/storage/end.md, Watches
    pushes: BTreeMap<String, Push>,
    /// docs/spec/runtime/kernel.yaml, Found
    firsts: BTreeMap<u32, CallId>,
    /// docs/spec/runtime/kernel.yaml, Found
    answered: Vec<u32>,
    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fan: Fan,
    ended: Vec<Ended>,
    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    settled: Vec<CallId>,
    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/kernel.yaml, Released
    settling: BTreeMap<Option<Client>, Vec<CallId>>,
    joined: BTreeMap<CallId, Vec<(u32, CallRequest)>>,
    unjoined: Vec<(u32, CallRequest)>,
    /// docs/spec/sync/status.yaml, Observed
    pub(crate) spans: Spans,
    /// docs/spec/storage/durability.md, Marker
    marker: Option<String>,
    /// docs/spec/storage/durability.md, Marker
    marks: u32,
    /// docs/spec/storage/durability.md, Asked, Marker
    fences: u64,
    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/end.md, Reopen
    given: BTreeMap<String, Given>,
}

/// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/end.md, Reopen;
/// docs/spec/fields/sealed.yaml, Laid
pub(crate) struct Given {
    pub(crate) account: Option<Account>,
    pub(crate) args: Vec<u8>,
    pub(crate) stand: Stand,
}

impl Outbox {
    /// docs/spec/sync/status.yaml, Observed
    pub(crate) fn traced(&mut self) -> Option<Trace<'_>> {
        match &mut self.spans {
            Spans::Off => None,
            Spans::On(traced) => Some(Trace {
                traced,
                out: &mut self.released,
            }),
        }
    }

    fn record(&mut self, call: CallId) -> &mut Call {
        self.calls.entry(call).or_default()
    }

    /// docs/spec/mutations/online.yaml, Offline
    fn tracks(&mut self, call: CallId) -> &mut Option<Tracked> {
        self.tracking.insert(call);
        &mut self.record(call).tracked
    }

    /// docs/spec/runtime/calls.yaml, Call; docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn forget(&mut self, call: CallId) -> Option<Call> {
        self.tracking.remove(&call);
        self.acks.settled(call);
        self.calls.remove(&call)
    }

    /// docs/spec/runtime/kernel.yaml, Released
    fn client(&self, call: CallId) -> Option<Client> {
        Some(self.calls.get(&call)?.caller?.client())
    }

    /// docs/spec/mutations/online.yaml, Offline
    fn tracked(&self, call: CallId) -> Option<&Tracked> {
        self.calls.get(&call)?.tracked.as_ref()
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn call(&mut self, call: CallId, stand: &Stand) {
        let client = match stand {
            Stand::Provider { provider } => *provider,
            Stand::Any => 0,
            Stand::Partition { .. } => return,
        };
        self.record(call).caller = Some(Caller::Live(client));
    }

    /// docs/spec/runtime/kernel.yaml, Released; docs/spec/queries/watches.yaml, Landed
    fn hand(&mut self, effect: &CoreEffect, client: Option<Client>, answers: bool) {
        let settles = match effect {
            CoreEffect::Settle { call, .. } => Some(CallId::Made(*call)),
            _ => None,
        };
        if let Gate::Waits(waiting) = &mut self.gate {
            let waits = match client {
                Some(client) => {
                    answers
                        || waiting.contains_key(&Some(client))
                        || !self.stamps.contains_key(&client)
                }
                None => !waiting.is_empty(),
            };
            if waits {
                self.settling.entry(client).or_default().extend(settles);
                sized(effect, waiting.entry(client).or_default());
                return;
            }
        } else {
            self.settled.extend(settles);
            sized(effect, &mut self.released);
            return;
        }
        if let Some(at) = client.and_then(|client| self.stamps.get(&client).copied()) {
            self.lead(at);
        }
        self.settled.extend(settles);
        sized(effect, &mut self.released);
    }

    /// docs/spec/runtime/kernel.yaml, Released
    fn lead(&mut self, at: u64) {
        if self.stamped != Some(at) {
            self.stamped = Some(at);
            CoreEffect::Landed {
                at: i64::try_from(at).unwrap_or(i64::MAX),
            }
            .encode(&mut self.released);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Released
    fn reached(&self, watch: u32) -> Vec<Client> {
        if watch & FIRST == 0 {
            let mut clients: Vec<Client> = self.fan.clients(watch).collect();
            clients.sort_unstable();
            clients.dedup();
            clients
        } else {
            self.firsts
                .get(&watch)
                .and_then(|call| self.client(*call))
                .into_iter()
                .collect()
        }
    }

    /// docs/spec/runtime/kernel.yaml, Released
    fn least(&self, client: Option<Client>) -> Option<u64> {
        let oldest = match client {
            None => &self.oldest,
            Some(client) => self.owing.get(&client)?,
        };
        oldest.keys().next().copied()
    }

    /// docs/spec/runtime/kernel.yaml, Released, Broken; docs/spec/queries/watches.yaml, Landed
    pub(crate) fn flush(&mut self, step: &storage::Step<'_>) -> Result<(), storage::StorageError> {
        let Gate::Waits(waiting) = &self.gate else {
            return Ok(());
        };
        if waiting.is_empty() {
            return Ok(());
        }
        let landed = step.fields().landed()?;
        let leaving: Vec<Client> = waiting
            .keys()
            .filter_map(|client| *client)
            .filter(|client| !self.owing.contains_key(client))
            .collect();
        for client in leaving {
            self.stamps.insert(client, landed);
            self.acks.handed(client, landed);
            self.leave(Some(client), Some(landed));
        }
        if let Gate::Waits(waiting) = &self.gate
            && waiting.keys().all(Option::is_none)
        {
            self.leave(None, None);
        }
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Released
    fn leave(&mut self, client: Option<Client>, landed: Option<u64>) {
        let Gate::Waits(waiting) = &mut self.gate else {
            return;
        };
        if let Some(waiting) = waiting.remove(&client) {
            self.drain(client, waiting, landed);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Released
    fn drain(&mut self, client: Option<Client>, waiting: Writer<'static>, landed: Option<u64>) {
        if let Some(landed) = landed {
            self.lead(landed);
        }
        let waited = waiting.finish();
        self.released.reserve(waited.len());
        self.released.raw(&waited);
        if let Some(settled) = self.settling.remove(&client) {
            self.settled.extend(settled);
        }
        self.deliver_found(client);
    }

    /// docs/spec/runtime/kernel.yaml, Found, Released
    fn deliver_found(&mut self, client: Option<Client>) {
        let found: Vec<u32> = self
            .found
            .iter()
            .filter(|(_, (call, _))| self.client(*call) == client)
            .map(|(watch, _)| *watch)
            .collect();
        for watch in found {
            if let Some((call, answer)) = self.found.remove(&watch) {
                self.firsts.remove(&watch);
                self.answered.push(watch);
                self.delivered(call, answer);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Released; docs/spec/sync/sealer.yaml, Withheld
    pub(crate) fn settle_refused(&mut self, call: CallId, answer: CoreAnswer) {
        let answer = self.unkept(call, answer);
        self.delivered(call, answer);
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn settle(
        &mut self,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        call: CallId,
        answer: CoreAnswer,
    ) {
        let answer = self.unkept(call, answer);
        let Some(Withheld::Settle { answer, .. }) =
            sealer.deliver((store, &mut *broken), Withheld::Settle { call, answer })
        else {
            return;
        };
        self.delivered(call, answer);
    }

    /// docs/spec/errors/codes.yaml, Store
    fn unkept(&self, call: CallId, answer: CoreAnswer) -> CoreAnswer {
        let ended = matches!(&answer, CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }
            if failure.code.as_deref() == Some("EMBEDDED_STORE_ENDED"));
        match self.tracked(call) {
            Some(Tracked::Forwarded(_) | Tracked::Reopened(_)) if ended => {
                crate::hosted::indeterminate()
            }
            Some(Tracked::Parked { .. } | Tracked::Reparked { .. }) if ended => {
                crate::failed(&crate::indeterminate().into())
            }
            _ => answer,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Released
    #[cfg(feature = "counters")]
    pub(crate) fn held_calls(&self) -> impl Iterator<Item = CallId> {
        self.held.values().flatten().map(|(_, call, ..)| *call)
    }

    /// docs/spec/runtime/kernel.yaml, Released, Stored
    pub(crate) fn stored(&mut self, call: u32, answer: CoreAnswer) {
        if let Some(mut trace) = self.traced() {
            trace.settled(CallId::Made(call), Recorded::of(&answer, false));
        }
        self.settled.push(CallId::Made(call));
        sized(&CoreEffect::Settle { call, answer }, &mut self.released);
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn delivered(&mut self, call: CallId, answer: CoreAnswer) {
        self.tracking.remove(&call);
        // docs/spec/fields/sealed.yaml, Quoted
        let (tracked, sealed, barred) =
            (self.calls.get_mut(&call)).map_or((None, false, None), |record| {
                record.witness = storage::Witness::Uncrossed;
                let sealed = std::mem::take(&mut record.sealed);
                (record.tracked.take(), sealed, record.barred.take())
            });
        let told = match barred {
            Some(barred) => Told::barred(answer, sealed, barred),
            None => Told::of(answer, sealed),
        };
        let reopened = matches!(
            tracked,
            Some(
                Tracked::Reopened(_)
                    | Tracked::Answered { reopened: true }
                    | Tracked::Reparked { .. }
            )
        );
        if let Some(tracked) = tracked {
            let durable = match tracked {
                Tracked::Called => None,
                // docs/spec/storage/outbox.md, Late
                Tracked::Answered { .. } => {
                    self.ended.push(Ended::Heard(call));
                    return self.forwarded(call, told, reopened);
                }
                Tracked::Forwarded(durable) | Tracked::Reopened(durable) => Some(durable),
                // docs/spec/storage/outbox.md, Parked
                Tracked::Parked { durable, .. } | Tracked::Reparked { durable, .. } => {
                    told.recorded().is_some().then_some(durable)
                }
            };
            // docs/spec/mutations/online.yaml, Offline
            if let Some(durable) = durable {
                return self.ended.push(Ended::Forwarded {
                    call,
                    durable,
                    told,
                    reopened,
                });
            }
            self.ended.push(Ended::Called(call));
        }
        self.forwarded(call, told, reopened);
    }

    /// docs/spec/runtime/kernel.yaml, Released; docs/spec/mutations/online.yaml, Offline
    pub(crate) fn forwarded(&mut self, call: CallId, told: Told, reopened: bool) {
        if let Some(joined) = self.joined.remove(&call) {
            if told.left() {
                self.unjoined.extend(joined);
            } else {
                for (replay, _) in joined {
                    self.reply(CallId::Made(replay), told.heard());
                }
            }
        }
        if let Some(mut trace) = self.traced() {
            trace.settled(call, told.recorded().cloned());
        }
        // docs/spec/mutations/online.yaml, Offline
        if reopened {
            self.forget(call);
            return self.reopened(told.recorded().cloned());
        }
        self.reply(call, told.caller());
    }

    /// docs/spec/runtime/kernel.yaml, Released; docs/spec/storage/outbox.md, Parked
    fn reply(&mut self, call: CallId, answer: CoreAnswer) {
        let client = self
            .forget(call)
            .and_then(|record| record.caller)
            .map(Caller::client);
        if let CallId::Made(made) = call {
            self.hand(&CoreEffect::Settle { call: made, answer }, client, false);
        }
    }

    /// docs/spec/storage/outbox.md, Reconcile
    pub(crate) fn reopened(&mut self, recorded: Option<Recorded>) {
        if let Some(recorded) = recorded {
            CoreEffect::Trace {
                span: "store.reopen".to_owned(),
                failure: recorded.failure(),
            }
            .encode(&mut self.released);
        }
    }

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    pub(crate) fn settled(&mut self) -> Vec<CallId> {
        std::mem::take(&mut self.settled)
    }

    pub(crate) fn join(&mut self, original: CallId, call: u32, request: CallRequest) {
        self.joined
            .entry(original)
            .or_default()
            .push((call, request));
    }

    pub(crate) fn unjoined(&mut self) -> Vec<(u32, CallRequest)> {
        std::mem::take(&mut self.unjoined)
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn track(&mut self, call: CallId) {
        self.tracks(call).get_or_insert(Tracked::Called);
    }

    /// docs/spec/storage/outbox.md, Forwarded
    pub(crate) fn forward(&mut self, call: CallId, durable: String) {
        // docs/spec/mutations/revisions.yaml, Called
        let forwarded = match call {
            CallId::Relaunched(_) => Tracked::Reopened(durable),
            CallId::Made(_) => Tracked::Forwarded(durable),
        };
        if let Some(
            Tracked::Parked { durable: laid, .. } | Tracked::Reparked { durable: laid, .. },
        ) = self.tracks(call).replace(forwarded)
        {
            self.given.remove(&laid);
        }
    }

    /// docs/spec/sync/auth/partitions.yaml, Unpushed
    pub(crate) fn unforward(&mut self, call: CallId) -> bool {
        self.calls
            .get_mut(&call)
            .and_then(|record| record.tracked.as_mut())
            .map(|tracked| *tracked = Tracked::Called)
            .is_some()
    }

    /// docs/spec/storage/outbox.md, Reconcile; docs/spec/storage/outbox.md, Forwarded
    pub(crate) fn durable(&self) -> Vec<&str> {
        self.tracking
            .iter()
            .filter_map(|call| self.tracked(*call)?.durable())
            .chain(self.ended.iter().filter_map(|ended| match ended {
                Ended::Called(_) | Ended::Heard(_) => None,
                Ended::Answered { durable, .. } => durable.as_deref(),
                Ended::Forwarded { durable, .. } => Some(durable.as_str()),
            }))
            .collect()
    }

    /// docs/spec/storage/outbox.md, Parked, Forwarded
    #[cfg(feature = "counters")]
    pub(crate) fn durable_of(&self, call: CallId) -> Option<&str> {
        self.tracked(call)?.durable()
    }

    /// docs/spec/storage/outbox.md, Parked
    pub(crate) fn laid(&mut self, call: CallId, durable: String, laid: Value) {
        *self.tracks(call) = Some(Tracked::Parked { durable, laid });
    }

    /// docs/spec/fields/sealed.yaml, Relaid
    pub(crate) fn relay(&mut self, call: CallId, args: Value) {
        if let Some(Tracked::Parked { laid, .. } | Tracked::Reparked { laid, .. }) =
            self.tracks(call)
        {
            *laid = args;
        }
    }

    /// docs/spec/storage/outbox.md, Crossed; docs/spec/sync/reset.md, Carried
    pub(crate) fn cross(&mut self, call: CallId) {
        self.track(call);
        self.record(call).witness = storage::Witness::Crossed;
    }

    /// docs/spec/storage/outbox.md, Crossed
    pub(crate) fn emptied(&mut self) {
        self.acks.emptied();
        for call in self.tracking.clone() {
            self.cross(call);
        }
    }

    /// docs/spec/storage/outbox.md, Crossed; docs/spec/sync/auth/partitions.yaml, Clear
    pub(crate) fn cleared(&mut self, queued: bool) {
        if !queued {
            return self.emptied();
        }
        self.acks.emptied();
        for call in self.tracking.clone() {
            if !matches!(
                self.tracked(call),
                Some(Tracked::Forwarded(_) | Tracked::Reopened(_) | Tracked::Answered { .. })
            ) {
                self.cross(call);
            }
        }
    }

    /// docs/spec/storage/outbox.md, Crossed
    pub(crate) fn witness(&self, call: CallId) -> storage::Witness {
        self.calls
            .get(&call)
            .map_or(storage::Witness::Uncrossed, |record| record.witness)
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/end.md, Reopen
    pub(crate) fn give(&mut self, durable: String, given: Given) {
        self.given.insert(durable, given);
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/end.md, Reopen
    pub(crate) fn given(&self, durable: &str) -> Option<&Given> {
        self.given.get(durable)
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn bind(&mut self, call: CallId, account: &Account) {
        let Some(Tracked::Parked { durable, .. } | Tracked::Reparked { durable, .. }) = self
            .calls
            .get(&call)
            .and_then(|record| record.tracked.as_ref())
        else {
            return;
        };
        if let Some(given) = self.given.get_mut(durable) {
            given.account = Some(account.clone());
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn replaced(&mut self, call: CallId) {
        if let Some(Tracked::Parked { durable, .. } | Tracked::Reparked { durable, .. }) = self
            .calls
            .get(&call)
            .and_then(|record| record.tracked.as_ref())
        {
            self.given.remove(durable);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/end.md, Reopen
    pub(crate) fn ungive(&mut self, durable: &str) {
        self.given.remove(durable);
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/end.md, Reopen
    pub(crate) fn giving(&self) -> Vec<&str> {
        self.given.keys().map(String::as_str).collect()
    }

    /// docs/spec/storage/outbox.md, Parked, Reconcile
    pub(crate) fn relaid(
        &mut self,
        call: CallId,
        durable: String,
        laid: Value,
        witness: storage::Witness,
    ) {
        *self.tracks(call) = Some(Tracked::Reparked { durable, laid });
        self.record(call).witness = witness;
    }

    /// docs/spec/storage/outbox.md, Crossed; docs/spec/mutations/online.yaml, Crossed
    pub(crate) fn crossed(&self, call: CallId) -> bool {
        self.witness(call) == storage::Witness::Crossed
    }

    /// docs/spec/fields/sealed.yaml, Laid; docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn kept(&self, call: CallId) -> Option<(&str, &Value)> {
        match self.tracked(call)? {
            Tracked::Parked { durable, laid, .. } | Tracked::Reparked { durable, laid, .. } => {
                Some((durable, laid))
            }
            Tracked::Called
            | Tracked::Forwarded(_)
            | Tracked::Reopened(_)
            | Tracked::Answered { .. } => None,
        }
    }

    /// docs/spec/fields/sealed.yaml, Laid
    pub(crate) fn reparked(&self, call: CallId) -> bool {
        matches!(self.tracked(call), Some(Tracked::Reparked { .. }))
    }

    /// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/mutations/online.yaml, Offline
    pub(crate) fn lays(&self, call: CallId) -> bool {
        !matches!(
            self.tracked(call),
            None | Some(Tracked::Called | Tracked::Answered { .. })
        )
    }

    /// docs/spec/storage/outbox.md, Parked
    pub(crate) fn waited(&self, call: CallId) -> Option<&str> {
        match self.tracked(call)? {
            Tracked::Parked { durable, .. } | Tracked::Reparked { durable, .. } => Some(durable),
            Tracked::Called
            | Tracked::Forwarded(_)
            | Tracked::Reopened(_)
            | Tracked::Answered { .. } => None,
        }
    }

    /// docs/spec/mutations/online.yaml, Offline
    pub(crate) fn reopen(&mut self, call: CallId, durable: String, witness: storage::Witness) {
        *self.tracks(call) = Some(Tracked::Reopened(durable));
        self.record(call).witness = witness;
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn ended(&mut self) -> Vec<Ended> {
        std::mem::take(&mut self.ended)
    }

    /// docs/spec/mutations/online.yaml, Offline
    pub(crate) fn unsettled(&mut self, ended: Ended) {
        self.ended.push(ended);
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn settle_at(
        &mut self,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        call: CallId,
        answer: CoreAnswer,
        at: u64,
        on: On,
    ) {
        let client = self.client(call);
        if self.least(client).is_none_or(|oldest| oldest > at) {
            self.settle((store, &mut *broken, &mut *sealer), call, answer);
        } else {
            match &on {
                On::Device(Some(mutation)) => {
                    self.pushes.entry(mutation.clone()).or_insert(Push::Held);
                }
                On::Device(None) => {}
                On::Deployment => self.undelivered(call),
            }
            self.held
                .entry(client)
                .or_default()
                .push_back((at, call, answer, on));
        }
    }

    /// docs/spec/storage/outbox.md, Forwarded, Late; docs/spec/runtime/kernel.yaml, Barred
    fn undelivered(&mut self, call: CallId) {
        let tracked = self
            .calls
            .get_mut(&call)
            .and_then(|record| record.tracked.as_mut());
        let durable = tracked.and_then(|tracked| {
            let (durable, reopened) = match tracked {
                Tracked::Forwarded(durable) => (std::mem::take(durable), false),
                Tracked::Reopened(durable) => (std::mem::take(durable), true),
                Tracked::Called
                | Tracked::Answered { .. }
                | Tracked::Parked { .. }
                | Tracked::Reparked { .. } => return None,
            };
            *tracked = Tracked::Answered { reopened };
            Some(durable)
        });
        self.ended.push(Ended::Answered { call, durable });
    }

    /// docs/spec/storage/durability.md, Marker
    pub(crate) fn marker(&mut self, named: Option<String>) {
        self.marker = named;
    }

    /// docs/spec/storage/durability.md, Marker
    pub(crate) fn mark(&mut self, sends: u32, fence: u64) {
        if self.marker.is_none() && fence <= self.fences {
            return;
        }
        self.marks = self.marks.wrapping_add(1);
        let mark = Mark {
            op: self.marks,
            reply: self.marker.clone().map_or(Reply::Unneeded, Reply::Owed),
            count: sends,
            fence,
        };
        self.hold = match std::mem::take(&mut self.hold) {
            Hold::Free(held) => {
                mark.ask(&mut self.released);
                Hold::Asked { asked: mark, held }
            }
            Hold::Asked { asked, held } => Hold::Behind {
                asked,
                held,
                next: mark,
                after: Box::default(),
            },
            Hold::Behind {
                asked, held, after, ..
            } => Hold::Behind {
                asked,
                held,
                next: mark,
                after,
            },
        };
        self.advance();
    }

    /// docs/spec/storage/durability.md, Asked, Marker
    pub(crate) fn fenced(&mut self, fences: u64) -> bool {
        let returned = fences > self.fences;
        self.fences = self.fences.max(fences);
        self.advance();
        returned
    }

    /// docs/spec/storage/end.md, Reopen; docs/spec/storage/durability.md, Marker
    pub(crate) fn refenced(&mut self, fences: u64) {
        self.fences = fences;
        self.hold = Hold::default();
    }

    /// docs/spec/storage/durability.md, Asked, Marker
    fn advance(&mut self) {
        while matches!(
            &self.hold,
            Hold::Asked { asked, .. } | Hold::Behind { asked, .. } if asked.ready(self.fences)
        ) {
            self.hold = match std::mem::take(&mut self.hold) {
                Hold::Asked { held, .. } => Hold::Free(held),
                Hold::Behind {
                    held, next, after, ..
                } => {
                    self.released.raw(&(*held).finish());
                    next.ask(&mut self.released);
                    Hold::Asked {
                        asked: next,
                        held: after,
                    }
                }
                hold @ Hold::Free(_) => hold,
            };
        }
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn effect(&mut self, effect: &CoreEffect) {
        match effect {
            CoreEffect::Transmit { link, bytes, .. } => {
                if let Some(mut trace) = self.traced() {
                    trace.transmitted(*link, bytes.len());
                }
                self.wait(effect);
            }
            CoreEffect::Unlink { .. } => self.wait(effect),
            // docs/spec/runtime/kernel.yaml, Released
            CoreEffect::Identity {
                provider,
                reported: Reported::Signed { .. },
            } => {
                self.deliver_found(Some(*provider));
                self.hand(effect, Some(*provider), false);
            }
            _ => sized(effect, &mut self.released),
        }
    }

    /// docs/spec/storage/durability.md, Marker
    fn wait(&mut self, effect: &CoreEffect) {
        self.hold = match std::mem::take(&mut self.hold) {
            Hold::Free(mut held) => {
                sized(effect, &mut held);
                Hold::Free(held)
            }
            Hold::Asked { asked, mut held } => {
                sized(effect, &mut held);
                Hold::Asked { asked, held }
            }
            Hold::Behind {
                asked,
                held,
                next,
                mut after,
            } => {
                sized(effect, &mut after);
                Hold::Behind {
                    asked,
                    held,
                    next,
                    after,
                }
            }
        };
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/storage/end.md, Sync
    pub(crate) fn marked(&mut self, op: u32, failure: Option<HostFailure>) -> bool {
        let (Hold::Asked { asked, .. } | Hold::Behind { asked, .. }) = &mut self.hold else {
            return false;
        };
        if asked.op != op {
            return false;
        }
        if let Some(failure) = failure {
            sized(
                &CoreEffect::Trace {
                    span: "marker".to_owned(),
                    failure: binding::Failure::coded("EMBEDDED_STORAGE", failure.message),
                },
                &mut self.released,
            );
            self.hold = Hold::default();
            return true;
        }
        asked.reply = match std::mem::replace(&mut asked.reply, Reply::Unneeded) {
            Reply::Owed(name) | Reply::Answered(name) => Reply::Answered(name),
            Reply::Unneeded => Reply::Unneeded,
        };
        self.advance();
        false
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn owe(&mut self, watch: u32, at: u64) {
        let clients = match self.owed.remove(&watch) {
            Some((owed, clients, _)) if owed <= at => {
                self.owed.insert(watch, (owed, clients, Wait::Run));
                return;
            }
            Some((owed, clients, _)) => {
                self.count(owed, &clients, false);
                clients
            }
            None => self.reached(watch),
        };
        self.count(at, &clients, true);
        self.owed.insert(watch, (at, clients, Wait::Run));
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn reach(&mut self, watch: u32, client: Client) {
        let Some((owed, clients, _)) = self.owed.get_mut(&watch) else {
            return;
        };
        if clients.contains(&client) {
            return;
        }
        clients.push(client);
        let owed = *owed;
        Self::counted(self.owing.entry(client).or_default(), owed, true);
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn depart(
        &mut self,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        client: Client,
    ) {
        for (_, clients, _) in self.owed.values_mut() {
            clients.retain(|reached| *reached != client);
        }
        self.owing.remove(&client);
        for (_, call, answer, on) in self.held.remove(&Some(client)).into_iter().flatten() {
            if let On::Device(Some(mutation)) = on {
                self.unpush(&mutation);
            }
            self.settle((store, &mut *broken, &mut *sealer), call, answer);
        }
        self.leave(Some(client), None);
        self.stamps.remove(&client);
        self.acks.leave(client);
        // docs/spec/mutations/revisions.yaml, Called
        for Call { caller, .. } in self.calls.values_mut() {
            if *caller == Some(Caller::Live(client)) {
                *caller = Some(Caller::Gone(client));
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Quoted
    pub(crate) fn seal(&mut self, call: CallId) {
        self.record(call).sealed = true;
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub(crate) fn barred(&mut self, call: CallId, barred: remote::Refusal) {
        self.record(call).barred = Some(barred);
    }

    /// docs/spec/mutations/revisions.yaml, Called
    pub(crate) fn unheard(&self, call: CallId, reopened: bool) -> bool {
        (reopened
            || matches!(
                self.calls.get(&call),
                Some(Call {
                    caller: Some(Caller::Gone(_)),
                    ..
                })
            ))
            && !self.joined.contains_key(&call)
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn answer(
        &mut self,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        watch: u32,
        (publication, owes): (Option<(i64, Option<CoreAnswer>)>, bool),
    ) {
        if let Some((at, answer)) = publication {
            self.publish((store, &mut *broken, &mut *sealer), watch, at, answer);
        }
        // docs/spec/mutations/settlement.yaml, Answered; docs/spec/sync/sealer.yaml, Withheld
        if !owes {
            match self.owed.get_mut(&watch) {
                Some((.., wait)) if sealer.waits(watch) => *wait = Wait::Key,
                _ => self.pay((store, &mut *broken, &mut *sealer), watch),
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Released; docs/spec/queries/watches.yaml, Shared
    #[expect(
        clippy::too_many_lines,
        reason = "docs/spec/runtime/kernel.yaml, Released"
    )]
    pub(crate) fn publish(
        &mut self,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        watch: u32,
        at: i64,
        answer: Option<CoreAnswer>,
    ) {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("publish");
        let answer = if let Some(answer) = answer {
            #[cfg(feature = "counters")]
            let delivering = storage::Phase::enter("publish sealer deliver");
            let delivered = sealer.deliver(
                (store, &mut *broken),
                Withheld::Publish { watch, at, answer },
            );
            #[cfg(feature = "counters")]
            drop(delivering);
            let Some(Withheld::Publish { answer, .. }) = delivered else {
                return;
            };
            Some(answer)
        } else {
            sealer.supersede(watch);
            None
        };
        if let Some(call) = self.firsts.get(&watch).copied() {
            match answer {
                Some(answer) => {
                    self.found.insert(watch, (call, answer));
                    let client = self.client(call);
                    if let Gate::Waits(waiting) = &mut self.gate {
                        waiting.entry(client).or_default();
                    }
                }
                None => {
                    self.found.remove(&watch);
                }
            }
            return;
        }
        let Some((subscribers, held)) = self.fan.reach(watch) else {
            return;
        };
        let mut shape = None;
        let edits = match (held, &answer) {
            (Some((previous, Some(mut held))), Some(CoreAnswer::Returned { value })) => {
                let edits = edits::between(previous, &mut held, value);
                shape = edits.is_some().then_some(held);
                edits
            }
            _ => None,
        };
        let (answer, edited, edits, puts, named) = if let Some((edits, puts, dropped)) = edits {
            let put = edits::named_files(&puts);
            (
                None,
                answer,
                Some(edits),
                Some(puts),
                Named::Edited { put, dropped },
            )
        } else {
            let named = match &answer {
                Some(CoreAnswer::Returned { value }) => edits::named_files(value),
                _ => Vec::new(),
            };
            (answer, None, None, None, Named::Whole(named))
        };
        let mut by: BTreeMap<Client, Vec<u32>> = BTreeMap::new();
        for subscriber in subscribers {
            by.entry(self.fan.client(subscriber))
                .or_default()
                .push(subscriber);
        }
        let answered = answer.is_some() || edits.is_some();
        let mut moved = self.fan.name(watch, named, &by);
        let mut effect = CoreEffect::Publish {
            watch,
            subscribers: Vec::new(),
            at,
            answer,
            edits,
            puts,
            owed: None,
        };
        for (client, reached) in by {
            let leases = moved.remove(&client).unwrap_or_default();
            self.lease(client, leases.held, Vec::new());
            if let CoreEffect::Publish {
                subscribers, owed, ..
            } = &mut effect
            {
                *subscribers = reached;
                *owed = leases.owed;
            }
            self.hand(&effect, Some(client), true);
            if let (Some(mut trace), CoreEffect::Publish { subscribers, .. }) =
                (self.traced(), &effect)
            {
                for subscriber in subscribers {
                    trace.published(*subscriber, answered);
                }
            }
            self.lease(client, Vec::new(), leases.released);
        }
        let CoreEffect::Publish { answer, .. } = effect else {
            return;
        };
        self.fan.published(watch, at, answer.or(edited), shape);
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed
    pub(crate) fn unsealed(
        &mut self,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
    ) {
        for waiting in sealer.unheld() {
            match waiting {
                Withheld::Publish { watch, at, answer } => {
                    self.publish((store, &mut *broken, &mut *sealer), watch, at, Some(answer));
                    // docs/spec/sync/sealer.yaml, Withheld
                    if matches!(self.owed.get(&watch), Some((.., Wait::Key)))
                        && !sealer.waits(watch)
                    {
                        self.pay((store, &mut *broken, &mut *sealer), watch);
                    }
                }
                Withheld::Settle { call, answer } => {
                    self.settle((store, &mut *broken, &mut *sealer), call, answer);
                }
            }
        }
    }

    /// docs/spec/queries/watches.yaml, Urls
    fn lease(&mut self, client: Client, held: Vec<String>, released: Vec<String>) {
        if held.is_empty() && released.is_empty() {
            return;
        }
        self.hand(&CoreEffect::Urls { held, released }, Some(client), true);
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Urls
    pub(crate) fn leases(&mut self) {
        for (client, leases) in self.fan.moved() {
            self.lease(client, leases.held, leases.released);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Unheld
    pub(crate) fn joined(&mut self, subscriber: u32) {
        if let Some((watch, at, answer)) = self.fan.held(subscriber) {
            let effect = CoreEffect::Publish {
                watch,
                subscribers: vec![subscriber],
                at,
                answer: Some(answer),
                edits: None,
                puts: None,
                owed: self.fan.owe(subscriber),
            };
            self.hand(&effect, Some(self.fan.client(subscriber)), true);
            if let Some(mut trace) = self.traced() {
                trace.published(subscriber, true);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Joined; docs/spec/principles.yaml, Deterministic
    pub(crate) fn rescoped(&mut self, subscriber: u32) {
        if let Some((watch, at)) = self.fan.forget(subscriber) {
            let effect = CoreEffect::Publish {
                watch,
                subscribers: vec![subscriber],
                at,
                answer: None,
                edits: None,
                puts: None,
                owed: self.fan.owe(subscriber),
            };
            self.hand(&effect, Some(self.fan.client(subscriber)), true);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Found
    pub(crate) fn first(&mut self, watch: u32, call: CallId) {
        self.record(call).first = Some(watch);
        self.firsts.insert(watch, call);
    }

    /// docs/spec/runtime/kernel.yaml, Found
    pub(crate) fn answered(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.answered)
    }

    /// docs/spec/runtime/kernel.yaml, Found
    pub(crate) fn abandon(&mut self, call: CallId) -> Option<u32> {
        let watch = self.calls.get(&call)?.first?;
        if self.firsts.get(&watch) != Some(&call) {
            return None;
        }
        self.firsts.remove(&watch);
        self.found.remove(&watch);
        self.forget(call);
        Some(watch)
    }

    /// docs/spec/runtime/kernel.yaml, Found
    pub(crate) fn carry_firsts(&mut self) -> BTreeMap<u32, CallId> {
        self.found.clear();
        std::mem::take(&mut self.firsts)
    }

    /// docs/spec/runtime/kernel.yaml, Found
    pub(crate) fn end_firsts(&mut self, answer: &CoreAnswer) -> Vec<u32> {
        self.found.clear();
        let firsts = std::mem::take(&mut self.firsts);
        for call in firsts.values() {
            self.settle_refused(*call, answer.clone());
        }
        firsts.into_keys().collect()
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn pay(
        &mut self,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        watch: u32,
    ) {
        let Some((owed, clients, _)) = self.owed.remove(&watch) else {
            return;
        };
        self.count(owed, &clients, false);
        let reached = clients.into_iter().map(Some).chain(std::iter::once(None));
        for client in reached {
            let least = self.least(client);
            let mut leaving = Vec::new();
            if let Some(held) = self.held.get_mut(&client) {
                while held
                    .front()
                    .is_some_and(|(at, ..)| least.is_none_or(|oldest| oldest > *at))
                {
                    leaving.extend(held.pop_front());
                }
                if held.is_empty() {
                    self.held.remove(&client);
                }
            }
            for (_, call, answer, on) in leaving {
                if let On::Device(Some(mutation)) = on {
                    self.unpush(&mutation);
                }
                self.settle((store, &mut *broken, &mut *sealer), call, answer);
            }
        }
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn pay_all(
        &mut self,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        ended: &CoreAnswer,
    ) {
        self.lose();
        self.end_replays(ended);
        self.owed.clear();
        self.oldest.clear();
        self.owing.clear();
        self.pushes.clear();
        for (_, call, answer, on) in std::mem::take(&mut self.held).into_values().flatten() {
            let answer = match on {
                On::Device(None) => ended.clone(),
                On::Device(Some(_)) | On::Deployment => answer,
            };
            self.settle((store, &mut *broken, &mut *sealer), call, answer);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Released; docs/spec/storage/close.md, Drained
    pub(crate) fn end(
        &mut self,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
    ) {
        if let Gate::Waits(waiting) = std::mem::replace(&mut self.gate, Gate::Drained) {
            for (client, waiting) in waiting {
                self.drain(client, waiting, None);
            }
        }
        self.owed.clear();
        self.oldest.clear();
        self.owing.clear();
        self.pushes
            .retain(|_, push| matches!(push, Push::Lost { .. }));
        for (_, call, answer, _) in std::mem::take(&mut self.held).into_values().flatten() {
            self.settle((store, &mut *broken, &mut *sealer), call, answer);
        }
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn lose(&mut self) {
        let mut kept = std::mem::take(&mut self.held);
        for held in kept.values_mut() {
            for (at, call, answer, on) in std::mem::take(held) {
                if let On::Device(Some(mutation)) = &on
                    && matches!(self.pushes.get(mutation), Some(Push::Held))
                {
                    self.pushes
                        .insert(mutation.clone(), Push::Lost { call, answer });
                    continue;
                }
                held.push_back((at, call, answer, on));
            }
        }
        kept.retain(|_, held| !held.is_empty());
        self.held = kept;
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn lost(&mut self, mutation: String, call: CallId, answer: CoreAnswer) {
        self.pushes.insert(mutation, Push::Lost { call, answer });
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn replayed(
        &mut self,
        (store, broken, sealer): (&EmbeddedStore, &mut Broken, &mut Sealer),
        mutation: &str,
        refusal: Option<CoreAnswer>,
        at: u64,
    ) {
        if let Some(Push::Lost { call, answer }) = self.pushes.remove(mutation) {
            self.settle_at(
                (store, &mut *broken, &mut *sealer),
                call,
                refusal.unwrap_or(answer),
                at,
                On::Deployment,
            );
        }
    }

    pub(crate) fn end_replays(&mut self, ended: &CoreAnswer) {
        let lost: Vec<String> = self
            .pushes
            .iter()
            .filter(|(_, push)| matches!(push, Push::Lost { .. }))
            .map(|(mutation, _)| mutation.clone())
            .collect();
        for mutation in lost {
            if let Some(Push::Lost { call, .. }) = self.pushes.remove(&mutation) {
                self.settle_refused(call, ended.clone());
            }
        }
    }

    /// docs/spec/storage/end.md, Watches
    fn unpush(&mut self, mutation: &str) {
        if matches!(self.pushes.get(mutation), Some(Push::Held)) {
            self.pushes.remove(mutation);
        }
    }

    fn count(&mut self, at: u64, clients: &[Client], owing: bool) {
        Self::counted(&mut self.oldest, at, owing);
        for client in clients {
            let oldest = self.owing.entry(*client).or_default();
            Self::counted(oldest, at, owing);
            if oldest.is_empty() {
                self.owing.remove(client);
            }
        }
    }

    fn counted(oldest: &mut BTreeMap<u64, usize>, at: u64, owing: bool) {
        if owing {
            *oldest.entry(at).or_default() += 1;
        } else if let Some(count) = oldest.get_mut(&at) {
            *count -= 1;
            if *count == 0 {
                oldest.remove(&at);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Released
    #[must_use]
    #[inline(never)]
    pub fn release(&mut self) -> Vec<u8> {
        if let Hold::Free(held) = &mut self.hold {
            let bytes = std::mem::take(&mut **held).finish();
            self.released.reserve(bytes.len());
            self.released.raw(&bytes);
        }
        std::mem::take(&mut self.released).finish()
    }
}

/// docs/spec/runtime/kernel.yaml, Released
pub(crate) fn sized(effect: &CoreEffect, out: &mut Writer<'static>) {
    let mut measured = Writer::measure();
    effect.encode(&mut measured);
    out.reserve(measured.size());
    effect.encode(out);
}
