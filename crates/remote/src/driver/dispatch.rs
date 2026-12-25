//! docs/spec/sync/push.yaml, Serial

use crate::store::Access::Partition;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

use sequence::Writer;
use storage::{Locus, WIRE_ENDPOINT_PUSH, handles, stored};
use value::Limits;

use super::{
    held::Taken,
    ops::Waiter,
    outcome::{Effect, Entry, Event, Refusal, State, Wire},
    rows::RowsLane,
    session::{Lost, Session, function_result_error},
    settle::Settlement,
};
use crate::{
    RemoteError, RemoteResult, RemoteTick,
    held::{Answer, Code, Held, Resumed, Settled, Verdict},
    json::Json,
    protocol,
    push::{
        HeldCall, PushAnswer, PushCall, PushEnvelope, RecordAnswer, RejectionCode, ReplicaId,
        RuntimeWireIdentity,
    },
    sync::{ConvexError, FunctionResult, Returned, SessionRequestSeqNumber, Timestamp},
};

/// docs/spec/sync/push.yaml, Lost, Untyped, Durable
enum Reply {
    /// docs/spec/sync/remote.yaml, Batched
    Wire,
    /// docs/spec/sync/remote.yaml, Settled
    Answered(FunctionResult, Option<Timestamp>),
    /// docs/spec/sync/remote.yaml, Settled
    Read {
        answers: VecDeque<RecordAnswer>,
        at: Option<Timestamp>,
    },
    /// docs/spec/sync/push.yaml, Untyped; docs/spec/fields/log.yaml, Hold, Flipped
    Rolled(Answer),
}

/// docs/spec/sync/remote.yaml, Batched
struct Call {
    request: SessionRequestSeqNumber,
    sent: Sent,
    carried: usize,
    reply: Reply,
    sent_at: u64,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    held: bool,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    whole: bool,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    landed: Vec<(String, value::Shared)>,
    /// docs/spec/fields/feeds.yaml, Reasked
    grants: Vec<crate::push::RowGrant>,
    /// docs/spec/sync/reclaim.yaml, Fresh
    retired: bool,
    /// docs/spec/sync/reclaim.yaml, Sealed
    sealing: Vec<storage::Replica>,
    /// docs/spec/sync/reclaim.yaml, Reclaimed
    reclaimed: Option<u64>,
    /// docs/spec/mutations/admission.yaml, Unbound
    unbound: Lane,
}

/// docs/spec/mutations/admission.yaml, Partitioned, Unbound
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Lane {
    #[default]
    Row,
    Named,
    Stopped,
}

/// docs/spec/sync/push.yaml, Batch; docs/spec/mutations/admission.yaml, Asked
struct Sent {
    asked: VecDeque<Arc<PushEnvelope>>,
    records: VecDeque<(Arc<PushEnvelope>, Entry)>,
}

impl Sent {
    fn front(&self) -> Option<(&Arc<PushEnvelope>, Entry)> {
        match self.asked.front() {
            Some(asked) => Some((asked, Entry::Asked)),
            None => self
                .records
                .front()
                .map(|(envelope, went)| (envelope, *went)),
        }
    }

    fn pop(&mut self) {
        if self.asked.pop_front().is_none() {
            self.records.pop_front();
        }
    }

    /// docs/spec/storage/durability.md, Sent
    fn through(&self) -> Option<i64> {
        let record = self.records.back().map(|(envelope, _)| envelope);
        record
            .or_else(|| self.asked.back())
            .map(|envelope| envelope.commit_seq)
    }

    fn iter(&self) -> impl Iterator<Item = &PushEnvelope> {
        self.asked
            .iter()
            .chain(self.records.iter().map(|(envelope, _)| envelope))
            .map(|envelope| &**envelope)
    }

    fn len(&self) -> usize {
        self.asked.len() + self.records.len()
    }
}

impl Call {
    fn new(
        request: SessionRequestSeqNumber,
        (asked, records): (Vec<Ready>, Vec<Ready>),
        sent_at: u64,
        held: Option<&HeldCall>,
        (retired, sealing): (bool, Vec<storage::Replica>),
        unbound: Lane,
    ) -> Self {
        let sent = Sent {
            asked: asked.into_iter().map(|ready| ready.envelope).collect(),
            records: records
                .into_iter()
                .map(|ready| (ready.envelope, ready.went))
                .collect(),
        };
        // docs/spec/fields/log.yaml, Prepared
        let holds = sent.iter().any(|envelope| !envelope.held.is_empty());
        Self {
            request,
            carried: sent.len(),
            sent,
            reply: Reply::Wire,
            sent_at,
            held: held.is_some() && holds,
            whole: held.is_some_and(|held| held.whole),
            landed: Vec::new(),
            grants: Vec::new(),
            retired,
            sealing,
            reclaimed: None,
            unbound,
        }
    }
}

/// docs/spec/sync/remote.yaml, Batched
struct Ready {
    envelope: Arc<PushEnvelope>,
    entry: String,
    /// docs/spec/sync/link.yaml, Written
    bytes: usize,
    /// docs/spec/sync/remote.yaml, Batched
    went: Entry,
}

impl Ready {
    /// docs/spec/sync/keys.yaml, Borne
    fn borne(&self) -> Vec<u64> {
        self.envelope.roots.iter().map(|(id, _)| *id).collect()
    }

    fn entry(&self) -> Json<'_> {
        Json::Raw {
            text: &self.entry,
            measured: self.bytes,
        }
    }
}

/// docs/spec/sync/remote.yaml, Keyless
#[derive(Default, PartialEq, Eq)]
pub(crate) enum Keys {
    #[default]
    Free,
    /// docs/spec/sync/remote.yaml, Keyless
    Keyless { field: String, counter: i64 },
    /// docs/spec/sync/remote.yaml, Keyless
    Keyed,
    /// docs/spec/sync/peers.yaml, Waited
    Unanswered(Unanswered),
}

/// docs/spec/sync/peers.yaml, Waited
#[derive(PartialEq, Eq)]
struct Shown {
    table: String,
    id: String,
    pages: Vec<String>,
    asleep: Vec<String>,
}

impl Shown {
    fn owed(&mut self, rows: &RowsLane) -> bool {
        for _ in 0..2 {
            while let Some(page) = self.pages.pop() {
                if rows.owes(&page) {
                    self.pages.push(page);
                    return true;
                }
                if rows.unanswered(&page) {
                    self.asleep.push(page);
                }
            }
            std::mem::swap(&mut self.pages, &mut self.asleep);
        }
        false
    }
}

/// docs/spec/sync/peers.yaml, Waited
#[derive(Default, PartialEq, Eq)]
pub(crate) struct Unanswered {
    ahead: Vec<Shown>,
    /// docs/spec/sync/peers.yaml, Waited
    passed: Vec<Shown>,
}

impl Unanswered {
    fn read(store: &storage::Step<'_>, shown: Vec<(String, String)>) -> RemoteResult<Self> {
        let mut ahead = Vec::with_capacity(shown.len());
        for (table, id) in shown {
            let pages = store.fields().disclosers(&table, &id)?;
            #[cfg(feature = "counters")]
            crate::HOLDERS.fetch_add(pages.len() as u64, std::sync::atomic::Ordering::Relaxed);
            ahead.push(Shown {
                table,
                id,
                pages,
                asleep: Vec::new(),
            });
        }
        Ok(Self {
            ahead,
            passed: Vec::new(),
        })
    }

    fn stands(&mut self, store: &storage::Step<'_>, rows: &RowsLane) -> RemoteResult<bool> {
        #[cfg(feature = "counters")]
        let _projected = crate::Projected::open();
        let mut passed = Vec::new();
        for _ in 0..2 {
            while let Some(mut row) = self.ahead.pop() {
                if row.owed(rows) && store.rooms().foreign(&row.table, &row.id)? {
                    self.ahead.push(row);
                    self.passed.append(&mut passed);
                    return Ok(true);
                }
                if !row.pages.is_empty() {
                    passed.push(row);
                }
            }
            std::mem::swap(&mut self.ahead, &mut self.passed);
        }
        self.passed = passed;
        Ok(false)
    }
}

impl Keys {
    /// docs/spec/sync/remote.yaml, Keyless
    pub(crate) fn keyable(&mut self) {
        if matches!(self, Self::Keyless { .. }) {
            *self = Self::Free;
        }
    }

    /// docs/spec/sync/remote.yaml, Keyless; docs/spec/sync/peers.yaml, Waited
    fn settled(&mut self) {
        if matches!(self, Self::Keyless { .. } | Self::Unanswered(_)) {
            *self = Self::Free;
        }
    }

    /// docs/spec/sync/remote.yaml, Keyless
    pub(crate) fn keyed(&mut self) -> bool {
        let keyed = *self == Self::Keyed;
        if keyed {
            *self = Self::Free;
        }
        keyed
    }
}

/// docs/spec/sync/remote.yaml, Batched; docs/spec/sync/push.yaml, Batch
#[derive(Default)]
struct Mints {
    entries: Vec<(String, i64)>,
    fence: bool,
    cursors: BTreeMap<String, i64>,
    /// docs/spec/fields/merge.yaml, Assigned
    inserts: BTreeSet<String>,
    /// docs/spec/fields/merge.yaml, Assigned
    seeds: BTreeSet<String>,
}

impl Mints {
    /// docs/spec/fields/merge.yaml, Assigned
    fn respells(
        &mut self,
        store: &storage::Step<'_>,
        envelope: &PushEnvelope,
    ) -> RemoteResult<bool> {
        for entry in &envelope.held {
            if !self.inserts.contains(&entry.row_id) || !self.seeds.insert(entry.held.clone()) {
                continue;
            }
            let respells = store.fields().minted(&entry.held, |holds| {
                Ok(match holds.fields.get(&entry.held) {
                    Some(storage::held::Field::Kinds(held)) => {
                        held.respells(&|id| self.inserts.contains(id))?
                    }
                    _ => false,
                })
            })?;
            if respells {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/sync/push.yaml, Lost
    fn keys(
        ids: &mut Resolved<'_, '_>,
        held: &mut Held,
        envelope: &PushEnvelope,
    ) -> RemoteResult<Option<(String, i64)>> {
        let store = ids.store;
        let fields = store.fields();
        for entry in &envelope.held {
            let keyed = fields.minted(&entry.held, |holds| {
                // docs/spec/fields/log.yaml, Unshown
                let waits = holds
                    .fields
                    .get(&entry.held)
                    .and_then(|field| field.record(entry.counter))
                    .is_some_and(|record| record.stage.phase() == storage::held::Phase::Local);
                if !waits {
                    return Ok(true);
                }
                Ok(held
                    .keys(&mut holds.fields, &entry.held, entry.counter)
                    .map_err(storage::StorageError::from)?
                    && held
                        .named(&mut holds.fields, &entry.held, entry.counter)
                        .map_err(storage::StorageError::from)?)
            })?;
            if !keyed
                && !Self::unborn(ids, &entry.table, &entry.row_id)?
                && !Self::deleted(ids, &entry.table, &entry.row_id)?
            {
                return Ok(Some((entry.held.clone(), entry.counter)));
            }
        }
        Ok(None)
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    fn unborn(ids: &mut Resolved<'_, '_>, table: &str, row_id: &str) -> RemoteResult<bool> {
        Ok(match ids.named(row_id)? {
            Some(Locus::Minted {
                id, hosted: None, ..
            }) => ids.store.doc().row(table, &id)?.is_none(),
            _ => false,
        })
    }

    /// docs/spec/fields/log.yaml, Collected;
    /// docs/spec/fields/feeds.yaml, Reasked
    fn deleted(ids: &mut Resolved<'_, '_>, table: &str, row_id: &str) -> RemoteResult<bool> {
        Ok(match ids.named(row_id)? {
            Some(Locus::Minted { id, .. }) => ids.store.remote().doc().deleted(table, &id)?,
            _ => false,
        })
    }

    /// docs/spec/fields/log.yaml, Unlanded
    fn behind(store: &storage::Step<'_>, held: &mut Held) -> RemoteResult<()> {
        let Some(last) = store.remote().envelope().last()? else {
            return Ok(());
        };
        if held.behind().is_some_and(|walked| *walked >= last) {
            return Ok(());
        }
        for name in store.fields().owned()? {
            held.hold(&name);
        }
        held.walked(last);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Refused
    fn unkeyed(store: &storage::Step<'_>, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
        let fields = store.fields();
        let written = envelope.held.len();
        let mut kept = Vec::with_capacity(written);
        for entry in std::mem::take(&mut envelope.held) {
            let held = fields.minted(&entry.held, |holds| {
                Ok(holds
                    .fields
                    .get(&entry.held)
                    .is_some_and(|field| field.record(entry.counter).is_some()))
            })?;
            if held {
                kept.push(entry);
            }
        }
        let refused = kept.len() != written;
        envelope.held = kept;
        Ok(refused)
    }

    /// docs/spec/sync/remote.yaml, Batched; docs/spec/fields/held.yaml, Sized
    fn mint(
        &mut self,
        ids: &mut Resolved<'_, '_>,
        held: &mut Held,
        envelope: &mut PushEnvelope,
    ) -> RemoteResult<Option<String>> {
        let fields = ids.store.fields();
        let mut oversized = None;
        for entry in &mut envelope.held {
            if let Some(hosted) = ids.hosted(&entry.table, &entry.row_id)? {
                entry.row_id = hosted;
            }
            let mut at = self.cursors.get(&entry.held).copied();
            let (ops, pair, fence, (writer, emptied)) = fields.minted(&entry.held, |holds| {
                let (ops, pair, fence) = held
                    .minted(&mut holds.fields, &entry.held, entry.counter, &mut at)
                    .map_err(storage::StorageError::from)?;
                let field = holds.fields.get(&entry.held);
                let writer = field
                    .and_then(|field| field.writer_of(entry.counter))
                    .unwrap_or(held.writer);
                let emptied = field
                    .and_then(|field| field.record(entry.counter))
                    .is_some_and(|record| record.emptied);
                Ok((ops, pair, fence, (writer, emptied)))
            })?;
            self.fence |= fence;
            if let Some(at) = at {
                self.cursors.insert(entry.held.clone(), at);
            }
            let mut rows = Vec::with_capacity(ops.len());
            let own = writer.tie();
            for edited in ops {
                let row = sequence::chunk::op::Row { ops: edited.ops }
                    .encode(sequence::chunk::op::Row::OWN, Some(own))
                    .map_err(|error| storage::StorageError::Invariant(error.to_string()))?;
                if let Err(storage::StorageError::Inadmissible(_, reason)) =
                    storage::held::sized(&row)
                {
                    oversized = Some(reason);
                }
                rows.push((edited.address, row));
            }
            entry.minted = Some((rows, pair));
            entry.emptied = emptied;
            self.entries.push((entry.held.clone(), entry.counter));
        }
        Ok(oversized)
    }
}

/// docs/spec/sync/reclaim.yaml, Settled; docs/spec/sync/push.yaml, Untyped
#[derive(Clone, Copy)]
struct Limit {
    through: Option<u64>,
    below: Option<u64>,
    asked: Option<u64>,
    /// docs/spec/storage/durability.md, Sent
    synced: Option<i64>,
}

/// docs/spec/fields/log.yaml, Refused, Unshown
const UNKEYED: &str = "a collaborative field's write was refused before it was keyed";

/// docs/spec/sync/keys.yaml, Stubbed
const UNFILED: &str = "the deployment refused the sender record this write is sealed under";

/// docs/spec/storage/outbox.md, Hidden
#[derive(Clone, Copy, Default)]
enum Stall {
    #[default]
    Owed,
    Upload,
    Keys,
}

/// docs/spec/sync/remote.yaml, Batched
enum Next {
    /// docs/spec/sync/remote.yaml, Batched
    Hold(Stall),
    /// docs/spec/sync/remote.yaml, Keyless; docs/spec/sync/peers.yaml, Waited
    Wait(Keys),
    /// docs/spec/sync/reclaim.yaml, Sealed
    Drained,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/push.yaml, Batch; docs/spec/mutations/admission.yaml, Asked
    Send {
        asked: Vec<Ready>,
        records: Vec<Ready>,
        held: Option<Member>,
    },
}
enum Member {
    Empty(HeldCall),
    Flight {
        entries: Vec<(String, i64)>,
        fence: bool,
    },
}

impl Member {
    /// docs/spec/sync/link.yaml, Called; docs/spec/storage/durability.md, Marker
    fn send(
        self,
        session: &Session,
        batch: Writer,
        held: &mut Held,
        after: Option<Timestamp>,
    ) -> RemoteResult<HeldCall> {
        let mut call = match self {
            Self::Empty(call) => call,
            Self::Flight { entries, fence } => {
                // docs/spec/storage/end.md, Failed
                let plan = session.store.step(Partition, |store| {
                    let (plan, _) = store.fields().held(&[], |holds| {
                        held.prepare(&mut holds.fields, &entries, fence)
                            .map_err(storage::StorageError::from)
                    })?;
                    Ok(plan)
                })?;
                if plan.call.writer != batch {
                    return Err(foreign_writer());
                }
                carried(&held.sent(plan))
            }
        };
        call.after = after.map(Timestamp::nanos);
        Ok(call)
    }
}

/// docs/spec/sync/push.yaml, Resent
#[derive(Clone, Default)]
enum Resent {
    #[default]
    Piped,
    /// docs/spec/sync/push.yaml, Resent
    Alone {
        counter: u64,
    },
    /// docs/spec/sync/push.yaml, Resent
    Reasked {
        counter: u64,
    },
    /// docs/spec/sync/push.yaml, Untyped, Refused
    Stubbed {
        counter: u64,
        refusal: Refusal,
        failed: value::Value,
    },
    /// docs/spec/sync/push.yaml, Refused
    Unfiled {
        counter: u64,
        refusal: Refusal,
        failed: value::Value,
    },
    /// docs/spec/sync/push.yaml, Resent
    Prepared {
        counter: u64,
    },
    /// docs/spec/sync/push.yaml, Resent
    Isolated {
        counter: u64,
    },
    /// docs/spec/sync/keys.yaml, Resealed
    Unloaded {
        counter: u64,
        mutation: String,
        named: Vec<crate::push::Reseal>,
    },
    /// docs/spec/sync/keys.yaml, Resealed
    Named {
        counter: u64,
        named: Vec<crate::push::Reseal>,
    },
    Ended,
}

impl Resent {
    /// docs/spec/sync/remote.yaml, Stepped
    const fn outcome(&self) -> State {
        match self {
            Self::Stubbed { refusal, .. } => State::Stub(*refusal),
            Self::Unfiled { refusal, .. } => State::Unfiled(*refusal),
            Self::Ended => State::Ended,
            Self::Prepared { .. } | Self::Isolated { .. } => State::Prepared,
            Self::Unloaded { .. } => State::Unloaded,
            Self::Piped | Self::Alone { .. } | Self::Reasked { .. } | Self::Named { .. } => {
                State::Queued
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Stepped; docs/spec/sync/reclaim.yaml, Rotate;
    /// docs/spec/storage/outbox.md, Reconcile
    fn moved(&mut self, event: Event) {
        let (_, effects) = self.outcome().step(event);
        if effects
            .iter()
            .any(|effect| matches!(effect, Effect::Renamed | Effect::Replayed))
        {
            *self = Self::default();
        }
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn state(
        &self,
        ids: &mut Resolved<'_, '_>,
        envelope: &PushEnvelope,
        behind: &Behind,
    ) -> RemoteResult<State> {
        Ok(match self {
            Self::Stubbed {
                counter, refusal, ..
            } if *counter == envelope.counter => State::Stub(*refusal),
            Self::Unfiled {
                counter, refusal, ..
            } if *counter == envelope.counter => State::Unfiled(*refusal),
            Self::Prepared { counter } | Self::Isolated { counter }
                if *counter == envelope.counter =>
            {
                State::Prepared
            }
            _ if behind.holds(ids, envelope)? => State::Prepared,
            Self::Piped
            | Self::Alone { .. }
            | Self::Stubbed { .. }
            | Self::Reasked { .. }
            | Self::Unfiled { .. }
            | Self::Prepared { .. }
            | Self::Isolated { .. }
            | Self::Unloaded { .. }
            | Self::Named { .. }
            | Self::Ended => State::Queued,
        })
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn entry<'a>(&'a self, envelope: &'a PushEnvelope, went: Entry) -> Json<'a> {
        match (self, went) {
            (_, Entry::Asked) => envelope.asked(),
            (
                Self::Stubbed { failed, .. } | Self::Unfiled { failed, .. },
                Entry::Stub(_) | Entry::Unfiled(_),
            ) => envelope.failed(Json::Value(failed)),
            (_, Entry::Prepared) => envelope.prepared(),
            (Self::Named { counter, named }, Entry::Pushed) if *counter == envelope.counter => {
                envelope.resealed(named)
            }
            (_, Entry::Pushed | Entry::Stub(_) | Entry::Unfiled(_) | Entry::Oversize) => {
                envelope.pushed()
            }
        }
    }

    /// docs/spec/sync/push.yaml, Refused
    fn failed(&mut self, record: &PushEnvelope, went: Entry, error: &value::Value) -> bool {
        if !matches!(went, Entry::Pushed | Entry::Prepared) {
            return false;
        }
        let refusal = match error.get("code").and_then(value::Value::as_str) {
            Some("EMBEDDED_INADMISSIBLE") => Refusal::LimitExceeded,
            _ => Refusal::Rejected,
        };
        let (state, _) = State::Wire(
            went,
            Wire::Answered(super::outcome::Answer::Failed(refusal)),
        )
        .step(Event::Deliver { gap: false });
        let State::Unfiled(refusal) = state else {
            return false;
        };
        *self = Self::Unfiled {
            counter: record.counter,
            refusal,
            failed: value::Value::Object(std::iter::once(("error", error.clone())).collect()),
        };
        true
    }

    /// docs/spec/sync/push.yaml, Resent
    fn untyped(&mut self, front: &PushEnvelope, entry: Entry, reason: &str) -> bool {
        let counter = front.counter;
        *self = if let Self::Unfiled {
            counter: unfiled,
            refusal,
            failed,
        } = self
            && *unfiled == counter
        {
            Self::Stubbed {
                counter,
                refusal: *refusal,
                failed: std::mem::replace(failed, value::Value::Null),
            }
        } else if self.through() == Some(counter) {
            let (_, effects) = State::Wire(entry, Wire::Sent).step(Event::Fail);
            match effects.iter().next() {
                Some(Effect::Stubbed) => Self::Stubbed {
                    counter,
                    refusal: Refusal::Rejected,
                    failed: rejected(reason),
                },
                _ => Self::Ended,
            }
        } else if matches!(self, Self::Prepared { counter: prepared } if *prepared == counter) {
            Self::Isolated { counter }
        } else {
            Self::Alone { counter }
        };
        !matches!(self, Self::Ended)
    }

    /// docs/spec/sync/push.yaml, Resent
    fn answered(&mut self, counter: u64) {
        let through = match self {
            Self::Alone { counter, .. }
            | Self::Stubbed { counter, .. }
            | Self::Unfiled { counter, .. }
            | Self::Reasked { counter }
            | Self::Prepared { counter }
            | Self::Isolated { counter }
            | Self::Named { counter, .. } => Some(*counter),
            Self::Piped | Self::Unloaded { .. } | Self::Ended => None,
        };
        if through.is_some_and(|through| counter >= through) {
            *self = Self::Piped;
        }
    }

    /// docs/spec/sync/push.yaml, Resent; docs/spec/sync/reset.md, Held
    fn held(&mut self) {
        *self = match std::mem::take(self) {
            Self::Alone { .. }
            | Self::Reasked { .. }
            | Self::Stubbed { .. }
            | Self::Unfiled { .. } => Self::Piped,
            Self::Isolated { counter } => Self::Prepared { counter },
            held @ (Self::Piped
            | Self::Prepared { .. }
            | Self::Unloaded { .. }
            | Self::Named { .. }
            | Self::Ended) => held,
        };
    }

    /// docs/spec/sync/push.yaml, Resent
    const fn through(&self) -> Option<u64> {
        match self {
            Self::Alone { counter, .. }
            | Self::Stubbed { counter, .. }
            | Self::Isolated { counter } => Some(*counter),
            Self::Piped
            | Self::Unfiled { .. }
            | Self::Reasked { .. }
            | Self::Prepared { .. }
            | Self::Unloaded { .. }
            | Self::Named { .. }
            | Self::Ended => None,
        }
    }
}

/// docs/spec/fields/log.yaml, Hold
#[derive(Default)]
enum Behind {
    #[default]
    Level,
    Backlog {
        through: i64,
        fields: BTreeSet<String>,
    },
}

impl Behind {
    fn named(envelope: &PushEnvelope) -> impl Iterator<Item = String> {
        let held = envelope
            .held
            .iter()
            .map(|entry| (&entry.table, &entry.row_id, &entry.name));
        let rows = envelope
            .fields
            .iter()
            .map(|row| (&row.table, &row.row_id, &row.field));
        let unfolded = envelope
            .unfolded
            .iter()
            .map(|(table, row_id, name)| (table, row_id, name));
        held.chain(rows)
            .chain(unfolded)
            .map(|(table, row_id, name)| storage::reference(table, row_id, name))
    }

    fn stale(&mut self, envelope: &PushEnvelope, last: i64) {
        let mut fields = match std::mem::take(self) {
            Self::Level => BTreeSet::new(),
            Self::Backlog { fields, .. } => fields,
        };
        fields.extend(Self::named(envelope));
        *self = Self::Backlog {
            through: last,
            fields,
        };
    }

    fn answered(&mut self, seq: i64) {
        if matches!(self, Self::Backlog { through, .. } if seq >= *through) {
            *self = Self::Level;
        }
    }

    /// docs/spec/sync/push.yaml, Resent
    fn holds(&self, ids: &mut Resolved<'_, '_>, envelope: &PushEnvelope) -> RemoteResult<bool> {
        let Self::Backlog { through, fields } = self else {
            return Ok(false);
        };
        if envelope.commit_seq > *through {
            return Ok(false);
        }
        for entry in &envelope.held {
            if let Some(hosted) = ids.hosted(&entry.table, &entry.row_id)?
                && fields.contains(&storage::reference(&entry.table, &hosted, &entry.name))
            {
                return Ok(true);
            }
        }
        Ok(Self::named(envelope).any(|name| fields.contains(&name)))
    }
}

/// docs/spec/sync/push.yaml, Durable
#[derive(Default)]
struct Answers {
    fenced: Option<u64>,
    /// docs/spec/storage/durability.md, Asked
    unfenced: VecDeque<(u64, u64)>,
}

impl Answers {
    fn settled(&mut self, (fences, begun): (u64, u64), wire: u64) {
        self.fence(fences);
        match self.unfenced.back_mut() {
            Some((at, newest)) if *at == begun => *newest = (*newest).max(wire),
            _ => self.unfenced.push_back((begun, wire)),
        }
    }

    fn fence(&mut self, fences: u64) {
        while let Some((_, wire)) = self.unfenced.pop_front_if(|(at, _)| *at < fences) {
            self.fenced = Some(self.fenced.map_or(wire, |held| held.max(wire)));
        }
    }

    fn unnamed(&self, named: Option<u64>) -> u64 {
        self.unfenced.back().map_or_default(|(_, wire)| {
            wire.saturating_add(1)
                .saturating_sub(named.map_or_default(|named| named.saturating_add(1)))
        })
    }
}

/// docs/spec/storage/durability.md, Sent
#[derive(Default)]
struct Synced {
    /// docs/spec/storage/durability.md, Sent
    through: Option<i64>,
    asked: Option<Awaited>,
}

/// docs/spec/storage/durability.md, Asked, Sent
struct Awaited {
    fence: u64,
    through: i64,
    sends: Option<u32>,
}

impl Synced {
    /// docs/spec/storage/durability.md, Sent
    fn holds(&self, seq: i64) -> bool {
        self.through.is_some_and(|through| seq <= through)
    }

    /// docs/spec/storage/durability.md, Asked, Sent
    fn ask(&mut self, session: &Session) -> RemoteResult<()> {
        let (sends, through, fence) = session.store.step(Partition, |store| {
            let sends = store.replica().arm()?;
            let (_, through) = store.remote().envelope().span()?;
            Ok((sends, through, store.wal().fence_after()?))
        })?;
        self.asked = Some(Awaited {
            fence,
            through,
            sends,
        });
        Ok(())
    }

    /// docs/spec/storage/durability.md, Asked, Sent
    fn returned(&self, session: &Session) -> RemoteResult<bool> {
        let Some(asked) = &self.asked else {
            return Ok(false);
        };
        let fences = session
            .store
            .step(Partition, |store| Ok(store.wal().fences()?))?;
        Ok(asked.fence <= fences)
    }

    /// docs/spec/storage/durability.md, Marker, Sent
    fn take(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.returned(session)?
            && let Some(asked) = self.asked.take()
        {
            self.through = Some(asked.through);
            if let Some(sends) = asked.sends {
                session.effects.push(super::Effect::Mark { sends });
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct PushLane {
    call: Option<Call>,
    /// docs/spec/storage/durability.md, Sent
    synced: Synced,
    /// docs/spec/sync/push.yaml, Durable
    acked: Option<u64>,
    answers: Answers,
    /// docs/spec/sync/reclaim.yaml, Rotate
    reclaimed: Option<u64>,
    /// docs/spec/sync/reclaim.yaml, Taken
    taken: Option<u64>,
    /// docs/spec/runtime/dispatch.yaml, Harness
    #[cfg(feature = "counters")]
    smuggled: Vec<storage::Replica>,
    /// docs/spec/sync/push.yaml, Resent
    resent: Resent,
    /// docs/spec/sync/push.yaml, Untyped; docs/spec/sync/remote.yaml, Retried
    pub(crate) retry: super::ops::Retry,
    /// docs/spec/sync/push.yaml, Resent
    behind: Behind,
    /// docs/spec/fields/log.yaml, Hold
    committed_at: Option<Timestamp>,
    /// docs/spec/sync/remote.yaml, Batched
    bound: Bound,
    /// docs/spec/sync/remote.yaml, Batched
    batch: Option<ReplicaId>,
    /// docs/spec/mutations/admission.yaml, Partitioned, Unbound
    lane: Lane,
    /// docs/spec/sync/remote.yaml, Batched
    dropped: Vec<SessionRequestSeqNumber>,
    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) answered: u64,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    held: Option<Held>,
    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    watch: super::held::Watch,
    /// docs/spec/sync/peers.yaml, Return
    pub(crate) shared: Option<u64>,
    /// docs/spec/mutations/admission.yaml, Asked
    pub(crate) asked: Option<u64>,
    /// docs/spec/mutations/admission.yaml, Asked
    unasked: Option<u64>,
    /// docs/spec/sync/peers.yaml, Status
    placed: Vec<storage::PlacedHeld>,
    /// docs/spec/sync/peers.yaml, Dropped
    left: Vec<storage::LeftHeld>,
    /// docs/spec/sync/peers.yaml, Enrolled
    pub(crate) followed: Vec<String>,
    /// docs/spec/sync/remote.yaml, Keyless
    pub(crate) keys: Keys,
    /// docs/spec/storage/outbox.md, Hidden
    stall: Stall,
    /// docs/spec/fields/sequencer.yaml, Lag
    gone: BTreeSet<String>,
}

/// docs/spec/sync/remote.yaml, Batched; docs/spec/sync/reclaim.yaml, Rotate
#[derive(Default)]
enum Bound {
    #[default]
    Unloaded,
    Rotated,
    Loaded(ReplicaId),
}

impl PushLane {
    /// docs/spec/sync/reset.md, Held; docs/spec/sync/push.yaml, Lost
    pub(crate) fn resend(&mut self, session: &mut Session) -> RemoteResult<()> {
        if let Some(request) = session.resend()?
            && let Some(call) = self.call.as_mut()
        {
            call.request = request;
        }
        Ok(())
    }

    /// docs/spec/sync/push.yaml, Resent; docs/spec/sync/reset.md, Held
    pub(crate) fn held(&mut self, session: &mut Session) {
        self.resent.held();
        session.base.rejoin();
    }

    /// docs/spec/sync/push.yaml, Resent
    pub(crate) fn alone(&self, session: &mut Session) -> RemoteResult<()> {
        let sends = (self.resent.through())
            .is_some_and(|through| self.shared.is_none_or(|below| through < below));
        match (sends, session.base.alone()) {
            (true, false) => session.leave()?,
            (false, true) => session.base.rejoin(),
            (true, true) | (false, false) => {}
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub(crate) fn resealing(&self) -> Option<(&str, &[crate::push::Reseal])> {
        match &self.resent {
            Resent::Unloaded {
                mutation, named, ..
            } => Some((mutation, named)),
            Resent::Piped
            | Resent::Alone { .. }
            | Resent::Stubbed { .. }
            | Resent::Unfiled { .. }
            | Resent::Reasked { .. }
            | Resent::Prepared { .. }
            | Resent::Isolated { .. }
            | Resent::Named { .. }
            | Resent::Ended => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub(crate) fn resealed(&mut self, mutation_id: &str) {
        let Resent::Unloaded {
            counter,
            mutation,
            named,
        } = &mut self.resent
        else {
            return;
        };
        if mutation != mutation_id {
            return;
        }
        let (counter, named) = (*counter, std::mem::take(named));
        let (_, effects) = self.resent.outcome().step(Event::Resealed);
        if effects.iter().any(|effect| effect == Effect::Resend) {
            self.resent = Resent::Named { counter, named };
        }
    }

    /// docs/spec/fields/sequencer.yaml, Lag; docs/spec/sync/status.yaml, Idle
    pub(crate) fn lagging(
        &mut self,
        session: &Session,
        seats: &super::rows::Seats,
    ) -> RemoteResult<usize> {
        let lagging = self.lags(session, seats);
        // docs/spec/storage/end.md, Failed
        if lagging.is_err()
            && let Some(held) = self.held.as_mut()
        {
            held.unlag();
        }
        lagging
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    fn lags(&mut self, session: &Session, seats: &super::rows::Seats) -> RemoteResult<usize> {
        let Some(held) = self.held.as_mut() else {
            return Ok(0);
        };
        let mut moved = Vec::new();
        if held.lagging() > 0 || !self.gone.is_empty() {
            let (stood, fell) = session
                .store
                .step(Partition, |store| Ok(store.fields().fallen()?))?
                .into_iter()
                .partition(|name| self.gone.contains(name));
            held.fell(fell);
            moved = stood;
        }
        moved.extend(held.lag_moved());
        moved.sort_unstable();
        moved.dedup();
        let mut lags = Vec::new();
        for name in moved {
            let followed = self.watch.followed(&name);
            if held.trails(&name) && followed
                || held.lags(&name) && (followed || self.watch.listed(&name, seats))
            {
                lags.push(name);
            } else {
                held.lag(&name, false);
                self.gone.remove(&name);
            }
        }
        if !lags.is_empty() {
            let standing = session
                .store
                .step(Partition, |store| Ok(store.fields().standing(&lags)?))?;
            for (name, stands) in lags.into_iter().zip(standing) {
                held.lag(&name, stands);
                if stands {
                    self.gone.remove(&name);
                } else {
                    self.gone.insert(name);
                }
            }
        }
        Ok(held.lagging())
    }

    /// docs/spec/sync/hosted.yaml, Resolved
    pub(crate) fn trailing(&self) -> bool {
        (self.held.as_ref()).is_some_and(|held| held.trailing(&|name| self.watch.followed(name)))
    }

    #[cfg(feature = "counters")]
    pub(crate) fn reads(&self) -> usize {
        self.watch.count()
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/reclaim.yaml, Taken
    #[cfg(feature = "counters")]
    pub(crate) const fn remint(&mut self) {
        self.taken = Some(0);
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) fn follows(&self) -> usize {
        self.watch.follows()
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/reclaim.yaml, Sealed
    #[cfg(feature = "counters")]
    pub(crate) fn smuggle(&mut self, id: [u8; 16]) {
        self.smuggled.push(storage::Replica { id, key: None });
    }

    #[cfg(feature = "counters")]
    pub(crate) fn transitions(&self) -> u64 {
        self.watch.transitions
    }

    #[cfg(feature = "counters")]
    pub(crate) fn walked(&self) -> u64 {
        self.held.as_ref().map_or_default(|held| held.counts.walked)
    }

    #[cfg(feature = "counters")]
    pub(crate) fn deferred(&self) -> (u64, usize) {
        self.held
            .as_ref()
            .map_or_default(|held| (held.counts.deferred, held.deferring().len()))
    }

    #[cfg(feature = "counters")]
    pub(crate) fn stall(&self) -> String {
        let call = self.call.as_ref().map_or_else(
            || "none".to_owned(),
            |call| {
                format!(
                    "sent={} answered={} answers={}",
                    call.sent.len(),
                    matches!(call.reply, Reply::Answered(..)),
                    match &call.reply {
                        Reply::Read { answers, .. } => answers.len(),
                        Reply::Wire | Reply::Answered(..) | Reply::Rolled(_) => 0,
                    }
                )
            },
        );
        format!(
            "call[{call}] reclaimed={} lane={:?}",
            self.reclaimed.is_some(),
            self.lane
        )
    }

    /// docs/spec/mutations/admission.yaml, Unbound
    pub(crate) fn rebind(&mut self) {
        self.lane = Lane::Row;
        self.keys = Keys::Free;
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(crate) fn spend(
        &mut self,
        session: &Session,
        newest: Option<u64>,
        answered: &dyn Fn(u64) -> bool,
    ) -> RemoteResult<bool> {
        self.watch.spend(session, newest, answered)
    }

    /// docs/spec/sync/remote.yaml, Settled
    pub(crate) fn answered(&mut self, result: FunctionResult, at: Option<Timestamp>) {
        if let Some(call) = self.call.as_mut()
            && let Reply::Wire = call.reply
        {
            call.reply = Reply::Answered(result, at);
        }
    }

    /// docs/spec/sync/push.yaml, Lost
    pub(crate) fn reopened(&mut self, session: &mut Session) {
        for request in self.dropped.drain(..) {
            session.base.forget(request);
        }
        if let Some(Lost { limit, request }) = session.lost.take() {
            self.lost(session, &limit, request);
        }
    }

    /// docs/spec/sync/push.yaml, Lost
    fn lost(&mut self, session: &mut Session, limit: &str, request: SessionRequestSeqNumber) {
        let Some(call) = self.call.as_mut().filter(|call| {
            call.request == request
                && matches!(call.reply, Reply::Wire)
                && call.sent.front().is_some()
        }) else {
            return;
        };
        session.base.forget(request);
        session.ops.answered(request);
        call.reply = Reply::Answered(
            FunctionResult::ErrorMessage(format!(
                "{limit}: the deployment closed the socket as the call crossed a Convex limit"
            )),
            None,
        );
    }

    /// docs/spec/sync/replication.yaml, Unaccepted
    pub(crate) fn forget(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let Some(held) = self.call.as_ref().map(|call| call.held) else {
            return Ok(());
        };
        told(tick, self.held_answer(session, held, Answer::Kept)?);
        let Some(call) = self.call.take() else {
            return Ok(());
        };
        session.ops.answered(call.request);
        session.ops.unhold_push();
        if session.base.handed(call.request) {
            self.dropped.push(call.request);
        } else {
            session.base.forget(call.request);
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    fn held_of<'h>(
        (slot, gone, watch): (
            &'h mut Option<Held>,
            &mut BTreeSet<String>,
            &mut super::held::Watch,
        ),
        session: &Session,
        writer: Writer,
        tick: &mut RemoteTick,
    ) -> RemoteResult<(&'h mut Held, HeldCall)> {
        if slot.is_some() {
            Self::took(watch, session)?;
        }
        let held = Self::resumed((slot, gone), session, writer, tick)?;
        let bound = HeldCall::new(value::Hex::encode(&writer.0), true, Vec::new());
        Ok((held, bound))
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    fn took(watch: &mut super::held::Watch, session: &Session) -> RemoteResult<()> {
        let hosted = session.store.step(Partition, |store| {
            watch.granted.extend(store.fields().granted()?);
            watch
                .granted
                .iter()
                .map(|(table, row)| hosted_id_of(store, table, row))
                .collect::<RemoteResult<Vec<_>>>()
        })?;
        watch.handed(hosted);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/sync/push.yaml, Lost
    // docs/spec/sync/peers.yaml, Placed, Ranked; docs/spec/sync/reclaim.yaml, Rotate
    fn resumed<'h>(
        (slot, gone): (&'h mut Option<Held>, &mut BTreeSet<String>),
        session: &Session,
        writer: Writer,
        tick: &mut RemoteTick,
    ) -> RemoteResult<&'h mut Held> {
        if slot.as_ref().is_none_or(|held| held.writer != writer) {
            let retaken = session
                .store
                .step(Partition, |store| Ok(store.replica().retake()?))?;
            told(tick, (Vec::new(), retaken.written));
            *slot = None;
            gone.clear();
        }
        match slot {
            Some(held) => Ok(held),
            None => Ok(slot.insert(Self::stored(session, writer)?)),
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/sync/push.yaml, Lost
    // docs/spec/sync/peers.yaml, Placed, Ranked
    fn stored(session: &Session, writer: Writer) -> RemoteResult<Held> {
        let ts = u64::try_from(session.base.version().ts.nanos()).unwrap_or(0);
        session.store.step(Partition, |store| {
            let ((minted, unsent, placed, left), _) = store.fields().held(&[], |holds| {
                let (mut minted, mut unsent) = (Vec::new(), Vec::new());
                let (mut placed, mut left) = (Vec::new(), Vec::new());
                for (name, field) in &holds.fields {
                    for (dot, writer) in field.placed() {
                        placed.push(storage::PlacedHeld {
                            field: name.clone(),
                            dot,
                            writer,
                        });
                    }
                    for dot in field.decided() {
                        left.push(storage::LeftHeld {
                            field: name.clone(),
                            dot,
                            landed: true,
                        });
                    }
                    let mut local = false;
                    for record in field.recorded() {
                        if record.stage.phase() == storage::held::Phase::Local {
                            local = true;
                            continue;
                        }
                        minted.push(Resumed {
                            name: name.clone(),
                            counter: record.counter,
                            writer: record.writer,
                            answered: record.stage.answered(),
                            retracted: record.stage.retracted(),
                        });
                    }
                    if local {
                        unsent.push(name.clone());
                    }
                }
                Ok((minted, unsent, placed, left))
            })?;
            let lost: BTreeSet<String> = minted
                .iter()
                .filter(|record| !record.answered)
                .map(|record| record.name.clone())
                .collect();
            if !lost.is_empty() {
                let names: Vec<String> = lost.into_iter().collect();
                store.fields().held(&names, |holds| {
                    for record in minted.iter().filter(|record| !record.answered) {
                        if let Some(field) = holds.fields.get_mut(&record.name) {
                            field.keep(record.counter);
                        }
                    }
                    Ok(())
                })?;
            }
            let mut held = Held::resume(writer, &minted, placed, (left, ts));
            for name in &unsent {
                held.hold(name);
            }
            Ok(held)
        })
    }

    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    pub(crate) fn held_turn(
        &mut self,
        session: &mut Session,
        paged: &mut super::held::Paged,
        tick: &mut RemoteTick,
        seats: &mut super::rows::Seats,
    ) -> RemoteResult<()> {
        let Some(replica) = ReplicaId::decode(session.store.replica()?) else {
            return Ok(());
        };
        let writer = replica.writer();
        let held = Self::resumed((&mut self.held, &mut self.gone), session, writer, tick)?;
        for name in self.followed.drain(..) {
            held.hold(&name);
        }
        Self::took(&mut self.watch, session)?;
        if !self.placed.is_empty() {
            held.placed(std::mem::take(&mut self.placed));
        }
        if !self.left.is_empty() {
            let ts = u64::try_from(session.base.version().ts.nanos()).unwrap_or(0);
            held.left(std::mem::take(&mut self.left), ts);
        }
        let transitions = self.watch.transitions;
        let turned = self.watch.turn(session, held, paged, tick, seats);
        if self.watch.transitions != transitions && matches!(self.keys, Keys::Keyless { .. }) {
            self.keys = Keys::Keyed;
        }
        #[cfg(feature = "counters")]
        if self.watch.transitions != transitions {
            crate::keyless(false);
        }
        turned
    }

    /// docs/spec/sync/reset.md, Denied; docs/spec/fields/log.yaml, Unshown
    fn refused(
        session: &Session,
        tick: &mut RemoteTick,
        names: &[String],
        refuse: &mut dyn FnMut(&mut crate::held::Fields) -> RemoteResult<Vec<Settled>>,
    ) -> RemoteResult<()> {
        let taken = session.store.step(Partition, |store| {
            Ok(store.fields().settled(names, |holds| {
                let settled = refuse(&mut holds.fields).map_err(storage::StorageError::from)?;
                let rejected = super::held::rejected(&settled, None);
                Ok((settled, rejected))
            })?)
        })?;
        told(tick, taken);
        Ok(())
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/remote.yaml, Keyless
    pub(crate) fn unhanded(&mut self) -> RemoteResult<Option<super::held::Unhanded<'_>>> {
        let Keys::Keyless { field, .. } = &self.keys else {
            return Ok(None);
        };
        self.watch.unhanded(field)
    }

    /// docs/spec/fields/log.yaml, Unshown
    pub(crate) fn unshown(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        row: &super::rows::Seat,
    ) -> RemoteResult<()> {
        let names = self.watch.fields_of(row);
        let writer = session.replica()?.writer();
        let held = Self::resumed((&mut self.held, &mut self.gone), session, writer, tick)?;
        Self::refused(session, tick, &names, &mut |fields| {
            held.unshown(fields, &names)
        })?;
        self.keys = Keys::Keyed;
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    pub(crate) fn withholding(&self) -> bool {
        self.watch.withholding()
    }

    /// docs/spec/sync/peers.yaml, Status
    pub(crate) fn place(&mut self, held: Vec<storage::PlacedHeld>) {
        for placed in &held {
            self.watch.rejoin(&placed.field);
        }
        self.placed.extend(held);
    }

    /// docs/spec/sync/peers.yaml, Dropped
    pub(crate) fn leave(&mut self, left: Vec<storage::LeftHeld>) {
        for gone in &left {
            self.watch.rejoin(&gone.field);
        }
        self.left.extend(left);
    }

    /// docs/spec/fields/log.yaml, Prepared; docs/spec/sync/remote.yaml, Batched
    fn held_answer(
        &mut self,
        session: &Session,
        carried: bool,
        answer: Answer,
    ) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut().filter(|held| carried && held.busy()) else {
            return Ok(Taken::default());
        };
        Self::took(&mut self.watch, session)?;
        let heard = session
            .store
            .step(Partition, |store| Ok(store.fields().heard()?))?;
        let names = held.calling(&answer, heard);
        let ((settled, delta), written) = session.store.step(Partition, |store| {
            Ok(store.fields().settled(&names, |holds| {
                let answered = held
                    .answer(&mut holds.fields, answer, heard)
                    .map_err(storage::StorageError::from)?;
                let rejected = super::held::rejected(&answered.0, None);
                Ok((answered, rejected))
            })?)
        })?;
        held.apply(delta);
        Ok((settled, written))
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub(super) fn held_retract(&mut self, session: &Session, through: u64) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut() else {
            return Ok(Taken::default());
        };
        if !held.retracts(through) {
            return Ok(Taken::default());
        }
        Self::took(&mut self.watch, session)?;
        let names = held.retracted(through);
        let (retracted, written) = session.store.step(Partition, |store| {
            Ok(store.fields().held(&names, |holds| {
                held.retract(&mut holds.fields, through)
                    .map_err(storage::StorageError::from)
            })?)
        })?;
        held.unpend(retracted);
        Ok((Vec::new(), written))
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn held_heard(&mut self, session: &Session) -> RemoteResult<Taken> {
        let Some(held) = self.held.as_mut() else {
            return Ok(Taken::default());
        };
        Self::took(&mut self.watch, session)?;
        let deferring = held.deferring();
        if deferring.is_empty() {
            return Ok(Taken::default());
        }
        let heard = session
            .store
            .step(Partition, |store| Ok(store.fields().heard()?))?;
        let ((settled, delta), written) = session.store.step(Partition, |store| {
            Ok(store.fields().settled(&deferring, |holds| {
                let heard = held
                    .hear(&mut holds.fields, heard)
                    .map_err(storage::StorageError::from)?;
                let rejected = super::held::rejected(&heard.0, None);
                Ok((heard, rejected))
            })?)
        })?;
        held.apply(delta);
        Ok((settled, written))
    }

    /// docs/spec/sync/reset.md, Denied
    pub(crate) fn denied(
        &mut self,
        session: &Session,
        result: Option<&FunctionResult>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let denied = Session::denied(result)?;
        if denied.is_empty() {
            return Ok(());
        }
        let Some(replica) = ReplicaId::decode(session.store.replica()?) else {
            return Ok(());
        };
        let (held, _) = Self::held_of(
            (&mut self.held, &mut self.gone, &mut self.watch),
            session,
            replica.writer(),
            tick,
        )?;
        let named = session.store.step(Partition, |store| {
            let (places, _) = store.fields().held(&[], |holds| {
                Ok(holds
                    .places
                    .iter()
                    .map(|(name, place)| (name.clone(), place.clone()))
                    .collect::<Vec<_>>())
            })?;
            let mut named = HashMap::with_capacity(places.len());
            for (name, place) in places {
                let row = hosted_id_of(store, &place.table, &place.row)?
                    .unwrap_or_else(|| place.row.clone());
                named.insert(storage::reference(&place.table, &row, &place.name), name);
            }
            Ok(named)
        })?;
        let (records, logged): (Vec<_>, Vec<_>) = denied
            .into_iter()
            .partition(|(field, ..)| named.contains_key(field));
        let records: Vec<(String, i64, Code, Writer)> = records
            .into_iter()
            .filter_map(|(field, counter, code, writer)| {
                Some((named.get(&field)?.clone(), counter, code, writer))
            })
            .collect();
        if !records.is_empty() {
            let mut fields: Vec<String> = records.iter().map(|(name, ..)| name.clone()).collect();
            fields.sort_unstable();
            fields.dedup();
            Self::refused(session, tick, &fields, &mut |fields| {
                held.denied(fields, &records)
            })?;
        }
        let logged: Vec<(Writer, String, u64, storage::Rejection)> = logged
            .into_iter()
            .filter_map(|(field, counter, code, writer)| {
                Some((
                    writer,
                    field,
                    u64::try_from(counter).ok()?,
                    code.rejection(),
                ))
            })
            .collect();
        if !logged.is_empty() {
            let (committed, kept) = session
                .store
                .step(Partition, |store| Ok(store.fields().denied(&logged)?))?;
            for commit in &committed {
                tick.committed(commit);
            }
            tick.revisions(kept, crate::Retained::Archive);
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Taken
    fn rotated(&mut self, session: &Session, tick: &mut RemoteTick) -> RemoteResult<()> {
        let writer = session.replica()?.writer();
        Self::held_of(
            (&mut self.held, &mut self.gone, &mut self.watch),
            session,
            writer,
            tick,
        )?;
        told(tick, self.held_heard(session)?);
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(crate) fn inflight(&self) -> usize {
        self.call.as_ref().map_or_default(|call| call.sent.len())
    }

    /// docs/spec/sync/push.yaml, Lost
    #[expect(
        clippy::too_many_lines,
        reason = "each answer's outcome taken up in counter order, one effect at a time"
    )]
    pub(crate) fn settle(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        #[cfg(feature = "counters")]
        let _dispatch = storage::Phase::enter("dispatch");
        if !self.receive(session, tick)? {
            return Ok(());
        }
        let Some(call) = self.call.as_mut() else {
            return Ok(());
        };
        let Reply::Read {
            at: committed_at, ..
        } = call.reply
        else {
            return Ok(());
        };
        let hosted_ms = session.clock.monotonic_ms().saturating_sub(call.sent_at);
        tick.push_hosted_ms_max = tick.push_hosted_ms_max.max(hosted_ms);
        let fences = session.store.step(Partition, |store| {
            let wal = store.wal();
            Ok((wal.fences()?, wal.begun()?))
        })?;
        let mut first = call.carried == call.sent.len();
        'answers: while let Reply::Read { answers, .. } = &mut call.reply
            && let Some(answer) = answers.front_mut()
        {
            let Some((sent, entry)) = call.sent.front() else {
                break;
            };
            let wire = sent.counter;
            // docs/spec/mutations/admission.yaml, Counter
            let gap = first
                && i64::try_from(wire).is_ok_and(|counter| counter > answer.ready_through + 1);
            let (_, effects) =
                State::Wire(entry, Wire::Answered(answer.outcome)).step(Event::Deliver { gap });
            for effect in effects.iter() {
                let settled = match effect {
                    Effect::Apply(verdict) => Ok(verdict),
                    Effect::Archive(code) => Err(code),
                    Effect::Reclaim => {
                        let through = u64::try_from(answer.ready_through).unwrap_or(0);
                        call.reclaimed = call.reclaimed.max(Some(through));
                        continue;
                    }
                    Effect::Remint => {
                        self.taken = Some(self.taken.map_or(wire, |at| at.min(wire)));
                        continue;
                    }
                    // docs/spec/sync/push.yaml, Resent
                    Effect::Reask => {
                        self.resent = Resent::Reasked { counter: wire };
                        continue;
                    }
                    Effect::Unask => {
                        if matches!(self.resent, Resent::Reasked { counter } if counter == wire) {
                            self.resent = Resent::Piped;
                        }
                        self.unasked = Some(self.unasked.map_or(wire, |at| at.min(wire)));
                        continue;
                    }
                    Effect::Unbind => {
                        self.lane = call.unbound;
                        continue;
                    }
                    Effect::Reclock => {
                        let clock = answer.clock.unwrap_or(0);
                        session.store.step(Partition, move |store| {
                            Ok(store.fields().reclock(wire, clock)?)
                        })?;
                        self.answered = self.answered.wrapping_add(1);
                        self.keys.settled();
                        #[cfg(feature = "counters")]
                        crate::keyless(false);
                        continue;
                    }
                    // docs/spec/mutations/admission.yaml, Counter
                    Effect::Resend | Effect::File => {
                        break 'answers;
                    }
                    Effect::Forget => return Err(RemoteError::Epoch),
                    // docs/spec/sync/push.yaml, Resent
                    Effect::Prepare => {
                        self.resent = Resent::Prepared { counter: wire };
                        let last = session
                            .store
                            .step(Partition, |store| Ok(store.remote().envelope().last()?))?;
                        self.behind
                            .stale(sent, last.map_or(sent.commit_seq, |(seq, _)| seq));
                        break 'answers;
                    }
                    // docs/spec/sync/keys.yaml, Resealed
                    Effect::Reseal => {
                        self.resent = Resent::Unloaded {
                            counter: wire,
                            mutation: sent.mutation_id.clone(),
                            named: std::mem::take(&mut answer.reseal),
                        };
                        break 'answers;
                    }
                    _ => continue,
                };
                // docs/spec/sync/push.yaml, Lost
                let committed_at = answer.at.or(committed_at);
                let mut verdicts = self
                    .held
                    .as_ref()
                    .filter(|held| call.held && held.busy() && !sent.held.is_empty())
                    .map(|held| Verdicts {
                        held,
                        ts: committed_at
                            .map_or_default(|at| u64::try_from(at.nanos()).unwrap_or(0)),
                        pending: held_verdicts(sent, answer, settled.err()),
                        settled: Vec::new(),
                        decided: crate::held::Decided::default(),
                        data: answer.data.as_ref().map(Arc::clone),
                    });
                let written = Settlement {
                    envelope: sent,
                    answer,
                    settled,
                    hosted_ms,
                    committed_at,
                }
                .write(
                    session,
                    verdicts
                        .as_mut()
                        .map(|verdicts| verdicts as &mut dyn storage::RemoteVerdicts),
                    tick,
                );
                let (settled, decided) =
                    verdicts.map_or_default(|verdicts| (verdicts.settled, verdicts.decided));
                let (answered, unkeyed) = written?;
                self.answered = self.answered.wrapping_add(1);
                self.keys.settled();
                #[cfg(feature = "counters")]
                crate::keyless(false);
                if let Some(held) = self.held.as_mut() {
                    held.decide(decided);
                    held.respelled(unkeyed);
                }
                told(tick, (settled, answered));
            }
            first = false;
            self.resent.answered(wire);
            self.behind.answered(sent.commit_seq);
            if !call.retired {
                self.answers.settled(fences, wire);
            }
            call.sent.pop();
            answers.pop_front();
        }
        #[cfg(feature = "counters")]
        if call.held && crate::CUT.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.call = None;
            return Ok(());
        }
        self.ended(session, tick, committed_at)
    }

    /// docs/spec/sync/remote.yaml, Settled
    fn ended(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        committed_at: Option<Timestamp>,
    ) -> RemoteResult<()> {
        if let Some(call) = &mut self.call
            && !call.grants.is_empty()
        {
            session.store.step(Partition, |store| {
                Ok(store.fields().grants(&call.grants)?)
            })?;
            call.grants.clear();
        }
        if self.held.is_some() {
            Self::took(&mut self.watch, session)?;
        }
        if let Some(call) = &self.call
            && call.held
        {
            let verdicts = call
                .sent
                .iter()
                .flat_map(|envelope| envelope.held.iter().map(|_| Verdict::NotRun))
                .collect();
            let ts = committed_at.map_or_default(|at| u64::try_from(at.nanos()).unwrap_or(0));
            let chunks = match self.held.as_ref() {
                Some(held) => self.watch.landed(held, &call.landed)?,
                None => Vec::new(),
            };
            told(
                tick,
                self.held_answer(
                    session,
                    true,
                    Answer::Ran {
                        ts,
                        verdicts,
                        chunks,
                    },
                )?,
            );
        } else {
            told(tick, self.held_heard(session)?);
        }
        // docs/spec/sync/reclaim.yaml, Sealed; docs/spec/mutations/admission.yaml, Unbound
        if let Some(call) = &self.call
            && !call.sealing.is_empty()
            && self.lane == Lane::Row
        {
            let sealing: Vec<[u8; 16]> = call.sealing.iter().map(|replica| replica.id).collect();
            session
                .store
                .step(Partition, |store| Ok(store.replica().sealed(&sealing)?))?;
        }
        // docs/spec/storage/end.md, Failed
        if let Some(through) = self.call.as_ref().and_then(|call| call.reclaimed) {
            session.store.step(Partition, move |store| {
                Ok(store.fields().reclaimed(through)?)
            })?;
            self.reclaimed = self.reclaimed.max(Some(through));
        }
        self.retry = super::ops::Retry::Clear;
        self.call = None;
        Ok(())
    }

    /// docs/spec/sync/push.yaml, Untyped
    fn stated(thrown: &FunctionResult, error: &RemoteError) -> String {
        let FunctionResult::ConvexError(thrown) = thrown else {
            return error.to_string();
        };
        let named = |field: &str| thrown.data.get(field).and_then(value::Value::as_str);
        match (named("code"), named("message")) {
            (Some(code), Some(message)) => format!("{code}: {message}"),
            (Some(text), None) | (None, Some(text)) => text.to_owned(),
            (None, None) => thrown.message.clone(),
        }
    }

    fn rolled(
        call: &Call,
        resent: &mut Resent,
        tick: &mut RemoteTick,
        failed: &FunctionResult,
    ) -> RemoteResult<Answer> {
        // docs/spec/fields/log.yaml, Hold
        if call.held && !call.whole && unread(failed) {
            return Ok(Answer::Unread);
        }
        if call.held && rekeyed(failed) {
            return Ok(Answer::Rekeyed);
        }
        // docs/spec/sync/push.yaml, Refused
        if let FunctionResult::ConvexError(thrown) = failed
            && let Some(error) = thrown.data.get("embeddedFailed")
            && let Some((record, went)) = call.sent.records.front()
            && resent.failed(record, *went, error)
        {
            return Ok(Answer::Kept);
        }
        // docs/spec/sync/push.yaml, Untyped
        let message = match failed {
            FunctionResult::ErrorMessage(message) => message.clone(),
            thrown => {
                let error = function_result_error(WIRE_ENDPOINT_PUSH, thrown);
                if !matches!(error, RemoteError::Protocol(_)) {
                    return Err(error);
                }
                Self::stated(thrown, &error)
            }
        };
        let reason = crate::tick::bounded_cause(&message);
        let line = format!("{WIRE_ENDPOINT_PUSH} failed: {reason}");
        if let Some((front, entry)) = call.sent.front()
            && !resent.untyped(front, entry, &reason)
        {
            return Err(refused(failed));
        }
        tick.push_error(line);
        Ok(Answer::Kept)
    }

    /// docs/spec/sync/push.yaml, Untyped; docs/spec/fields/log.yaml, Hold, Flipped
    fn unrun(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        answer: Answer,
    ) -> RemoteResult<bool> {
        let Some(call) = self.call.as_mut() else {
            return Ok(false);
        };
        call.reply = Reply::Rolled(answer.clone());
        let carried = call.held;
        told(tick, self.held_answer(session, carried, answer)?);
        self.call = None;
        Ok(false)
    }

    /// docs/spec/sync/remote.yaml, Settled
    fn receive(&mut self, session: &Session, tick: &mut RemoteTick) -> RemoteResult<bool> {
        let Some(call) = self.call.as_mut() else {
            return Ok(false);
        };
        let (result, committed_at) = match std::mem::replace(&mut call.reply, Reply::Wire) {
            Reply::Wire => return Ok(false),
            read @ Reply::Read { .. } => {
                call.reply = read;
                return Ok(true);
            }
            Reply::Rolled(answer) => return self.unrun(session, tick, answer),
            Reply::Answered(result, at) => (result, at),
        };
        let value = match result {
            FunctionResult::Value(value) => value,
            // docs/spec/sync/push.yaml, Answered
            FunctionResult::ConvexError(thrown) if answered(&thrown).is_some() => {
                Returned::written(answered(&thrown).unwrap_or(&value::Value::Null))
            }
            // docs/spec/sync/push.yaml, Untyped
            failed => {
                let answer = Self::rolled(call, &mut self.resent, tick, &failed)?;
                if call.sent.front().is_none() {
                    self.retry = super::ops::Retry::Backoff;
                }
                return self.unrun(session, tick, answer);
            }
        };
        self.committed_at = committed_at.or(self.committed_at);
        let PushAnswer {
            answers,
            landed,
            grants,
            unbound,
            trace,
        } = RecordAnswer::decode_push(&value, call.sent.iter())?;
        tick.hosted.push(trace);
        // docs/spec/mutations/admission.yaml, Partitioned
        if unbound {
            self.lane = call.unbound;
        } else if call.unbound == Lane::Stopped && self.lane == Lane::Named {
            self.lane = Lane::Row;
        }
        call.landed = landed;
        call.grants = grants;
        call.reply = Reply::Read {
            answers: answers.into(),
            at: committed_at,
        };
        Ok(true)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate, Taken
    fn reclaim(&mut self, session: &Session, tick: &mut RemoteTick) -> RemoteResult<()> {
        self.reclaimed = session
            .store
            .step(Partition, |store| Ok(store.fields().reclaim()?))?;
        let key = session.replica()?.replica().key;
        let through = match (self.reclaimed, self.taken) {
            (_, Some(_)) => None,
            (Some(through), None) => Some(through),
            (None, None) => return Ok(()),
        };
        let rotated = session.store.step(Partition, move |store| {
            let front = store.remote().envelope().after(None)?;
            if let Some(through) = through
                && let Some(front) = front
                && front.push.counter <= through
            {
                return Ok(None);
            }
            Ok(Some(store.replica().rotate(key)?))
        })?;
        let Some(storage::Rotated {
            replica: fresh,
            unkeyed,
            written,
        }) = rotated
        else {
            return Ok(());
        };
        told(tick, (Vec::new(), written));
        self.taken = None;
        if let Some(held) = self.held.as_mut() {
            held.rotate(fresh.writer());
            held.respelled(unkeyed);
        }
        self.resent.moved(Event::Rotate);
        self.behind = Behind::Level;
        self.reclaimed = None;
        self.acked = None;
        self.answers = Answers::default();
        self.bound = Bound::Rotated;
        self.unasked = None;
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn load(&mut self, session: &Session) -> RemoteResult<()> {
        let replica = session.replica()?;
        if matches!(&self.bound, Bound::Loaded(loaded) if *loaded == replica) {
            return Ok(());
        }
        self.resent.moved(Event::Replay);
        self.behind = Behind::Level;
        let (reclaimed, answered, begun) = session.store.step(Partition, |store| {
            Ok((
                store.fields().reclaim()?,
                store.fields().acked()?,
                store.wal().begun()?,
            ))
        })?;
        self.reclaimed = reclaimed;
        self.acked = None;
        self.answers = Answers {
            fenced: None,
            unfenced: answered.map(|wire| (begun, wire)).into_iter().collect(),
        };
        self.bound = Bound::Loaded(replica);
        self.synced = Synced::default();
        Ok(())
    }

    fn name(&mut self, session: &Session) -> RemoteResult<()> {
        let fences = session
            .store
            .step(Partition, |store| Ok(store.wal().fences()?))?;
        self.answers.fence(fences);
        self.acked = self.answers.fenced;
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn owed(&self, uploading: bool, liftable: bool) -> bool {
        self.lane != Lane::Stopped
            && !self.retry.waiting()
            && match self.stall {
                Stall::Owed => true,
                Stall::Upload => uploading,
                Stall::Keys => liftable,
            }
    }

    /// docs/spec/storage/durability.md, Sent
    pub(crate) const fn syncing(&self) -> bool {
        self.synced.asked.is_some()
    }

    /// docs/spec/storage/durability.md, Sent
    pub(crate) fn synced(&self, session: &Session) -> RemoteResult<bool> {
        self.synced.returned(session)
    }

    /// docs/spec/storage/durability.md, Sent
    fn follow(&mut self, session: &mut Session) -> RemoteResult<()> {
        self.synced.take(session)?;
        if self.syncing() || !session.open() {
            return Ok(());
        }
        let Some(sent) = self.call.as_ref().and_then(|call| call.sent.through()) else {
            return Ok(());
        };
        if !self.synced.holds(sent.saturating_add(1)) && Self::trails(session, sent)? {
            self.synced.ask(session)?;
        }
        Ok(())
    }

    /// docs/spec/storage/durability.md, Sent
    fn trails(session: &Session, sent: i64) -> RemoteResult<bool> {
        session.store.step(Partition, |store| {
            Ok(store.wal().committed()? > sent && store.remote().envelope().follows(sent)?)
        })
    }

    /// docs/spec/storage/durability.md, Marker, Sent
    fn sends(&mut self, session: &Session) -> RemoteResult<bool> {
        let sends = session.store.step(Partition, |store| {
            let armed = store.replica().armed()?;
            if armed && self.synced.holds(store.wal().committed()?) {
                return Ok(true);
            }
            let front = store.remote().envelope().front()?;
            Ok(front.is_none_or(|front| armed && self.synced.holds(front)))
        })?;
        if !sends {
            self.synced.ask(session)?;
        }
        Ok(sends)
    }

    /// docs/spec/sync/push.yaml, Durable
    fn names(&mut self, session: &Session, sent: i64) -> RemoteResult<()> {
        if self.answers.unnamed(self.acked) > 0 && Self::trails(session, sent)? {
            self.synced.ask(session)?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn limit(&self, failed: &Resent, retired: bool) -> Limit {
        if retired {
            return Limit {
                through: failed.through(),
                below: self.shared,
                asked: None,
                synced: self.synced.through,
            };
        }
        Limit {
            through: [self.reclaimed, failed.through()]
                .into_iter()
                .flatten()
                .min(),
            below: self.shared,
            asked: [self.asked, self.unasked].into_iter().flatten().min(),
            synced: self.synced.through,
        }
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn due(&mut self, session: &mut Session, tick: &mut RemoteTick) -> RemoteResult<bool> {
        #[cfg(feature = "counters")]
        if matches!(self.keys, Keys::Keyless { .. }) {
            crate::KEYLESS.with_borrow_mut(|keyless| keyless.read += 1);
        }
        if !matches!(self.bound, Bound::Rotated) {
            self.load(session)?;
            self.reclaim(session, tick)?;
        }
        if let Bound::Rotated = self.bound {
            session
                .store
                .step(Partition, |store| Ok(store.wal().fence_write()?))?;
            self.rotated(session, tick)?;
            session.follow(false)?;
            self.load(session)?;
        }
        let queued = session
            .store
            .step(Partition, |store| Ok(store.remote().pending().read()?))?
            .mutations
            > 0;
        // docs/spec/sync/reclaim.yaml, Sealed
        let sealing = !queued
            && session.store.step(Partition, |store| {
                Ok(!store.replica().retired()?.is_empty())
            })?;
        if !queued && !sealing {
            self.drained();
            self.retry = super::ops::Retry::Clear;
            return Ok(false);
        }
        session.need()?;
        if !session.open() {
            return Ok(false);
        }
        self.name(session)?;
        Ok(true)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one call's parts, measured and then sent in the order the wire carries them"
    )]
    pub(crate) fn dispatch(
        &mut self,
        session: &mut Session,
        rows: &RowsLane,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        #[cfg(feature = "counters")]
        crate::KEYLESS.with_borrow_mut(|keyless| keyless.entered += 1);
        self.stall = Stall::Owed;
        if self.call.is_some() {
            return self.follow(session);
        }
        self.synced.take(session)?;
        if self.syncing()
            || self.lane == Lane::Stopped
            || session.refused()
            || matches!(self.keys, Keys::Keyless { .. })
            || self.awaits(session, rows)?
        {
            return Ok(());
        }
        if self.resealing().is_some() {
            self.stall = Stall::Keys;
            return Ok(());
        }
        // docs/spec/sync/reset.md, Pushed
        let Some(epoch) = session.epoch()? else {
            return Ok(());
        };
        if !self.due(session, tick)? || !self.sends(session)? {
            return Ok(());
        }
        let current_replica = session.replica()?;
        let root = session.root()?;
        let writer = current_replica.writer();
        #[cfg_attr(
            not(feature = "counters"),
            expect(unused_mut, reason = "the harness's sealing")
        )]
        let (replica, retired, mut sealing) = self.batch(session, current_replica)?;
        #[cfg(feature = "counters")]
        sealing.extend_from_slice(&self.smuggled);
        let acknowledged = if retired { None } else { self.acked };
        // docs/spec/mutations/admission.yaml, Partitioned
        let partition = (acknowledged.is_none() || self.lane == Lane::Named)
            .then(|| session.store.partition())
            .transpose()?;
        let failed = self.resent.clone();
        let limit = self.limit(&failed, retired);
        let batch = replica.writer();
        // docs/spec/sync/peers.yaml, Moved
        let moved = session
            .store
            .step(Partition, |store| Ok(store.fields().succeeded()?))?
            .filter(|moved| moved.writer == batch);
        let (held, bound) = Self::held_of(
            (&mut self.held, &mut self.gone, &mut self.watch),
            session,
            writer,
            tick,
        )?;
        let frame = PushCall {
            carried: false,
            epoch: &epoch,
            partition: partition.as_deref(),
            replica: &replica,
            root: &root,
            runtime: &session.config.runtime,
            acked: acknowledged,
            retired: &sealing,
            moved,
            held: Some(&bound),
            asked: Some(Vec::new()),
            records: vec![Json::Raw {
                text: "",
                measured: 0,
            }],
            replayed: retired,
        }
        .measure();
        #[cfg(feature = "counters")]
        crate::KEYLESS.with_borrow_mut(|keyless| keyless.ran += 1);
        let (asked, records, member) = match session.store.step(Partition, |store| {
            Self::next(
                store,
                (writer, batch, held),
                (&session.config.runtime, &session.borne, rows),
                frame,
                (&failed, &self.behind),
                limit,
            )
        })? {
            Next::Hold(stall) => {
                self.stall = stall;
                return Ok(());
            }
            Next::Wait(keys) => {
                self.keys = keys;
                return Ok(());
            }
            // docs/spec/sync/push.yaml, Untyped
            Next::Drained if !sealing.is_empty() && self.retry.waiting() => return Ok(()),
            Next::Drained if !sealing.is_empty() => (Vec::new(), Vec::new(), None),
            Next::Drained => {
                self.drained();
                return Ok(());
            }
            Next::Send {
                asked,
                records,
                held,
            } => {
                #[cfg(feature = "counters")]
                crate::keyless_sent();
                (asked, records, held)
            }
        };
        // docs/spec/sync/reclaim.yaml, Sealed
        if !sealing.is_empty() {
            Self::arm(session)?;
        }
        let member = member
            .map(|plan| plan.send(session, batch, held, self.committed_at))
            .transpose()?;
        tick.push_attempted += asked.len() + records.len();
        // docs/spec/mutations/replay.yaml, Transport
        let function = match records.first() {
            Some(ready) if matches!(ready.went, Entry::Pushed | Entry::Prepared) => {
                protocol::run_function(&ready.envelope.function)?
            }
            _ => protocol::push_function()?,
        };
        let args = PushCall {
            carried: false,
            epoch: &epoch,
            partition: partition.as_deref(),
            replica: &replica,
            root: &root,
            runtime: &session.config.runtime,
            acked: acknowledged,
            retired: &sealing,
            moved: moved.filter(|_| {
                records
                    .first()
                    .is_some_and(|ready| ready.envelope.counter == 0)
            }),
            held: member.as_ref(),
            asked: (!asked.is_empty()).then(|| asked.iter().map(Ready::entry).collect()),
            records: records.iter().map(Ready::entry).collect(),
            replayed: retired,
        }
        .args();
        let request = session.mutation_args(Waiter::Push, function, args)?;
        // docs/spec/sync/push.yaml, Resent
        session.base.carry(request);
        session.borne.fly(records.iter().flat_map(Ready::borne));
        let call = Call::new(
            request,
            (asked, records),
            session.clock.monotonic_ms(),
            member.as_ref(),
            (retired, sealing),
            if partition.is_some() {
                Lane::Stopped
            } else {
                Lane::Named
            },
        );
        let sent = call.sent.through();
        self.call = Some(call);
        match sent {
            Some(sent) => self.names(session, sent),
            None => Ok(()),
        }
    }

    /// docs/spec/sync/peers.yaml, Waited
    fn awaits(&mut self, session: &Session, rows: &RowsLane) -> RemoteResult<bool> {
        let Keys::Unanswered(waited) = &mut self.keys else {
            return Ok(false);
        };
        let stands = session
            .store
            .step(Partition, |store| waited.stands(store, rows))?;
        if !stands {
            self.keys = Keys::Free;
        }
        Ok(stands)
    }

    /// docs/spec/sync/peers.yaml, Waited
    pub(crate) fn released(&mut self, session: &Session, rows: &RowsLane) -> RemoteResult<bool> {
        Ok(matches!(self.keys, Keys::Unanswered(_)) && !self.awaits(session, rows)?)
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn drained(&mut self) {
        self.resent = Resent::default();
        self.behind = Behind::Level;
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/sync/reclaim.yaml, Sealed
    fn arm(session: &mut Session) -> RemoteResult<()> {
        let armed = session.store.step(Partition, |store| {
            let replica = store.replica();
            let armed = replica.arm()?;
            replica.fence()?;
            Ok(armed)
        })?;
        if let Some(sends) = armed {
            session.effects.push(super::Effect::Mark { sends });
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Owners, Sealed
    fn batch(
        &mut self,
        session: &Session,
        current: ReplicaId,
    ) -> RemoteResult<(ReplicaId, bool, Vec<storage::Replica>)> {
        let (front, drained) = Self::front(session)?;
        let retired = front.is_some();
        let replica = front.unwrap_or(current);
        if self.batch.as_ref() != Some(&replica) {
            self.drained();
            self.batch = Some(replica.clone());
        }
        // docs/spec/sync/push.yaml, Resent
        let sealing = if retired || self.resent.through().is_some() {
            Vec::new()
        } else {
            drained
        };
        Ok((replica, retired, sealing))
    }

    /// docs/spec/sync/reclaim.yaml, Owners, Sealed
    fn front(session: &Session) -> RemoteResult<(Option<ReplicaId>, Vec<storage::Replica>)> {
        let (id, drained) = session.store.step(Partition, |store| {
            let retired = store.replica().retired()?;
            if retired.is_empty() {
                return Ok((None, Vec::new()));
            }
            // docs/spec/sync/reclaim.yaml, Sealed
            let front = store.remote().envelope().front()?;
            let held = store.barrier().read();
            let id = retired
                .iter()
                .find(|(_, through)| front.is_some_and(|front| front <= *through))
                .map(|(replica, _)| *replica);
            let drained = retired
                .into_iter()
                .filter(|(_, through)| {
                    front.is_none_or(|front| front > *through)
                        && held.is_none_or(|held| held > *through)
                })
                .map(|(replica, _)| replica)
                .collect::<Vec<_>>();
            Ok((id, drained))
        })?;
        Ok((id.and_then(ReplicaId::decode), drained))
    }

    /// docs/spec/sync/remote.yaml, Batched
    #[expect(
        clippy::too_many_lines,
        reason = "one walk of the queue, each record's every way of going beside the others"
    )]
    fn next(
        store: &storage::Step<'_>,
        (writer, batch, held): (Writer, Writer, &mut Held),
        (runtime, borne, rows): (&RuntimeWireIdentity, &super::keyrings::Borne, &RowsLane),
        frame: usize,
        (failed, behind): (&Resent, &Behind),
        limit: Limit,
    ) -> RemoteResult<Next> {
        let fields = store.fields();
        let queue = store.remote().envelope();
        #[cfg(feature = "counters")]
        let read = storage::Phase::enter("dispatch: queued read");
        let front = queue.after(None)?;
        #[cfg(feature = "counters")]
        drop(read);
        let Some(front) = front else {
            return Ok(Next::Drained);
        };
        if fields.writer()?.is_some_and(|bound| bound != writer) {
            return Err(RemoteError::foreign(
                "the store's records are another deployment's or replica's".to_owned(),
            ));
        }
        let retired = store.replica().retired()?;
        let room = Limits::FUNCTION_ARGUMENT_BYTES.saturating_sub(frame);
        let mut used = 0;
        let mut asked: Vec<Ready> = Vec::new();
        let mut records: Vec<Ready> = Vec::new();
        let mut minting = Mints::default();
        let mut queued = Some(front);
        let mut waits = None;
        let mut stall = Stall::Owed;
        while let Some(mut item) = queued.take() {
            if fields.landing(&item.push)?
                || limit
                    .synced
                    .is_none_or(|synced| item.push.commit_seq > synced)
            {
                break;
            }
            let of = retired
                .iter()
                .find(|(_, through)| item.push.commit_seq <= *through)
                .map_or(writer, |(replica, _)| replica.writer());
            if of != batch {
                break;
            }
            #[cfg(feature = "counters")]
            let bound = storage::Phase::enter("dispatch: envelope bound");
            let shown = std::mem::take(&mut item.shown);
            let mut envelope = PushEnvelope::decode(&fields, item)?;
            #[cfg(feature = "counters")]
            {
                envelope.fields = crate::argued(
                    &fields,
                    batch,
                    (&envelope.args, envelope.counter),
                    std::mem::take(&mut envelope.fields),
                )?;
            }
            if envelope.runtime.contract_id != runtime.contract_id {
                return Err(RemoteError::foreign(format!(
                    "queued mutation {} uses wire contract {} (this app uses {}); local data was preserved, so update the app before replaying it",
                    envelope.mutation_id, envelope.runtime.contract_id, runtime.contract_id
                )));
            }
            envelope.runtime.clone_from(runtime);
            #[cfg(feature = "counters")]
            let resolving = crate::Resolutions::open();
            let files = stored(
                std::iter::once(&envelope.args)
                    .chain(envelope.rows.iter().filter_map(|row| row.value.as_ref())),
            );
            let mut ids = Resolved::new(store);
            if !bind(&mut ids, &mut envelope)? {
                stall = Stall::Upload;
                break;
            }
            #[cfg(feature = "counters")]
            drop(bound);
            if limit
                .through
                .is_some_and(|through| envelope.counter > through)
            {
                break;
            }
            if limit.below.is_some_and(|below| envelope.counter >= below) {
                stall = Stall::Keys;
                break;
            }
            // docs/spec/sync/keys.yaml, Withheld
            let order = Order::read(store, borne, &envelope, &files)?;
            if order == Order::Held {
                stall = Stall::Keys;
                break;
            }
            let asks = limit.asked.is_some_and(|asked| envelope.counter < asked)
                || matches!(failed, Resent::Reasked { counter } if *counter == envelope.counter);
            let event = if asks { Event::Ask } else { Event::Send };
            let Some(went) = failed
                .state(&mut ids, &envelope, behind)?
                .step(event)
                .0
                .entry()
            else {
                break;
            };
            // docs/spec/mutations/admission.yaml, Asked
            if went != Entry::Asked && !asked.is_empty() {
                break;
            }
            if went != Entry::Asked && !shown.is_empty() {
                let mut waited = Unanswered::read(store, shown)?;
                if waited.stands(store, rows)? {
                    waits = Some(Keys::Unanswered(waited));
                    break;
                }
            }
            // docs/spec/sync/keys.yaml, Borne
            if matches!(went, Entry::Pushed | Entry::Prepared) {
                envelope.roots = borne.carried(&envelope.inserts);
            }
            if went != Entry::Asked && minting.respells(store, &envelope)? {
                break;
            }
            let mut unkeyed = false;
            let mut oversized = None;
            let entries = minting.entries.len();
            if went != Entry::Asked {
                if let Some((field, counter)) = Mints::keys(&mut ids, held, &envelope)? {
                    Mints::behind(store, held)?;
                    waits = Some(Keys::Keyless { field, counter });
                    break;
                }
                unkeyed = Mints::unkeyed(store, &mut envelope)?;
                oversized = minting.mint(&mut ids, held, &mut envelope)?;
                #[cfg(feature = "counters")]
                for mut forged in crate::pried(&store.fields(), (&envelope.args, envelope.counter))?
                {
                    if let Some(hosted) = ids.hosted(&forged.table, &forged.row_id)? {
                        forged.row_id = hosted;
                    }
                    envelope.held.push(forged);
                }
            }
            #[cfg(feature = "counters")]
            drop(resolving);
            let (went, entry) = if order == Order::Refused && went != Entry::Asked {
                (
                    Entry::Stub(Refusal::Rejected),
                    envelope.failed(Json::Owned(rejected(UNFILED))),
                )
            } else if unkeyed {
                (
                    Entry::Stub(Refusal::Rejected),
                    envelope.failed(Json::Owned(rejected(UNKEYED))),
                )
            } else if let Some(reason) = &oversized {
                (
                    Entry::Stub(Refusal::LimitExceeded),
                    envelope.failed(Json::Owned(failure(
                        RejectionCode::Inadmissible(storage::Refusal::LimitExceeded).as_str(),
                        reason,
                    ))),
                )
            } else {
                (went, failed.entry(&envelope, went))
            };
            let mut bytes = entry.measure();
            let (went, entry) = if used + bytes > room {
                if !asked.is_empty() {
                    minting.entries.truncate(entries);
                    break;
                }
                let (went, entry) = past(&envelope, went, entry, frame + used + bytes);
                bytes = entry.measure();
                (went, entry)
            } else {
                (went, entry)
            };
            let mut text = String::with_capacity(entry.size());
            entry.write(&mut text);
            used += bytes;
            let ready = Ready {
                entry: text,
                bytes,
                went,
                envelope: Arc::new(envelope),
            };
            let seq = ready.envelope.commit_seq;
            let inserts = ready.envelope.inserts.iter();
            minting
                .inserts
                .extend(inserts.map(|row| row.local_id.clone()));
            if went == Entry::Asked {
                asked.push(ready);
            } else {
                // docs/spec/sync/push.yaml, Batch
                records.push(ready);
                break;
            }
            #[cfg(feature = "counters")]
            let _read = storage::Phase::enter("dispatch: queued read");
            queued = queue.after(Some(seq))?;
        }
        if asked.is_empty() && records.is_empty() {
            #[cfg(feature = "counters")]
            crate::keyless(matches!(waits, Some(Keys::Keyless { .. })));
            return Ok(waits.map_or(Next::Hold(stall), Next::Wait));
        }
        let held = if minting.entries.is_empty() {
            // docs/spec/fields/log.yaml, Prepared
            asked
                .iter()
                .chain(&records)
                .any(|ready| {
                    let unfolded = !ready.envelope.unfolded.is_empty();
                    #[cfg(feature = "counters")]
                    let unfolded = unfolded || crate::prying(&ready.envelope.args);
                    unfolded
                })
                .then(|| {
                    Member::Empty(HeldCall::new(
                        value::Hex::encode(&batch.0),
                        false,
                        Vec::new(),
                    ))
                })
        } else {
            Some(Member::Flight {
                entries: minting.entries,
                fence: minting.fence,
            })
        };
        Ok(Next::Send {
            asked,
            records,
            held,
        })
    }
}

/// docs/spec/storage/ids.md, Behind
pub(super) fn bind(ids: &mut Resolved<'_, '_>, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
    let store = ids.store;
    envelope.local_images = envelope
        .written
        .iter()
        .map(|(table, row_id)| Ok((table.clone(), ids.filed(table, row_id)?)))
        .collect::<RemoteResult<_>>()?;
    if names_upload(store, envelope)? {
        return Ok(false);
    }
    ids.bind(&mut envelope.args)?;
    let sip = value::Sip::new(value::Domain::PRINT_KEY, &envelope.mutation_id);
    let places: HashMap<&str, usize> = envelope
        .inserts
        .iter()
        .enumerate()
        .map(|(place, insert)| (insert.local_id.as_str(), place))
        .collect();
    for row in &mut envelope.rows {
        let place = places.get(row.row_id.as_str()).copied();
        let key = ids
            .hosted(&row.table, &row.row_id)?
            .unwrap_or_else(|| row.row_id.clone());
        row.print(key, place, &sip);
        if let Some(value) = &mut row.value {
            ids.bind(value)?;
        }
        row.plain();
    }
    for row in &mut envelope.fields {
        if let Some(hosted) = ids.hosted(&row.table, &row.row_id)? {
            row.row_id = hosted;
        }
    }
    for (table, row_id) in &mut envelope.reads {
        if let Some(hosted) = ids.hosted(table, row_id)? {
            *row_id = hosted;
        }
    }
    for (table, row_id, _) in &mut envelope.unfolded {
        if let Some(hosted) = ids.hosted(table, row_id)? {
            *row_id = hosted;
        }
    }
    for image in &mut envelope.sealed {
        if let Some(hosted) = ids.hosted(&image.table, &image.row)? {
            image.row = hosted;
        }
    }
    for file in &mut envelope.files {
        if let Some(hosted) = ids.named(&file.storage_id)?.and_then(Locus::hosted) {
            file.storage_id = hosted;
        }
    }
    let mut inserted: HashMap<(&str, &str), usize> = HashMap::new();
    if !envelope.revision_checkpoints.is_empty() {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for insert in &envelope.inserts {
            #[cfg(feature = "counters")]
            crate::PLACES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let count = counts.entry(insert.table.as_str()).or_default();
            inserted
                .entry((insert.table.as_str(), insert.local_id.as_str()))
                .or_insert(*count);
            *count += 1;
        }
    }
    for checkpoint in &mut envelope.revision_checkpoints {
        if let Some(revision) = &mut checkpoint.revision {
            ids.bind(revision)?;
        }
        if let Some(hosted) = ids.hosted(&checkpoint.table, &checkpoint.row_id)? {
            checkpoint.row_id = hosted;
        } else if checkpoint.revision.is_none() {
            checkpoint.insert = inserted
                .get(&(checkpoint.table.as_str(), checkpoint.row_id.as_str()))
                .copied();
        }
    }
    let mut written = Vec::with_capacity(envelope.written.len());
    for (table, mut row_id) in envelope.written.drain(..) {
        match ids.named(&row_id)? {
            Some(Locus::Minted { hosted: None, .. }) => continue,
            Some(filing) => {
                if let Some(hosted) = filing.hosted() {
                    row_id = hosted;
                }
            }
            None => {}
        }
        written.push((table, row_id));
    }
    envelope.written = written;
    Ok(true)
}

/// docs/spec/storage/ids.md, Behind
#[derive(Default)]
pub(super) struct Ids {
    resolved: HashMap<String, Locus<'static>>,
}

impl Ids {
    /// docs/spec/storage/ids.md, Behind
    fn resolve(
        &mut self,
        store: &storage::Step<'_>,
        table: &str,
        text: &str,
    ) -> RemoteResult<Option<Cow<'_, Locus<'static>>>> {
        let Some(id) = minted(text) else {
            return Ok(None);
        };
        if id.table() != Some(table) {
            return Ok(filing(store, table, text)?.map(|locus| Cow::Owned(locus.into_owned())));
        }
        if !self.resolved.contains_key(text) {
            let Some(locus) = filing(store, table, text)? else {
                return Ok(None);
            };
            self.resolved.insert(text.to_owned(), locus.into_owned());
        }
        Ok(self.resolved.get(text).map(Cow::Borrowed))
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(super) fn hosted(
        &mut self,
        store: &storage::Step<'_>,
        table: &str,
        text: &str,
    ) -> RemoteResult<Option<String>> {
        Ok(match self.resolve(store, table, text)? {
            Some(Cow::Owned(locus)) => locus.hosted(),
            Some(Cow::Borrowed(
                Locus::Hosted { 0: hosted, .. }
                | Locus::Minted {
                    hosted: Some(hosted),
                    ..
                },
            )) => Some(hosted.clone()),
            Some(Cow::Borrowed(_)) | None => None,
        })
    }
}

/// docs/spec/storage/ids.md, Behind
pub(super) struct Resolved<'s, 'b> {
    store: &'s storage::Step<'b>,
    ids: Ids,
}

impl<'s, 'b> Resolved<'s, 'b> {
    /// docs/spec/storage/ids.md, Behind
    pub(super) fn new(store: &'s storage::Step<'b>) -> Self {
        Self {
            store,
            ids: Ids::default(),
        }
    }

    /// docs/spec/storage/ids.md, Behind
    fn resolve(&mut self, table: &str, text: &str) -> RemoteResult<Option<Locus<'static>>> {
        Ok(self
            .ids
            .resolve(self.store, table, text)?
            .map(Cow::into_owned))
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn filed(&mut self, table: &str, row_id: &str) -> RemoteResult<String> {
        Ok(self
            .resolve(table, row_id)?
            .map_or_else(|| row_id.to_owned(), Locus::into_id))
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn named(&mut self, text: &str) -> RemoteResult<Option<Locus<'static>>> {
        match minted(text) {
            Some(id) => self.resolve(id.table().unwrap_or_default(), text),
            None => Ok(None),
        }
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn hosted(&mut self, table: &str, text: &str) -> RemoteResult<Option<String>> {
        self.ids.hosted(self.store, table, text)
    }

    /// docs/spec/sync/remote.yaml, Batched
    fn bind(&mut self, value: &mut value::Value) -> RemoteResult<()> {
        match value {
            value::Value::String(text) => {
                if let Some(hosted) = self.named(text)?.and_then(Locus::hosted) {
                    *text = hosted;
                }
            }
            value::Value::Array(items) => {
                for item in items {
                    self.bind(item)?;
                }
            }
            value::Value::Object(fields) => {
                let mut renamed = Vec::new();
                for (key, field) in fields.iter_mut() {
                    self.bind(field)?;
                    if let Some(hosted) = self.named(key)?.and_then(Locus::hosted) {
                        renamed.push((key.to_owned(), hosted));
                    }
                }
                for (from, to) in renamed {
                    if let Some(held) = fields.remove(&from) {
                        fields.insert(to, held);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// docs/spec/sync/remote.yaml, Batched
fn names_upload(store: &storage::Step<'_>, envelope: &PushEnvelope) -> RemoteResult<bool> {
    Ok(store.upload().waits(
        &envelope.args,
        &envelope.files,
        envelope
            .revision_checkpoints
            .iter()
            .filter_map(|checkpoint| checkpoint.revision.as_ref()),
    )?)
}

/// docs/spec/sync/remote.yaml, Batched
fn minted(text: &str) -> Option<value::RowId<'_>> {
    value::RowId::decode(text).filter(|id| id.table().is_some())
}

/// docs/spec/sync/remote.yaml, Batched
pub(super) fn named<'a>(
    store: &storage::Step<'_>,
    text: &'a str,
) -> RemoteResult<Option<Locus<'a>>> {
    match minted(text) {
        Some(id) => filing(store, id.table().unwrap_or_default(), text),
        None => Ok(None),
    }
}

/// docs/spec/sync/remote.yaml, Batched
pub(super) fn filing<'a>(
    store: &storage::Step<'_>,
    table: &str,
    row_id: &'a str,
) -> RemoteResult<Option<Locus<'a>>> {
    Ok(match minted(row_id) {
        Some(id) => {
            #[cfg(feature = "counters")]
            crate::RESOLVED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            #[cfg(feature = "counters")]
            crate::Resolutions::resolved(table, row_id);
            Some(store.id().resolve(table, id)?)
        }
        None => None,
    })
}

/// docs/spec/storage/outbox.md, Rejected
pub(super) fn filed(store: &storage::Step<'_>, table: &str, row_id: &str) -> RemoteResult<String> {
    if let Some(filed) = filing(store, table, row_id)? {
        return Ok(filed.into_id());
    }
    Ok(match value::RowId::decode(row_id) {
        Some(id) => store.id().resolve(table, id)?.into_id(),
        None => row_id.to_owned(),
    })
}

/// docs/spec/sync/remote.yaml, Batched
pub(super) fn hosted_id_of(
    store: &storage::Step<'_>,
    table: &str,
    text: &str,
) -> RemoteResult<Option<String>> {
    Ok(filing(store, table, text)?.and_then(Locus::hosted))
}

/// docs/spec/sync/push.yaml, Answered
pub(super) fn answered(thrown: &ConvexError) -> Option<&value::Value> {
    thrown.data.get("embeddedAnswered")
}

/// docs/spec/sync/push.yaml, Untyped
fn rejected(reason: &str) -> value::Value {
    failure("EMBEDDED_REJECTED", reason)
}

/// docs/spec/sync/push.yaml, Refused
fn failure(code: &str, reason: &str) -> value::Value {
    let error = [
        ("code", value::Value::String(code.into())),
        ("reason", value::Value::String(reason.into())),
    ]
    .into_iter()
    .collect::<value::Object>();
    value::Value::Object(std::iter::once(("error", value::Value::Object(error))).collect())
}

/// docs/spec/fields/log.yaml, Hold
fn unread(failed: &FunctionResult) -> bool {
    matches!(
        failed,
        FunctionResult::ConvexError(thrown)
            if thrown.data.get("embeddedUnread") == Some(&value::Value::Boolean(true))
    )
}

/// docs/spec/fields/log.yaml, Flipped
fn rekeyed(failed: &FunctionResult) -> bool {
    matches!(
        failed,
        FunctionResult::ConvexError(thrown)
            if thrown.data.get("embeddedRekey") == Some(&value::Value::Boolean(true))
    )
}

/// docs/spec/sync/push.yaml, Refused
fn past<'a>(
    envelope: &'a PushEnvelope,
    went: Entry,
    entry: Json<'a>,
    size: usize,
) -> (Entry, Json<'a>) {
    let (past, effects) = State::Wire(went, Wire::Sent).step(Event::Past);
    let entry = effects.iter().fold(entry, |entry, effect| match effect {
        Effect::Oversize => envelope.oversize(size),
        _ => entry,
    });
    (past.entry().unwrap_or(went), entry)
}

/// docs/spec/fields/log.yaml, Prepared; docs/spec/storage/durability.md, Cached
struct Verdicts<'h> {
    held: &'h Held,
    ts: u64,
    pending: Vec<Verdict>,
    settled: Vec<Settled>,
    decided: crate::held::Decided,
    /// docs/spec/errors/redaction.yaml, Settlement
    data: Option<Arc<value::Value>>,
}

impl storage::RemoteVerdicts for Verdicts<'_> {
    fn names(&mut self) -> Vec<String> {
        self.held.answering(self.pending.len())
    }

    fn answer(
        &mut self,
        holds: &mut storage::Holds,
    ) -> Result<(BTreeSet<String>, Vec<storage::Rejected>), storage::StorageError> {
        let verdicts = std::mem::take(&mut self.pending);
        let verdicted = self.held.verdicts(&mut holds.fields, self.ts, verdicts)?;
        let rejected = super::held::rejected(&verdicted.settled, self.data.as_ref());
        self.settled = verdicted.settled;
        self.decided = verdicted.decided;
        Ok((verdicted.shown, rejected))
    }
}

/// docs/spec/sync/reclaim.yaml, Reclaimed
fn held_verdicts(
    envelope: &PushEnvelope,
    answer: &RecordAnswer,
    refused: Option<RejectionCode>,
) -> Vec<Verdict> {
    let default = refused.map_or(Verdict::Applied, |code| {
        Verdict::Refused(Code::decode(code.as_str()).unwrap_or(Code::Rejected))
    });
    (0..envelope.held.len())
        .map(|at| {
            answer
                .held
                .get(at)
                .cloned()
                .unwrap_or_else(|| default.clone())
        })
        .collect()
}

/// docs/spec/sync/peers.yaml, Indexed
fn carried(call: &crate::held::Call) -> HeldCall {
    HeldCall::new(value::Hex::encode(&call.writer.0), call.whole, Vec::new())
}

/// docs/spec/sync/push.yaml, Untyped
#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(failed: &FunctionResult) -> RemoteError {
    match function_result_error(WIRE_ENDPOINT_PUSH, failed) {
        RemoteError::Protocol(message) => RemoteError::fault(message),
        error => error,
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn foreign_writer() -> RemoteError {
    RemoteError::fault(
        "a push's held records stand under another writer than its replica's".to_owned(),
    )
}

/// docs/spec/principles.yaml, `NoLoss`, Typed
pub(super) fn told(tick: &mut RemoteTick, (settled, written): Taken) {
    for commit in &written.committed {
        tick.committed(commit);
    }
    tick.revisions(written.kept, crate::Retained::Archive);
    for settled in settled {
        if let Settled::Refused { code, .. } = settled {
            tick.push_failed += 1;
            tick.push_error(code.stated().to_owned());
        }
    }
}

/// docs/spec/sync/keys.yaml, Withheld
pub fn unfiled(
    store: &storage::Step<'_>,
    handles: &std::collections::BTreeSet<[u8; seal::HANDLE]>,
) -> Result<Vec<([u8; 32], storage::SenderState)>, storage::StorageError> {
    let principal = store.standing().key();
    let mut roots = Vec::new();
    for handle in handles {
        #[cfg(feature = "counters")]
        let _read = storage::Phase::enter("dispatch: ordered read");
        let handle = ::value::Hex::encode(handle);
        roots.extend(store.keyrings().unsent_roots(&principal, &handle)?);
    }
    Ok(roots)
}

/// docs/spec/sync/keys.yaml, Withheld, Stubbed
#[derive(Clone, Copy, PartialEq, Eq)]
enum Order {
    Free,
    Held,
    Refused,
}

impl Order {
    /// docs/spec/sync/keys.yaml, Withheld, Borne
    fn read(
        store: &storage::Step<'_>,
        borne: &super::keyrings::Borne,
        envelope: &PushEnvelope,
        files: &std::collections::BTreeSet<String>,
    ) -> RemoteResult<Self> {
        let mut heads = Vec::new();
        let principal = store.standing().key();
        let owing = !files.is_empty() && {
            #[cfg(feature = "counters")]
            let _read = storage::Phase::enter("dispatch: ordered read");
            store.keyrings().unsent_any(&principal)?
        };
        for file in files.iter().filter(|_| owing) {
            #[cfg(feature = "counters")]
            let _read = storage::Phase::enter("dispatch: ordered read");
            let hosted = named(store, file)?.and_then(Locus::hosted);
            heads.extend(
                store
                    .file()
                    .sealed_head(hosted.as_deref().unwrap_or(file))?,
            );
        }
        let handles = handles(&envelope.args, &envelope.sealed, &heads);
        if handles.is_empty() {
            return Ok(Self::Free);
        }
        let carried = borne.roots(&envelope.inserts);
        let mut order = Self::Free;
        for (root, standing) in unfiled(store, &handles)? {
            match standing {
                storage::SenderState::Refused => return Ok(Self::Refused),
                storage::SenderState::Unanswered if !carried.contains(&root) => {
                    order = Self::Held;
                }
                storage::SenderState::Unanswered => {}
            }
        }
        Ok(order)
    }
}
