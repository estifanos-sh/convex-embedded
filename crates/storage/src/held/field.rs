//! A held field of any kind: a text as its keyed chars ([`Chars`]), whose records are keyed by a
//! call's sweep, and every other kind as its containers ([`Containers`]), whose records are keyed
//! when written. Each answers the same calls of the store and the replication driver, so nothing
//! outside the kind's own code tells them apart.

use rustc_hash::FxHashSet;
use sequence::chunk::fold::Edited;
use sequence::{Kind, Writer};
use value::{Domain, Hasher, Value};

use super::containers::Origin;
use super::containers::{Unkeyed, again};
use super::flush::{Flush, Stored, Tip};
use super::record::{Answer, Dot, Emptied, Mutation, Pair, Phase, Stage};
use super::{Chars, Containers, Saved};
use crate::error::StorageError;

pub enum Field {
    Text(Box<Chars>),
    Kinds(Box<Containers>),
}

/// A pending record as the driver reads it, of either representation.
#[derive(Clone, Copy, Debug)]
pub struct Recorded<'a> {
    pub counter: i64,
    pub mutation: &'a Mutation,
    pub stage: Stage,
    pub writer: Option<Writer>,
    pub pair: Pair,
    /// Whether its call wrote the kind's empty value, a removal among them
    /// (docs/spec/fields/log.yaml, Removed).
    pub emptied: bool,
}

/// docs/spec/storage/fields/cost.md, Rendered: a field's value as a read rendered it, under the
/// sequence and filed state it rendered at.
#[derive(Clone, Debug)]
pub struct Rendition {
    stamp: (u64, Option<u64>),
    value: Value,
}

impl Field {
    /// The field `field` (its lineage key) of `kind` as its seed, the row's `value` before any
    /// answer (none for a row without it): a text's one incarnation, every other kind's
    /// containers with the value adopted (build4.md §8, build5.md §2.2), as the deployment's
    /// first state builds it. A value its kind does not take seeds the field raw
    /// (docs/spec/fields/log.yaml, Raw).
    pub fn seed(kind: &Kind, value: Option<&Value>, field: &str) -> Result<Self, StorageError> {
        let origin = |value: Option<&Value>| match value {
            Some(value) => digest(value),
            None => digest(&kind.empty().unwrap_or(Value::Null)),
        };
        match (kind, value) {
            (Kind::Text, Some(Value::String(text))) => {
                let mut chars = Chars::seed(text)?;
                chars.origin = Some(origin(value));
                Ok(Self::Text(Box::new(chars)))
            }
            (Kind::Text, raw) => {
                let mut chars = Chars::seed("")?;
                chars.raw_as(raw.cloned().map(Box::new));
                chars.origin = Some(origin(raw));
                Ok(Self::Text(Box::new(chars)))
            }
            (_, Some(value)) => Ok(Self::Kinds(Box::new(Containers::seed(
                kind.clone(),
                value,
                field,
            )?))),
            (_, None) => {
                let mut empty = Containers::empty(kind.clone())?;
                empty.seed = crate::held::containers::Seed::Own;
                empty.origin = Some(Origin {
                    digest: origin(None),
                    named: false,
                });
                Ok(Self::Kinds(Box::new(empty)))
            }
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded: the 16 B digest of the value the head was seeded from,
    /// while no started answer laid it: what a record keyed on the seed carries in its pair.
    #[must_use]
    pub const fn origin(&self) -> Option<u128> {
        match self {
            Self::Text(chars) => chars.origin,
            Self::Kinds(containers) => match containers.origin {
                Some(origin) => Some(origin.digest),
                None => None,
            },
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded: whether a started answer whose field was born from
    /// the value of digest `born` lands on a seed of another value, which holds none of the
    /// log's keys and ids: one of the same value, or of a row the log rendered, its items named
    /// by the `_id`s the log placed, holds them.
    #[must_use]
    pub fn foreign(&self, born: u128) -> bool {
        match self {
            Self::Text(chars) => chars.origin.is_some_and(|origin| origin != born),
            Self::Kinds(containers) => containers
                .origin
                .is_some_and(|origin| !origin.named && origin.digest != born),
        }
    }

    /// A started answer laid the head: no record keys against a seed from then on.
    pub const fn started(&mut self) {
        match self {
            Self::Text(chars) => chars.origin = None,
            Self::Kinds(containers) => containers.origin = None,
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded: whether the field's records are keyed against its own
    /// seed, which no chunk answer confirmed. A text keys its records at mint, against the head an
    /// answer laid by then: its first record waits for that answer as any held field's does, but
    /// holds no seed that answer keys again.
    #[must_use]
    pub const fn seeded(&self) -> bool {
        match self {
            Self::Text(_) => false,
            Self::Kinds(containers) => containers.seeded(),
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded: an answer that the field is unstarted confirms the
    /// seed, the deployment's first state being the seed of the same value (merge.yaml, Born).
    pub fn stand(&mut self) {
        if let Self::Kinds(containers) = self {
            containers.stand();
        }
    }

    /// The field of `kind` its store's entries hold.
    pub fn open(kind: &Kind, stored: &Stored) -> Result<Self, StorageError> {
        if Tip::decode(&stored.head)?.containers {
            return Ok(Self::Kinds(Box::new(Containers::open(
                kind.clone(),
                stored,
            )?)));
        }
        Ok(Self::Text(Box::new(Chars::open(&Saved::decode(stored)?)?)))
    }

    #[must_use]
    pub const fn chars(&self) -> Option<&Chars> {
        match self {
            Self::Text(chars) => Some(chars),
            Self::Kinds(_) => None,
        }
    }

    pub const fn chars_mut(&mut self) -> Option<&mut Chars> {
        match self {
            Self::Text(chars) => Some(chars),
            Self::Kinds(_) => None,
        }
    }

    pub const fn containers_mut(&mut self) -> Option<&mut Containers> {
        match self {
            Self::Kinds(containers) => Some(containers),
            Self::Text(_) => None,
        }
    }

    /// What a row that holds no value of the field reads as (docs/spec/fields/kinds.yaml,
    /// Unwritten).
    #[must_use]
    pub fn unwritten(&self) -> Option<Value> {
        match self {
            Self::Text(_) => Kind::Text.empty(),
            Self::Kinds(containers) => containers.kind.empty(),
        }
    }

    /// The store's landing sequence: one a local commit, one an applied fold.
    #[must_use]
    pub const fn sequence(&self) -> u64 {
        match self {
            Self::Text(chars) => chars.sequence,
            Self::Kinds(containers) => containers.sequence,
        }
    }

    /// The writer index the field's dictionary gave this device, once an answer named it.
    #[must_use]
    pub const fn own(&self) -> Option<u32> {
        match self {
            Self::Text(chars) => chars.own,
            Self::Kinds(containers) => containers.own,
        }
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the store rotated to `fresh`, and every record no
    /// answer reached moves to it, each minted one going back to its anchors to be minted again
    /// under the fresh writer's tie: the counters released, and the records the re-key refused,
    /// which left the field.
    ///
    /// # Errors
    ///
    /// `EMBEDDED_INADMISSIBLE` `limitExceeded` where no index is left to hold the retired writer
    /// under, checked before anything moves.
    pub fn rotate(&mut self, fresh: Writer) -> Result<(Vec<i64>, Vec<Unkeyed>), StorageError> {
        if self.owners().writer != Some(fresh) {
            self.owners().retirable()?;
        }
        let minted = self.unanswered_minted(i64::MIN, i64::MAX);
        for counter in &minted {
            self.release(*counter)?;
        }
        let unkeyed = match self {
            Self::Text(chars) => {
                chars.disown(fresh)?;
                Vec::new()
            }
            Self::Kinds(containers) => containers.rotate(fresh)?,
        };
        Ok((minted, unkeyed))
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the field takes `own` over from the writers `sealed`:
    /// the records released, and those that left it refused. A record no queued push carries was
    /// answered (docs/spec/fields/log.yaml, Removed); once the take-over ends, none no answer
    /// reached stands under a sealed writer.
    ///
    /// # Errors
    ///
    /// A refusal its re-key cannot keep.
    pub fn retaken(
        &mut self,
        own: Writer,
        sealed: &[Writer],
        queued: &dyn Fn(i64) -> bool,
    ) -> Result<(Vec<i64>, Vec<Unkeyed>), StorageError> {
        for counter in self.stranded(sealed) {
            if !queued(counter) {
                self.answered(counter);
            }
        }
        let moving = self.stranded(sealed);
        let (released, mut refused, left, refusal) = match self.take(own, sealed) {
            Ok((released, unkeyed)) => (released, unkeyed, self.stranded(sealed), unmoved()),
            Err(refusal) => (Vec::new(), Vec::new(), moving, refusal),
        };
        refused.extend(self.unkey(&left, &refusal)?);
        Ok((released, refused))
    }

    /// [`Self::retaken`]'s moves: each sealed writer's records, then the field's own writer's.
    fn take(
        &mut self,
        own: Writer,
        sealed: &[Writer],
    ) -> Result<(Vec<i64>, Vec<Unkeyed>), StorageError> {
        #[cfg(feature = "counters")]
        if crate::REFUSE.swap(false, std::sync::atomic::Ordering::Relaxed) {
            return Err(StorageError::Invariant(
                "the bench refused a held field's take-over".to_owned(),
            ));
        }
        let mut released = Vec::new();
        let mut refused = Vec::new();
        let mut retired: Vec<Writer> = self
            .stranding(sealed)
            .into_iter()
            .filter_map(|(_, writer)| writer)
            .collect();
        retired.dedup();
        for writer in retired {
            let (moved, unkeyed) = self.retake(writer)?;
            released.extend(moved);
            refused.extend(unkeyed);
        }
        if self
            .owners()
            .writer
            .is_some_and(|writer| writer != own && sealed.binary_search(&writer).is_ok())
        {
            let (moved, unkeyed) = self.rotate(own)?;
            released.extend(moved);
            refused.extend(unkeyed);
        }
        Ok((released, refused))
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the records of the retired writer `sealed`, whose
    /// replica a rotation retired, that no answer reached go on under the current writer, as the
    /// rotation would have moved them had the field not taken the current writer over before it
    /// (a store before the rotation moved its held fields kept them retired so): its range ends at
    /// the last of its records an answer reached, each minted one released first. The counters
    /// released, and the records the re-key refused.
    ///
    /// # Errors
    ///
    /// A retired writer after `sealed`'s holds the counters past its range, so none can move to
    /// the current writer.
    pub fn retake(&mut self, sealed: Writer) -> Result<(Vec<i64>, Vec<Unkeyed>), StorageError> {
        let retired = &self.owners().retired;
        let Some(at) = retired.iter().position(|retired| retired.writer == sealed) else {
            return Ok((Vec::new(), Vec::new()));
        };
        if at + 1 != retired.len() {
            return Err(unretaken());
        }
        let floor = at
            .checked_sub(1)
            .and_then(|before| retired.get(before))
            .map_or(i64::MIN, |before| before.through);
        let last = retired.get(at).map_or(floor, |retired| retired.through);
        let through = self
            .recorded()
            .filter(|record| record.counter > floor && record.counter <= last)
            .filter(|record| record.stage.landed())
            .map(|record| record.counter)
            .max()
            .unwrap_or(floor);
        let minted = self.unanswered_minted(through, last);
        for counter in &minted {
            self.release(*counter)?;
        }
        let unkeyed = match self {
            Self::Text(chars) => {
                chars.retake(through);
                Vec::new()
            }
            Self::Kinds(containers) => containers.retake(through)?,
        };
        Ok((minted, unkeyed))
    }

    /// The minted records past `from` through `to` no answer reached.
    fn unanswered_minted(&self, from: i64, to: i64) -> Vec<i64> {
        self.recorded()
            .filter(|record| record.counter > from && record.counter <= to)
            .filter(|record| record.stage == Stage::Minted(Answer::Unanswered))
            .map(|record| record.counter)
            .collect()
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: each record no answer reached that stands under one
    /// of `sealed` (sorted), writers whose replica the deployment holds no more, which no call can
    /// carry.
    #[must_use]
    pub fn stranded(&self, sealed: &[Writer]) -> Vec<i64> {
        self.stranding(sealed)
            .into_iter()
            .map(|(counter, _)| counter)
            .collect()
    }

    /// [`Self::stranded`], each with the retired writer it stands under, none for the current
    /// writer's: one walk of the records beside the retired writers, both in counter order
    /// (docs/spec/sync/reclaim.yaml, Owners), so a record costs no walk of the retired writers
    /// (docs/spec/principles.yaml, Cost).
    #[must_use]
    pub fn stranding(&self, sealed: &[Writer]) -> Vec<(i64, Option<Writer>)> {
        let owners = self.owners();
        let mut retired = owners.retired.iter().peekable();
        let mut under = None;
        let mut stranding = Vec::new();
        for record in self.recorded() {
            #[cfg(feature = "counters")]
            crate::STRANDED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            while retired
                .next_if(|retired| retired.through < record.counter)
                .is_some()
            {
                #[cfg(feature = "counters")]
                crate::STRANDED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                under = None;
            }
            if record.stage.landed() {
                continue;
            }
            let (writer, of) = *under.get_or_insert_with(|| {
                let (writer, of) = retired.peek().map_or((owners.writer, None), |retired| {
                    (Some(retired.writer), Some(retired.writer))
                });
                (
                    writer.filter(|writer| sealed.binary_search(writer).is_ok()),
                    of,
                )
            });
            if writer.is_some() {
                stranding.push((record.counter, of));
            }
        }
        stranding
    }

    /// The records `counters` leave the field refused by `refusal`, each as it showed once
    /// written: their revisions are the caller's to keep (docs/spec/mutations/revisions.yaml). A
    /// text keeps the images of the records after the first before any leaves, so each later
    /// one's is the one kept, and they leave as one refusal ([`Chars::refuse`]).
    pub fn unkey(
        &mut self,
        counters: &[i64],
        refusal: &StorageError,
    ) -> Result<Vec<Unkeyed>, StorageError> {
        let mut unkeyed = Vec::with_capacity(counters.len());
        if let Self::Text(chars) = self {
            let first = counters
                .iter()
                .copied()
                .filter(|counter| chars.records.get(counter).is_some())
                .min();
            if let Some(first) = first {
                chars.freeze(first);
            }
        }
        let text = matches!(self, Self::Text(_));
        let mut seen = FxHashSet::default();
        for &counter in counters {
            if !seen.insert(counter) {
                continue;
            }
            let Some(mutation) = self.record(counter).map(|record| record.mutation.clone()) else {
                continue;
            };
            let shown = self.image(counter)?;
            if !text {
                self.refuse(&[counter])?;
            }
            unkeyed.push(Unkeyed {
                counter,
                mutation,
                shown,
                refusal: again(refusal),
            });
        }
        if text {
            self.refuse(counters)?;
        }
        Ok(unkeyed)
    }

    /// Whether the field holds a record of its current writer no answer reached and no call
    /// carries.
    #[must_use]
    pub fn unanswered(&self) -> bool {
        self.recorded()
            .any(|record| !record.stage.landed() && self.owners().of(record.counter).is_none())
    }

    /// The writer this device writes under from now on, whose tie its keys take: another than
    /// the current one succeeds it, which retires with the records it wrote, none moved
    /// (docs/spec/sync/reclaim.yaml, Owners).
    ///
    /// # Errors
    ///
    /// `EMBEDDED_INADMISSIBLE` `limitExceeded` where no index is left to hold its writer under.
    pub fn write_as(&mut self, writer: Writer) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.write_as(writer),
            Self::Kinds(containers) => containers.write_as(writer),
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed: a writer of this device's holds `index` in the
    /// field's dictionary, as a chunk answer asked as it or a status of it names.
    pub fn named_as(&mut self, writer: Writer, index: u32) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.named_as(writer, index),
            Self::Kinds(containers) => containers.named_as(writer, index),
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners: each pending record leaving folds the view again
    /// whole over a retired writer's landed log ([`Containers::whole`]); a text's view holds no
    /// fold to redo.
    pub const fn whole(&mut self) {
        if let Self::Kinds(containers) = self {
            containers.whole();
        }
    }

    /// The writers its own records stand under (docs/spec/sync/reclaim.yaml, Owners).
    #[must_use]
    pub const fn owners(&self) -> &super::Owners {
        match self {
            Self::Text(chars) => &chars.owners,
            Self::Kinds(containers) => &containers.owners,
        }
    }

    /// The writer own record `counter` was written under, whose call carries it.
    #[must_use]
    pub fn writer_of(&self, counter: i64) -> Option<Writer> {
        self.owners().writer_of(counter)
    }

    /// Whether `writer`'s records wait for the index of a writer it succeeded: its items stand in
    /// the view under an index no dictionary gave, which no call of `writer` can name
    /// (docs/spec/sync/reclaim.yaml, Owners).
    #[must_use]
    pub fn unnamed(&self, writer: Writer) -> bool {
        self.owners().unnamed(writer)
    }

    /// docs/spec/sync/reclaim.yaml, Owners: a status of the retired writer `writer` showed the
    /// field's dictionary holds no index of it, so none of its records reached the log: where the
    /// field holds none of them either, no item of it stands in the view and it leaves.
    pub fn unlisted(&mut self, writer: Writer) {
        let owners = self.owners();
        if !owners
            .retired
            .iter()
            .any(|retired| retired.writer == writer && retired.index.is_none())
            || self
                .recorded()
                .any(|record| owners.writer_of(record.counter) == Some(writer))
        {
            return;
        }
        match self {
            Self::Text(chars) => chars.unlist(writer),
            Self::Kinds(containers) => containers.unlist(writer),
        }
    }

    /// The row's value while the deployment holds the field raw (docs/spec/fields/log.yaml, Raw).
    #[must_use]
    pub fn raw(&self) -> Option<&Value> {
        match self {
            Self::Text(chars) => chars.raw.as_deref(),
            Self::Kinds(containers) => containers.raw.as_deref(),
        }
    }

    /// A chunk answer held the field raw at `raw`, or no longer.
    pub fn raw_as(&mut self, raw: Option<Box<Value>>) {
        match self {
            Self::Text(chars) => chars.raw_as(raw),
            Self::Kinds(containers) => containers.raw_as(raw),
        }
    }

    /// The kind's empty value: what a removal writes, and a view a row without the field's key
    /// shows without it (docs/spec/fields/log.yaml, Removed).
    #[must_use]
    pub fn empty(&self) -> Value {
        match self {
            Self::Text(_) => Value::String(String::new()),
            Self::Kinds(containers) => containers.kind.empty().unwrap_or(Value::Null),
        }
    }

    /// docs/spec/fields/log.yaml, Removed: whether the view holds the row's key, as the latest of
    /// its own pending records states it; none while none is pending or the deployment ran the
    /// latest, when the row's key decides.
    #[must_use]
    pub fn keyed(&self) -> Option<bool> {
        match self {
            Self::Text(chars) => chars
                .records
                .values()
                .next_back()
                .filter(|record| !record.stage.answered())
                .map(|record| record.emptied != Emptied::Removed),
            Self::Kinds(containers) => containers
                .records
                .values()
                .next_back()
                .filter(|record| !record.stage.answered())
                .map(|record| record.emptied != Emptied::Removed),
        }
    }

    /// docs/spec/fields/log.yaml, Removed: the deployment ran the record `counter`, its run
    /// writing the row's key.
    pub fn answered(&mut self, counter: i64) {
        match self {
            Self::Text(chars) => {
                if let Some(record) = chars.records.get_mut(&counter) {
                    record.stage.settle(Answer::Answered);
                }
            }
            Self::Kinds(containers) => {
                if let Some(record) = containers.records.get_mut(&counter) {
                    record.stage.settle(Answer::Answered);
                }
            }
        }
    }

    /// docs/spec/fields/log.yaml, Prepared: the deployment answered the record `counter`
    /// retracted, which the store keeps across a reopen.
    pub fn retracted(&mut self, counter: i64) {
        match self {
            Self::Text(chars) => {
                if let Some(record) = chars.records.get_mut(&counter) {
                    record.stage.settle(Answer::Retracted);
                    chars.unsaved.record(counter);
                }
            }
            Self::Kinds(containers) => containers.retracted(counter),
        }
    }

    /// The field's plain value as the device shows it: head ⊕ pending, or the row's value while
    /// the field stands raw, which no record folds into (docs/spec/fields/log.yaml, Raw). `null`
    /// where it stands removed: its latest pending record removed it and nothing beside it left a
    /// value (docs/spec/fields/log.yaml, Removed).
    pub fn read(&mut self) -> Result<Value, StorageError> {
        if let Some(raw) = self.raw() {
            return Ok(raw.clone());
        }
        let value = match self {
            Self::Text(chars) => chars.read(),
            Self::Kinds(containers) => containers.read()?,
        };
        Ok(self.shown(value, self.keyed()))
    }

    /// The field's plain value as its document shows it: its view, or with `at`, the sequence
    /// its row still shows while the view waits filed unrendered, its base at `at` with the
    /// device's own records, which the view's later landings and placed records stay out of
    /// (docs/spec/fields/log.yaml, Unrendered; docs/spec/fields/base.yaml, Device).
    pub fn view(&mut self, at: Option<u64>) -> Result<Value, StorageError> {
        let Some(at) = at else {
            return self.read();
        };
        if let Some(raw) = self.raw() {
            return Ok(raw.clone());
        }
        let value = match self {
            Self::Text(chars) => Value::String(chars.base(at, 0)),
            Self::Kinds(containers) => containers.based(at, 0)?,
        };
        Ok(self.shown(value, self.keyed()))
    }

    /// `value` as a view whose key `keyed` states shows it: `null` for the kind's empty value on a
    /// view holding no key.
    fn shown(&self, value: Value, keyed: Option<bool>) -> Value {
        if keyed == Some(false) && value == self.empty() {
            Value::Null
        } else {
            value
        }
    }

    /// docs/spec/fields/base.yaml, Device: the field as a read of its row shows it, `row` the
    /// value the row holds: the view while it holds a pending record, `null` for the kind's empty
    /// value where the deployment ran its latest and the row holds no key, and with none, once a
    /// started answer laid its head, the head's render where `row` is that value, its list and
    /// tree items with or without the `_id`s the head names them by, as the deployment's read
    /// renders it. None on a seed no started answer laid, where the row holds another value,
    /// which the head trails until its chunks land, or where it holds none: the row's value
    /// stands. `at` is the sequence its document shows while its view waits filed unrendered
    /// ([`Self::view`]).
    ///
    /// A field holding no record of any writer keeps the render it took in `rendering`, stamped
    /// with its sequence and `at`, which the next read under the same stamp takes in place of
    /// rendering again (docs/spec/storage/fields/cost.md, Rendered).
    pub fn shows(
        &mut self,
        row: Option<&Value>,
        at: Option<u64>,
        rendering: &mut Option<Rendition>,
    ) -> Result<Option<Value>, StorageError> {
        if self.pending() {
            let view = self.view(at)?;
            let unkeyed = row.is_none() && self.keyed().is_none() && view == self.empty();
            return Ok(Some(if unkeyed { Value::Null } else { view }));
        }
        let (Some(row), Self::Kinds(_), None) = (row, &*self, self.origin()) else {
            return Ok(None);
        };
        let stamp = (self.sequence(), at);
        let view = match rendering {
            Some(kept) if kept.stamp == stamp && !self.holding() => kept.value.clone(),
            _ => {
                let view = self.view(at)?;
                *rendering = (!self.holding()).then(|| Rendition {
                    stamp,
                    value: view.clone(),
                });
                view
            }
        };
        Ok((view != *row && alike(&view, row)).then_some(view))
    }

    /// docs/spec/fields/base.yaml, Trailed: whether the row's value, which `row` reads only
    /// where no pending record shows the view, stands where its head trails it: a head a started
    /// answer laid, and a value not alike its render at `at` ([`Self::shows`] answering none).
    pub fn trails(
        &mut self,
        row: &mut dyn FnMut() -> Result<Option<Value>, StorageError>,
        at: Option<u64>,
    ) -> Result<bool, StorageError> {
        if self.pending() || self.origin().is_some() {
            return Ok(false);
        }
        let Some(row) = row()? else {
            return Ok(false);
        };
        let view = self.view(at)?;
        Ok(view != row && !alike(&view, &row))
    }

    /// docs/spec/fields/lineage.yaml, Held: the texts its view holds, by which a write names each
    /// row as the view does.
    pub fn spelling(&mut self) -> Result<Texts, StorageError> {
        let mut held = FxHashSet::default();
        texts(&self.read()?, &mut held);
        Ok(Texts { held })
    }

    /// Whether its view may have moved since this last answered, at the landing sequence `since`:
    /// a text's where a cell it shows changed ([`super::view::View::moved`]), or while it shows none, as a
    /// record's verdict may key it or not; a kind's where a fold wrote its view
    /// ([`Containers::moved`]) or a landing moved its head.
    pub fn moved(&mut self, since: u64) -> Result<bool, StorageError> {
        match self {
            Self::Text(chars) => Ok(chars.view.moved() | (chars.view.total().shown == 0)),
            Self::Kinds(containers) => Ok(containers.moved()? || containers.sequence != since),
        }
    }

    /// Read again from its store after a rollback, its row may not show its view: the next pass
    /// that names it renders it (docs/spec/storage/durability.md, Cached).
    pub fn stale(&self) {
        match self {
            Self::Text(chars) => chars.view.stale(),
            Self::Kinds(containers) => containers.stale(),
        }
    }

    /// Whether it holds a record the deployment has not folded.
    #[must_use]
    pub fn pending(&self) -> bool {
        match self {
            Self::Text(chars) => !chars.records.is_empty(),
            Self::Kinds(containers) => !containers.records.is_empty(),
        }
    }

    /// Whether it holds any pending record, its own or another writer's a session or a room
    /// placed: what its store keeps under its records.
    #[must_use]
    pub fn holding(&self) -> bool {
        self.pending()
            || match self {
                Self::Text(_) => false,
                Self::Kinds(containers) => !containers.foreign.is_empty(),
            }
    }

    /// Its pending records, in counter order.
    pub fn recorded(&self) -> Box<dyn Iterator<Item = Recorded<'_>> + '_> {
        match self {
            Self::Text(chars) => Box::new(chars.records.iter().map(|(counter, record)| Recorded {
                counter,
                mutation: record.mutation(),
                stage: record.stage,
                writer: record.writer(),
                pair: record.pair(),
                emptied: record.emptied != Emptied::No,
            })),
            Self::Kinds(containers) => {
                Box::new(containers.records.values().map(|record| Recorded {
                    counter: record.counter,
                    mutation: &record.mutation,
                    stage: record.stage,
                    writer: record.writer,
                    pair: record.pair,
                    emptied: record.emptied != Emptied::No,
                }))
            }
        }
    }

    #[must_use]
    pub fn record(&self, counter: i64) -> Option<Recorded<'_>> {
        match self {
            Self::Text(chars) => chars.records.get(&counter).map(|record| Recorded {
                counter,
                mutation: record.mutation(),
                stage: record.stage,
                writer: record.writer(),
                pair: record.pair(),
                emptied: record.emptied != Emptied::No,
            }),
            Self::Kinds(containers) => containers.records.get(&counter).map(|record| Recorded {
                counter,
                mutation: &record.mutation,
                stage: record.stage,
                writer: record.writer,
                pair: record.pair,
                emptied: record.emptied != Emptied::No,
            }),
        }
    }

    /// The commands the pending record `counter` holds (docs/spec/fields/kinds.yaml, Commands).
    #[must_use]
    pub fn commands(&self, counter: i64) -> usize {
        match self {
            Self::Text(chars) => chars
                .records
                .get(&counter)
                .map_or_default(|record| record.inserts().len() + record.deletes().len()),
            Self::Kinds(containers) => containers
                .records
                .get(&counter)
                .map_or_default(|record| record.edits.iter().map(|edited| edited.ops.len()).sum()),
        }
    }

    /// The landings past `version` and the other clients' calls committed past it.
    #[must_use]
    pub fn window(&self, version: u64, client: u32) -> usize {
        match self {
            Self::Text(chars) => chars.window(version, client),
            Self::Kinds(containers) => containers.window(version, client),
        }
    }

    /// docs/spec/storage/fields/cost.md, Rendered: whether a write of the text `written` at
    /// `version` leaves the view rendering as `written` itself, so its commit renders nothing
    /// again: a text not raw, its base the view, and a value no key state maps to `null`.
    #[must_use]
    pub fn writes_view(&self, written: &Value, version: u64) -> bool {
        match (self, written) {
            (Self::Text(chars), Value::String(text)) => {
                !text.is_empty() && chars.raw.is_none() && chars.sees_view(version, 0)
            }
            _ => false,
        }
    }

    /// Writes the whole value `written` as `client`'s call in `mutation`, against its base at
    /// `version`: a record of the edit, or none when it changes nothing. A removal, `null`, writes
    /// the kind's empty value, as the deployment's hosted write of a held field does, and its
    /// record states the key gone; a write that moves only the key, a removal of the empty value
    /// or a write of it on a view showing none, is a record of no ops, so the view takes its
    /// presence from its records as it does its value (docs/spec/fields/log.yaml, Removed).
    /// `row` answers whether the row holds the field's key, asked only where no pending record
    /// states it.
    pub fn write(
        &mut self,
        written: &Value,
        version: u64,
        (client, mutation): (u32, Mutation),
        row: &mut dyn FnMut() -> Result<bool, StorageError>,
    ) -> Result<Option<i64>, StorageError> {
        let removed = matches!(written, Value::Null);
        let empty = self.empty();
        let written = if removed { &empty } else { written };
        let emptied = match (removed, *written == empty) {
            (true, _) => Emptied::Removed,
            (false, true) => Emptied::Written,
            (false, false) => Emptied::No,
        };
        // A write that changes nothing leaves the view at `written`, so only an empty one can
        // move the key.
        let spare = (emptied != Emptied::No).then(|| mutation.clone());
        let made = match self {
            Self::Text(chars) => chars.write(written, version, client, mutation)?,
            Self::Kinds(containers) => containers.write(written, version, client, mutation)?,
        };
        let moved = match spare {
            Some(mutation) if made.is_none() => {
                (removed == self.keyed().map_or_else(&mut *row, Ok)?).then_some(mutation)
            }
            _ => None,
        };
        let counter = match self {
            Self::Text(chars) => match (made, moved) {
                (Some(counter), _) => Some(counter),
                (None, Some(mutation)) => {
                    let (counter, record) = chars.commit(client, mutation);
                    chars.records.push(counter, record)?;
                    Some(counter)
                }
                (None, None) => None,
            },
            Self::Kinds(containers) => match (made, moved) {
                (Some(counter), _) => Some(counter),
                (None, Some(mutation)) => Some(containers.commit(Vec::new(), client, mutation)?),
                (None, None) => None,
            },
        };
        if let Some(counter) = counter {
            match self {
                Self::Text(chars) => {
                    if let Some(record) = chars.records.get_mut(&counter) {
                        record.emptied = emptied;
                    }
                }
                Self::Kinds(containers) => {
                    if let Some(record) = containers.records.get_mut(&counter) {
                        record.emptied = emptied;
                    }
                }
            }
        }
        Ok(counter)
    }

    /// `written` with each item its read gave from the row's document `doc`, naming no `_id`,
    /// named by the one the field holds there ([`Containers::named`]); none where it names none so.
    pub fn named(&self, written: &Value, doc: &Value) -> Result<Option<Value>, StorageError> {
        match self {
            Self::Text(_) => Ok(None),
            Self::Kinds(containers) => containers.named(written, doc),
        }
    }

    /// docs/spec/mutations/scheduler.yaml, Unreplicated
    pub fn fold(&mut self, counter: i64) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.fold(counter),
            Self::Kinds(containers) => containers.fold(counter),
        }
    }

    /// docs/spec/sync/peers.yaml, Released: the record `dot` leaves pending, folded, or, for
    /// another member's, refused, which its status cannot tell apart. A text holds no other
    /// member's record.
    pub fn forget(&mut self, dot: Dot) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => match dot.owned() {
                Some(counter) => chars.forget(counter),
                None => Ok(()),
            },
            Self::Kinds(containers) => {
                containers.forget(dot);
                Ok(())
            }
        }
    }

    /// The records `counters` the deployment refused leave the view; their revisions are the
    /// caller's to keep (docs/spec/mutations/revisions.yaml).
    pub fn refuse(&mut self, counters: &[i64]) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.refuse(counters),
            Self::Kinds(containers) => {
                for counter in counters {
                    containers.refuse(*counter);
                }
                Ok(())
            }
        }
    }

    /// The view as it showed once the record `counter` was written.
    // docs/spec/mutations/revisions.yaml, AfterImage
    pub fn image(&mut self, counter: i64) -> Result<Value, StorageError> {
        if let Some(raw) = self.raw() {
            return Ok(raw.clone());
        }
        let value = match self {
            Self::Text(chars) => Value::String(chars.image(counter)),
            Self::Kinds(containers) => containers.image(counter)?,
        };
        let keyed = self.record_removed(counter).map(|removed| !removed);
        Ok(self.shown(value, keyed))
    }

    fn record_removed(&self, counter: i64) -> Option<bool> {
        match self {
            Self::Text(chars) => chars
                .records
                .get(&counter)
                .map(|record| record.emptied == Emptied::Removed),
            Self::Kinds(containers) => containers
                .records
                .get(&counter)
                .map(|record| record.emptied == Emptied::Removed),
        }
    }

    /// C2: the first `limit` unsent records minted under the writer whose call carries them and
    /// the pair they keyed against; answers those minted now.
    pub fn mint(
        &mut self,
        limit: usize,
        writer: Writer,
        pair: Pair,
    ) -> Result<Vec<i64>, StorageError> {
        let minted = match self {
            Self::Text(chars) => chars.mint(limit, Some(writer))?.minted,
            Self::Kinds(containers) => containers.mint(limit),
        };
        match self {
            Self::Text(chars) => {
                for counter in &minted {
                    if let Some(record) = chars.records.get_mut(counter) {
                        let carried = record.carried();
                        carried.writer = Some(writer);
                        carried.pair = carried.pair.minted(pair);
                    }
                }
            }
            Self::Kinds(containers) => containers.stamp(&minted, writer, pair),
        }
        Ok(minted)
    }

    /// docs/spec/mutations/revisions.yaml, Patch
    pub fn frame(&mut self, after: i64, framed: Pair) -> i64 {
        let mut last = after;
        match self {
            Self::Text(chars) => {
                for (counter, record) in chars.records.range_mut(after.saturating_add(1)..) {
                    last = counter;
                    if record.stage.phase() == Phase::Local {
                        record.carried().pair = framed;
                    }
                }
            }
            Self::Kinds(containers) => {
                for (counter, record) in containers.records.range_mut(after.saturating_add(1)..) {
                    last = *counter;
                    if record.stage.phase() == Phase::Local {
                        record.pair = framed;
                    }
                }
            }
        }
        last
    }

    /// C3: how many of the minted unsent records one call carries within `bound` bytes.
    pub fn size(&self, bound: usize) -> Result<usize, StorageError> {
        match self {
            Self::Text(chars) => chars.size(bound),
            Self::Kinds(containers) => containers.size(bound),
        }
    }

    /// The minted record `counter`'s rows, each container's at its address; none when it is not
    /// minted.
    #[must_use]
    pub fn rows(&self, counter: i64) -> Option<Vec<Edited>> {
        match self {
            Self::Text(chars) => chars
                .records
                .get(&counter)
                .filter(|record| record.stage.phase() != Phase::Local)
                .map(|record| {
                    vec![Edited {
                        address: Vec::new(),
                        ops: record.row().to_vec(),
                    }]
                }),
            Self::Kinds(containers) => containers
                .records
                .get(&counter)
                .filter(|record| record.stage.phase() != Phase::Local)
                .map(|record| record.edits.clone()),
        }
    }

    /// The minted record `counter` goes on the wire.
    pub fn sent(&mut self, counter: i64) {
        match self {
            Self::Text(chars) => {
                if let Some(record) = chars.records.get_mut(&counter)
                    && record.stage.phase() == Phase::Minted
                {
                    record.stage.send();
                }
            }
            Self::Kinds(containers) => {
                if let Some(record) = containers.records.get_mut(&counter)
                    && record.stage.phase() == Phase::Minted
                {
                    record.stage.send();
                }
            }
        }
    }

    /// A record on the wire the deployment answered not run, or whose call closed: it leads the
    /// next call byte for byte.
    pub fn keep(&mut self, counter: i64) {
        match self {
            Self::Text(chars) => chars.keep(counter),
            Self::Kinds(containers) => containers.keep(counter),
        }
    }

    /// docs/spec/mutations/admission.yaml, Reminted
    pub fn reminted(&mut self, counter: i64, rows: Vec<Edited>) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.reminted(counter, &rows),
            Self::Kinds(containers) => containers.reminted(counter, rows),
        }
    }

    /// C6: a minted record the deployment never logged goes back to local.
    pub fn release(&mut self, counter: i64) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.release(counter),
            Self::Kinds(containers) => {
                containers.release(counter);
                Ok(())
            }
        }
    }

    /// The landings and gaps kept for a client behind the floor.
    #[must_use]
    pub fn trailing(&self) -> usize {
        match self {
            Self::Text(chars) => chars.trailing(),
            Self::Kinds(containers) => containers.trailing(),
        }
    }

    /// docs/spec/fields/log.yaml, Unrendered: the sequence its document shows while its view waits
    /// filed unrendered, which its store keeps (docs/spec/fields/base.yaml, Restart).
    #[must_use]
    pub fn shown_at(&self) -> Option<u64> {
        match self {
            Self::Text(chars) => chars.shown_at,
            Self::Kinds(containers) => containers.shown_at(),
        }
    }

    /// docs/spec/fields/base.yaml, Restart: the store's landing token of its last landing past its
    /// own calls as its store held it when it was read in, 0 for a field seeded since: a token
    /// before it names a state the field no longer holds.
    #[must_use]
    pub const fn opened(&self) -> u64 {
        match self {
            Self::Text(chars) => chars.opened,
            Self::Kinds(containers) => containers.opened(),
        }
    }

    /// docs/spec/fields/base.yaml, Restart: it landed past its own calls at the store's token
    /// `token`, which its store keeps.
    pub fn landed_at(&mut self, token: u64) {
        match self {
            Self::Text(chars) => chars.token = token,
            Self::Kinds(containers) => containers.landed_at(token),
        }
    }

    /// Its document shows the sequence `at` while its view waits filed, none once it renders.
    pub fn show(&mut self, at: Option<u64>) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.show(at),
            Self::Kinds(containers) => {
                containers.show(at);
                Ok(())
            }
        }
    }

    /// `client` applied the transition at `sequence` (build5.md §9.2).
    pub fn ack(&mut self, client: u32, sequence: u64) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.ack(client, sequence),
            Self::Kinds(containers) => {
                containers.ack(client, sequence);
                Ok(())
            }
        }
    }

    /// `client`'s port closed: it names no version any more.
    pub fn leave(&mut self, client: u32) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.leave(client),
            Self::Kinds(containers) => {
                containers.leave(client);
                Ok(())
            }
        }
    }

    /// The own record `counter`'s rows as a room frame carries them; none for a text's, which no
    /// frame carries (docs/spec/sync/peers.yaml, Ranked).
    pub fn framed(&mut self, counter: i64) -> Result<Option<Vec<u8>>, StorageError> {
        match self {
            Self::Text(_) => Ok(None),
            Self::Kinds(containers) => containers.framed(counter),
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: a room record placed ([`Containers::place_room`]);
    /// none for a text's, which no room frame carries.
    pub fn place_room(
        &mut self,
        writer: Writer,
        counter: i64,
        room: crate::held::Roomed,
        framed: (&[u8], Option<u32>),
    ) -> Result<Option<Dot>, StorageError> {
        let Self::Kinds(containers) = self else {
            return Ok(None);
        };
        containers.place_room(writer, counter, room, framed)
    }

    /// docs/spec/sync/peers.yaml, Ranked: the dot `writer`'s record `counter` is held under as a
    /// room record, none where the field holds it so for no room.
    #[must_use]
    pub fn room_dot(&self, writer: Writer, counter: i64) -> Option<Dot> {
        match self {
            Self::Text(_) => None,
            Self::Kinds(containers) => containers.roomed(writer, counter),
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed: the dictionary index of the writer own record `counter`
    /// pushes under ([`Containers::dictionary_of`]); none for a text's.
    #[must_use]
    pub fn dictionary_of(&self, counter: i64) -> Option<u32> {
        match self {
            Self::Text(_) => None,
            Self::Kinds(containers) => containers.dictionary_of(counter),
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: own records `counters` rank `room`
    /// ([`Containers::room_ranked`]); a text's fold reads no rank.
    pub fn room_ranked(
        &mut self,
        counters: &[i64],
        room: crate::held::Roomed,
    ) -> Result<(), StorageError> {
        match self {
            Self::Kinds(containers) => containers.room_ranked(counters, room),
            Self::Text(_) => Ok(()),
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: a room record the room decided leaves
    /// ([`Containers::unplace`]).
    pub fn unplace(&mut self, writer: Writer, counter: i64) -> bool {
        match self {
            Self::Kinds(containers) => containers.unplace(writer, counter),
            Self::Text(_) => false,
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed: member `place`'s writer `writer` holds `index`.
    pub fn index(&mut self, place: u32, writer: Writer, index: u32) -> Result<(), StorageError> {
        match self {
            Self::Kinds(containers) => containers.index(place, writer.tie(), index),
            Self::Text(_) => Ok(()),
        }
    }

    /// Whether member `place`'s writer `writer` holds an index here; a text field holds no placed
    /// record.
    #[must_use]
    pub fn indexed(&self, place: u32, writer: Writer) -> bool {
        match self {
            Self::Text(_) => true,
            Self::Kinds(containers) => containers.indexed(place, writer.tie()),
        }
    }

    /// Each record a room frame placed: its dot and the writer it pushes under.
    #[must_use]
    pub fn placed(&self) -> Vec<(Dot, Writer)> {
        match self {
            Self::Text(_) => Vec::new(),
            Self::Kinds(containers) => {
                let mut placed: Vec<_> = containers
                    .foreign
                    .iter()
                    .filter_map(|(dot, record)| Some((*dot, record.writer?)))
                    .collect();
                placed.sort_unstable_by_key(|(dot, _)| *dot);
                placed
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked
    #[must_use]
    pub fn decided(&self) -> Vec<Dot> {
        match self {
            Self::Text(_) => Vec::new(),
            Self::Kinds(containers) => containers
                .foreign
                .iter()
                .filter(|(_, record)| record.stage.answered())
                .map(|(dot, _)| *dot)
                .collect(),
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub fn landed_room(&mut self, dot: Dot) {
        if let Self::Kinds(containers) = self {
            containers.landed_room(dot);
        }
    }

    /// Whether its store holds it as it stands.
    #[must_use]
    pub fn flushed(&self) -> bool {
        match self {
            Self::Text(chars) => chars.flushed(),
            Self::Kinds(containers) => containers.flushed(),
        }
    }

    /// What changed since the last flush, for its store to write.
    pub fn flush(&mut self) -> Result<Flush, StorageError> {
        match self {
            Self::Text(chars) => chars.flush(),
            Self::Kinds(containers) => containers.flush(),
        }
    }
}

/// The 16 B digest of `value` as the deployment answers it beside a chunk answer's row version:
/// its encoding's under [`Domain::PLAIN`].
#[must_use]
pub fn digest(value: &Value) -> u128 {
    let mut hasher = Hasher::new(Domain::PLAIN);
    hasher.value(value);
    hasher
        .finish()
        .first_chunk()
        .copied()
        .map_or_default(u128::from_be_bytes)
}

/// Whether `row` holds `view`, each list or tree item with or without the `_id` the view names it
/// by (docs/spec/fields/kinds.yaml, Opaque).
fn alike(view: &Value, row: &Value) -> bool {
    match (view, row) {
        (Value::Object(view), Value::Object(row)) => {
            view.len() == row.len()
                && view
                    .iter()
                    .all(|(key, view)| row.get(key).is_some_and(|row| alike(view, row)))
        }
        (Value::Array(view), Value::Array(row)) => {
            view.len() == row.len()
                && view
                    .iter()
                    .zip(row)
                    .all(|(view, row)| item_alike(view, row))
        }
        _ => view == row,
    }
}

/// Whether the item `row` is `view`, with or without its `_id`.
fn item_alike(view: &Value, row: &Value) -> bool {
    let (Value::Object(view), Value::Object(row)) = (view, row) else {
        return view == row;
    };
    let unnamed = usize::from(view.get("_id").is_some() && row.get("_id").is_none());
    view.len() == row.len() + unnamed
        && view
            .iter()
            .all(|(key, view)| row.get(key).map_or(key == "_id", |row| view == row))
}

/// The texts a held field's view holds (docs/spec/fields/lineage.yaml, Held).
pub struct Texts {
    held: FxHashSet<String>,
}

impl Texts {
    /// `id` as the view names its row: `pair`, the other id of the row's lineage pair, where the
    /// view holds it and not `id`, or where `id` is the id the row was minted under (`minted`),
    /// `pair` its hosted id, and the view holds neither, as a settled row is named; none where
    /// `id` stands as written.
    #[must_use]
    pub fn spelled(&self, id: &str, pair: &str, minted: bool) -> Option<String> {
        (!self.held.contains(id) && (minted || self.held.contains(pair))).then(|| pair.to_owned())
    }
}

fn texts(value: &Value, out: &mut FxHashSet<String>) {
    match value {
        Value::String(text) => {
            out.insert(text.clone());
        }
        Value::Array(items) => {
            for item in items {
                texts(item, out);
            }
        }
        Value::Object(fields) => {
            for (_, field) in fields.iter() {
                texts(field, out);
            }
        }
        _ => {}
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unretaken() -> StorageError {
    StorageError::Invariant(
        "a rotation's retired writer holds records no answer reached under a later retired writer"
            .to_owned(),
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unmoved() -> StorageError {
    StorageError::Invariant(
        "a held record no answer reached stands under a writer whose replica is retired".to_owned(),
    )
}
