//! docs/spec/fields/log.yaml, Viewed

use rustc_hash::FxHashSet;
use sequence::chunk::fold::Edited;
use sequence::{Kind, Writer};
use value::{Domain, Hasher, Value};

use super::containers::Origin;
use super::containers::{Unkeyed, again};
use super::flush::{Flush, Stored, Tip};
use super::record::{Answer, Dot, Emptied, Mutation, Pair, Phase, Stage, Version};
use super::{Chars, Containers, Saved, Shows};
use crate::error::StorageError;

pub enum Field {
    Text(Box<Chars>),
    Kinds(Box<Containers>),
}

#[derive(Clone, Copy, Debug)]
pub struct Recorded<'a> {
    pub counter: i64,
    pub mutation: &'a Mutation,
    pub stage: Stage,
    pub writer: Option<Writer>,
    pub pair: Pair,
    /// docs/spec/fields/log.yaml, Removed
    pub emptied: bool,
}

/// docs/spec/storage/ids.md, First
pub type Local<'a> = dyn FnMut(&mut Value) -> Result<(), StorageError> + 'a;

/// docs/spec/storage/fields/cost.md, Rendered
#[derive(Clone, Debug)]
pub struct Rendition {
    stamp: (u64, Option<u64>),
    value: Value,
}

impl Field {
    /// docs/spec/fields/log.yaml, Raw
    pub fn seed(kind: &Kind, value: Option<&Value>) -> Result<Self, StorageError> {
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

    /// docs/spec/fields/log.yaml, Digested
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

    /// docs/spec/fields/log.yaml, Rekeyed
    #[must_use]
    pub fn foreign(&self, born: u128) -> bool {
        match self {
            Self::Text(chars) => chars.origin.is_some_and(|origin| origin != born),
            Self::Kinds(containers) => containers
                .origin
                .is_some_and(|origin| !origin.named && origin.digest != born),
        }
    }

    /// docs/spec/fields/log.yaml, Flipped
    pub const fn started(&mut self) {
        match self {
            Self::Text(chars) => chars.origin = None,
            Self::Kinds(containers) => containers.origin = None,
        }
    }

    /// docs/spec/fields/log.yaml, Reseeded
    pub fn stood(&mut self, control: Version) {
        match self {
            Self::Text(chars) => chars.control = Some(control),
            Self::Kinds(containers) if containers.control != Some(control) => {
                containers.control = Some(control);
                containers.unsaved_token = true;
            }
            Self::Kinds(_) => {}
        }
    }

    /// docs/spec/fields/log.yaml, Reseeded
    #[must_use]
    pub const fn control(&self) -> Option<Version> {
        match self {
            Self::Text(chars) => chars.control,
            Self::Kinds(containers) => containers.control,
        }
    }

    /// docs/spec/fields/log.yaml, Sown
    #[must_use]
    pub const fn seeded(&self) -> bool {
        match self {
            Self::Text(_) => false,
            Self::Kinds(containers) => containers.seeded(),
        }
    }

    /// docs/spec/fields/log.yaml, Sown
    pub fn stand(&mut self) {
        if let Self::Kinds(containers) = self {
            containers.stand();
        }
    }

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

    /// docs/spec/fields/kinds.yaml, Unwritten
    #[must_use]
    pub fn unwritten(&self) -> Option<Value> {
        match self {
            Self::Text(_) => Kind::Text.empty(),
            Self::Kinds(containers) => containers.kind.empty(),
        }
    }

    /// docs/spec/fields/base.yaml, Restart
    #[must_use]
    pub const fn sequence(&self) -> u64 {
        match self {
            Self::Text(chars) => chars.sequence,
            Self::Kinds(containers) => containers.sequence,
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed
    #[must_use]
    pub const fn own(&self) -> Option<u32> {
        match self {
            Self::Text(chars) => chars.own,
            Self::Kinds(containers) => containers.own,
        }
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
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

    /// docs/spec/sync/reclaim.yaml, Rotate; docs/spec/fields/log.yaml, Removed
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

    /// docs/spec/sync/reclaim.yaml, Owners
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

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn retake(&mut self, sealed: Writer) -> Result<(Vec<i64>, Vec<Unkeyed>), StorageError> {
        let (floor, last) = {
            let owners = self.owners();
            if !owners.retires(sealed) {
                return Ok((Vec::new(), Vec::new()));
            }
            let mut retired = owners.retired().rev();
            match retired.next() {
                Some(last) if last.writer == sealed && owners.ranges(sealed).nth(1).is_none() => (
                    retired.next().map_or(i64::MIN, |before| before.through),
                    last.through,
                ),
                _ => return Err(unretaken()),
            }
        };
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

    fn unanswered_minted(&self, from: i64, to: i64) -> Vec<i64> {
        self.recorded()
            .filter(|record| record.counter > from && record.counter <= to)
            .filter(|record| record.stage == Stage::Minted(Answer::Unanswered))
            .map(|record| record.counter)
            .collect()
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    #[must_use]
    pub fn stranded(&self, sealed: &[Writer]) -> Vec<i64> {
        self.stranding(sealed)
            .into_iter()
            .map(|(counter, _)| counter)
            .collect()
    }

    /// docs/spec/sync/reclaim.yaml, Owners; docs/spec/principles.yaml, Cost
    #[must_use]
    pub fn stranding(&self, sealed: &[Writer]) -> Vec<(i64, Option<Writer>)> {
        let owners = self.owners();
        let mut retired = owners.retired().peekable();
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

    /// docs/spec/mutations/revisions.yaml, Archive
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

    #[must_use]
    pub fn unanswered(&self) -> bool {
        self.recorded()
            .any(|record| !record.stage.landed() && self.owners().of(record.counter).is_none())
    }

    /// docs/spec/fields/log.yaml, Unshown
    #[must_use]
    pub fn unsent(&self) -> Vec<i64> {
        self.recorded()
            .filter(|record| record.stage == Stage::Local)
            .map(|record| record.counter)
            .filter(|counter| self.owners().of(*counter).is_none())
            .collect()
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn write_as(&mut self, writer: Writer) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.write_as(writer),
            Self::Kinds(containers) => containers.write_as(writer),
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn named_as(&mut self, writer: Writer, index: u32) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.named_as(writer, index),
            Self::Kinds(containers) => containers.named_as(writer, index),
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub const fn whole(&mut self) {
        if let Self::Kinds(containers) = self {
            containers.whole();
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub const fn owners(&self) -> &super::Owners {
        match self {
            Self::Text(chars) => &chars.owners,
            Self::Kinds(containers) => &containers.owners,
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub fn writer_of(&self, counter: i64) -> Option<Writer> {
        self.owners().writer_of(counter)
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub fn unnamed(&self, writer: Writer) -> bool {
        self.owners().unnamed(writer)
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn unlisted(&mut self, writer: Writer) {
        let owners = self.owners();
        if !owners.unnamed_entry(writer)
            || owners.ranges(writer).any(|(from, through)| {
                self.recorded_from(from)
                    .next()
                    .is_some_and(|record| record.counter <= through)
            })
        {
            return;
        }
        match self {
            Self::Text(chars) => chars.unlist(writer),
            Self::Kinds(containers) => containers.unlist(writer),
        }
    }

    /// docs/spec/fields/log.yaml, Raw
    #[must_use]
    pub fn raw(&self) -> Option<&Value> {
        match self {
            Self::Text(chars) => chars.raw.as_deref(),
            Self::Kinds(containers) => containers.raw.as_deref(),
        }
    }

    /// docs/spec/fields/log.yaml, Raw
    pub fn raw_as(&mut self, raw: Option<Box<Value>>) {
        match self {
            Self::Text(chars) => chars.raw_as(raw),
            Self::Kinds(containers) => containers.raw_as(raw),
        }
    }

    /// docs/spec/fields/log.yaml, Removed
    #[must_use]
    pub fn empty(&self) -> Value {
        match self {
            Self::Text(_) => Value::String(String::new()),
            Self::Kinds(containers) => containers.kind.empty().unwrap_or(Value::Null),
        }
    }

    /// docs/spec/fields/log.yaml, Removed
    #[must_use]
    pub fn keyed(&self) -> Option<bool> {
        match self {
            Self::Text(chars) => chars.presence(),
            Self::Kinds(containers) => containers
                .records
                .values()
                .next_back()
                .filter(|record| !record.stage.answered())
                .map(|record| record.emptied != Emptied::Removed),
        }
    }

    /// docs/spec/fields/log.yaml, Removed
    #[must_use]
    pub fn rowed(&self, view: &Value) -> bool {
        self.keyed().is_none() && (!self.unreleased() || *view == self.empty())
    }

    /// docs/spec/fields/log.yaml, Removed
    #[must_use]
    pub fn began(&self) -> Option<bool> {
        match self {
            Self::Text(chars) => chars
                .records
                .values()
                .next_back()
                .filter(|record| !record.stage.answered())
                .map(|record| record.began),
            Self::Kinds(containers) => containers
                .records
                .values()
                .next_back()
                .into_iter()
                .chain(containers.foreign.values())
                .find(|record| !record.stage.answered())
                .map(|record| record.began),
        }
    }

    /// docs/spec/fields/log.yaml, Removed; docs/spec/sync/peers.yaml, Placed
    pub fn begun(&mut self, dot: Dot, began: bool) {
        if let Self::Kinds(containers) = self
            && let Some(record) = containers.foreign.get_mut(&dot)
        {
            record.began = began;
        }
    }

    /// docs/spec/sync/peers.yaml, Placed, Dropped
    fn unreleased(&self) -> bool {
        match self {
            Self::Text(_) => false,
            Self::Kinds(containers) => containers
                .foreign
                .values()
                .any(|record| !record.stage.answered()),
        }
    }

    /// docs/spec/fields/log.yaml, Removed
    pub fn answered(&mut self, counter: i64) {
        match self {
            Self::Text(chars) => {
                if let Some(record) = chars.records.get_mut(&counter) {
                    record.stage.settle(Answer::Answered);
                }
            }
            Self::Kinds(containers) => {
                if let Some(record) = containers.records.get_mut(counter) {
                    record.stage.settle(Answer::Answered);
                }
            }
        }
    }

    /// docs/spec/fields/log.yaml, Prepared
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

    /// docs/spec/fields/log.yaml, Raw, Removed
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

    /// docs/spec/fields/log.yaml, Unrendered; docs/spec/fields/base.yaml, Device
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

    fn shown(&self, value: Value, keyed: Option<bool>) -> Value {
        if keyed == Some(false) && value == self.empty() {
            Value::Null
        } else {
            value
        }
    }

    /// docs/spec/fields/base.yaml, Device, Trailed
    pub fn shows(
        &mut self,
        row: Option<&Value>,
        at: Option<u64>,
        (rendering, local): (&mut Option<Rendition>, &mut Local<'_>),
    ) -> Result<Basis, StorageError> {
        if self.pending() {
            let mut view = self.view(at)?;
            if row.is_none() && self.keyed().is_none() && view == self.empty() {
                return Ok(Basis::Fold(Some(Value::Null)));
            }
            local(&mut view)?;
            return Ok(Basis::Fold(Some(view)));
        }
        let (Some(row), None) = (row, self.origin()) else {
            return Ok(Basis::Seed);
        };
        let stamp = (self.sequence(), at);
        let view = match rendering {
            Some(kept) if kept.stamp == stamp && !self.holding() => kept.value.clone(),
            _ => {
                let mut view = self.view(at)?;
                local(&mut view)?;
                if matches!(self, Self::Kinds(_)) {
                    *rendering = (!self.holding()).then(|| Rendition {
                        stamp,
                        value: view.clone(),
                    });
                }
                view
            }
        };
        Ok(if view == *row {
            Basis::Fold(None)
        } else if alike(&view, row) {
            Basis::Fold(Some(view))
        } else {
            Basis::Page
        })
    }

    /// docs/spec/fields/lineage.yaml, Held
    pub fn spelling(&mut self) -> Result<Texts, StorageError> {
        let mut held = FxHashSet::default();
        texts(&self.read()?, &mut held);
        Ok(Texts { held })
    }

    /// docs/spec/fields/held.yaml, Moved
    pub fn moved(&mut self, since: u64) -> Result<bool, StorageError> {
        match self {
            Self::Text(chars) => Ok(chars.view.moved()),
            Self::Kinds(containers) => Ok(containers.moved()? || containers.sequence != since),
        }
    }

    /// docs/spec/storage/durability.md, Cached
    pub fn stale(&self) {
        match self {
            Self::Text(chars) => chars.view.stale(),
            Self::Kinds(containers) => containers.stale(),
        }
    }

    #[must_use]
    pub fn pending(&self) -> bool {
        match self {
            Self::Text(chars) => !chars.records.is_empty(),
            Self::Kinds(containers) => !containers.records.is_empty(),
        }
    }

    /// docs/spec/sync/driver.yaml, Follow
    #[must_use]
    pub fn queued(&self) -> Option<i64> {
        let (counter, stage) = match self {
            Self::Text(chars) => chars
                .records
                .iter()
                .next_back()
                .map(|(counter, record)| (counter, record.stage))?,
            Self::Kinds(containers) => containers
                .records
                .values()
                .next_back()
                .map(|record| (record.counter, record.stage))?,
        };
        (!stage.answered()).then_some(counter)
    }

    /// docs/spec/sync/driver.yaml, Follow
    #[must_use]
    pub fn awaits(&self, counter: i64) -> bool {
        match self {
            Self::Text(chars) => chars
                .records
                .get(&counter)
                .is_some_and(|record| !record.stage.answered()),
            Self::Kinds(containers) => containers
                .records
                .get(&counter)
                .is_some_and(|record| !record.stage.answered()),
        }
    }

    #[must_use]
    pub fn holding(&self) -> bool {
        self.pending()
            || match self {
                Self::Text(_) => false,
                Self::Kinds(containers) => !containers.foreign.is_empty(),
            }
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    #[must_use]
    pub const fn counter(&self) -> i64 {
        match self {
            Self::Text(chars) => chars.counter,
            Self::Kinds(containers) => containers.counter,
        }
    }

    /// docs/spec/sync/reclaim.yaml, Ahead
    pub fn copied(&mut self, folded: i64, index: Option<u32>) {
        match self {
            Self::Text(chars) => chars.counter = chars.counter.max(folded),
            Self::Kinds(containers) => containers.copied(folded, index),
        }
    }

    /// docs/spec/sync/reclaim.yaml, Ahead
    #[must_use]
    pub const fn copy(&self) -> Option<u32> {
        match self {
            Self::Text(_) => None,
            Self::Kinds(containers) => containers.copied,
        }
    }

    pub fn recorded(&self) -> Box<dyn Iterator<Item = Recorded<'_>> + '_> {
        self.recorded_from(i64::MIN)
    }

    pub fn recorded_from(&self, from: i64) -> Box<dyn Iterator<Item = Recorded<'_>> + '_> {
        match self {
            Self::Text(chars) => {
                Box::new(
                    chars
                        .records
                        .range(from..)
                        .map(|(counter, record)| Recorded {
                            counter,
                            mutation: record.mutation(),
                            stage: record.stage,
                            writer: record.writer(),
                            pair: record.pair(),
                            emptied: record.emptied != Emptied::No,
                        }),
                )
            }
            Self::Kinds(containers) => Box::new(containers.records.range(from..).map(
                |(_, record)| Recorded {
                    counter: record.counter,
                    mutation: &record.mutation,
                    stage: record.stage,
                    writer: record.writer,
                    pair: record.pair,
                    emptied: record.emptied != Emptied::No,
                },
            )),
        }
    }

    #[must_use]
    pub fn record(&self, counter: i64) -> Option<Recorded<'_>> {
        self.recorded_from(counter)
            .next()
            .filter(|record| record.counter == counter)
    }

    /// docs/spec/fields/kinds.yaml, Commands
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

    /// docs/spec/fields/base.yaml, Device
    #[must_use]
    pub fn window(&self, version: u64, client: u32) -> usize {
        match self {
            Self::Text(chars) => chars.window(version, client),
            Self::Kinds(containers) => containers.window(version, client),
        }
    }

    /// docs/spec/storage/fields/cost.md, Rendered
    #[must_use]
    pub fn writes_view(&self, written: &Value, version: u64) -> bool {
        match (self, written) {
            (Self::Text(chars), Value::String(text)) => {
                !text.is_empty() && chars.raw.is_none() && chars.sees_view(version, 0)
            }
            _ => false,
        }
    }

    /// docs/spec/fields/log.yaml, Removed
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
        let spare = (emptied != Emptied::No).then(|| mutation.clone());
        let began = match self.began() {
            Some(began) => began,
            None => !row()?,
        };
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
                        (record.emptied, record.began) = (emptied, began);
                    }
                }
                Self::Kinds(containers) => {
                    if let Some(record) = containers.records.get_mut(counter) {
                        (record.emptied, record.began) = (emptied, began);
                    }
                }
            }
        }
        Ok(counter)
    }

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

    /// docs/spec/sync/peers.yaml, Left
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

    /// docs/spec/mutations/revisions.yaml, Archive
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

    /// docs/spec/mutations/revisions.yaml, Shown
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

    /// docs/spec/fields/held.yaml, Minted
    pub fn mint(
        &mut self,
        from: i64,
        limit: usize,
        writer: Writer,
        pair: Pair,
    ) -> Result<Vec<i64>, StorageError> {
        #[cfg(feature = "counters")]
        let _phase = crate::Phase::enter("held mint");
        let minted = match self {
            Self::Text(chars) => chars.mint(from, limit, Some(writer))?.minted,
            Self::Kinds(containers) => containers.mint(from, limit),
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

    /// docs/spec/fields/log.yaml, Issued
    pub fn sent(&mut self, counter: i64, through: i64) {
        match self {
            Self::Text(chars) => {
                if let Some(record) = chars.records.get_mut(&counter)
                    && record.stage.phase() == Phase::Minted
                {
                    record.stage.send();
                    if let Some(pushed) = record.carried_mut() {
                        pushed.through = through;
                    }
                }
            }
            Self::Kinds(containers) => {
                if let Some(record) = containers.records.get_mut(counter)
                    && record.stage.phase() == Phase::Minted
                {
                    record.stage.send();
                }
            }
        }
    }

    /// docs/spec/fields/held.yaml, Reissued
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

    /// docs/spec/fields/held.yaml, Released
    pub fn release(&mut self, counter: i64) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.release(counter),
            Self::Kinds(containers) => {
                containers.release(counter);
                Ok(())
            }
        }
    }

    /// docs/spec/fields/held.yaml, Floored
    #[must_use]
    pub fn trailing(&self) -> usize {
        match self {
            Self::Text(chars) => chars.trailing(),
            Self::Kinds(containers) => containers.trailing(),
        }
    }

    /// docs/spec/fields/log.yaml, Unrendered; docs/spec/fields/base.yaml, Restart, Trailed
    #[must_use]
    pub const fn stands(&self) -> Shows {
        match self {
            Self::Text(chars) => chars.stands,
            Self::Kinds(containers) => containers.stands(),
        }
    }

    /// docs/spec/fields/base.yaml, Restart
    #[must_use]
    pub const fn opened(&self) -> u64 {
        match self {
            Self::Text(chars) => chars.opened,
            Self::Kinds(containers) => containers.opened(),
        }
    }

    /// docs/spec/fields/base.yaml, Restart
    #[must_use]
    pub const fn carried(&self, since: u64) -> bool {
        since
            < match self {
                Self::Text(chars) => chars.carried,
                Self::Kinds(containers) => containers.carried(),
            }
    }

    /// docs/spec/fields/base.yaml, Restart
    pub fn landed_at(&mut self, token: u64) {
        match self {
            Self::Text(chars) => chars.token = token,
            Self::Kinds(containers) => containers.landed_at(token),
        }
    }

    /// docs/spec/fields/base.yaml, Restart
    pub fn show(&mut self, stands: Shows) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.show(stands),
            Self::Kinds(containers) => {
                containers.show(stands);
                Ok(())
            }
        }
    }

    /// docs/spec/fields/held.yaml, Floored
    pub fn ack(&mut self, client: u32, sequence: u64) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.ack(client, sequence),
            Self::Kinds(containers) => {
                containers.ack(client, sequence);
                Ok(())
            }
        }
    }

    /// docs/spec/fields/held.yaml, Floored
    pub fn leave(&mut self, client: u32) -> Result<(), StorageError> {
        match self {
            Self::Text(chars) => chars.leave(client),
            Self::Kinds(containers) => {
                containers.leave(client);
                Ok(())
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub fn framed(&mut self, counter: i64) -> Result<Option<Vec<u8>>, StorageError> {
        match self {
            Self::Text(_) => Ok(None),
            Self::Kinds(containers) => containers.framed(counter),
        }
    }

    /// docs/spec/sync/peers.yaml, Enrolled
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

    /// docs/spec/sync/peers.yaml, Placed
    pub fn fed(&mut self, writer: Writer, counter: i64) -> bool {
        match self {
            Self::Text(_) => false,
            Self::Kinds(containers) => containers.fed(writer, counter),
        }
    }

    /// docs/spec/sync/peers.yaml, Placed
    #[must_use]
    pub fn members(&self) -> std::collections::BTreeSet<Writer> {
        match self {
            Self::Text(_) => std::collections::BTreeSet::new(),
            Self::Kinds(containers) => containers.members(),
        }
    }

    /// docs/spec/sync/peers.yaml, Enrolled
    #[must_use]
    pub fn room_dot(&self, writer: Writer, counter: i64) -> Option<Dot> {
        match self {
            Self::Text(_) => None,
            Self::Kinds(containers) => containers.roomed(writer, counter),
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed
    #[must_use]
    pub fn dictionary_of(&self, counter: i64) -> Option<u32> {
        match self {
            Self::Text(_) => None,
            Self::Kinds(containers) => containers.dictionary_of(counter),
        }
    }

    /// docs/spec/sync/peers.yaml, Folded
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

    /// docs/spec/sync/peers.yaml, Dropped
    pub fn unplace(&mut self, writer: Writer, counter: i64) -> bool {
        match self {
            Self::Kinds(containers) => containers.unplace(writer, counter),
            Self::Text(_) => false,
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn index(&mut self, place: u32, writer: Writer, index: u32) -> Result<(), StorageError> {
        match self {
            Self::Kinds(containers) => containers.index(place, writer.tie(), index),
            Self::Text(_) => Ok(()),
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed
    #[must_use]
    pub fn indexed(&self, place: u32, writer: Writer) -> bool {
        match self {
            Self::Text(_) => true,
            Self::Kinds(containers) => containers.indexed(place, writer.tie()),
        }
    }

    /// docs/spec/sync/peers.yaml, Placed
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

    /// docs/spec/sync/peers.yaml, Dropped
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

    /// docs/spec/sync/peers.yaml, Dropped
    pub fn landed_room(&mut self, dot: Dot) {
        if let Self::Kinds(containers) = self {
            containers.landed_room(dot);
        }
    }

    /// docs/spec/fields/held.yaml, Flushed
    #[must_use]
    pub fn flushed(&self) -> bool {
        match self {
            Self::Text(chars) => chars.flushed(),
            Self::Kinds(containers) => containers.flushed(),
        }
    }

    /// docs/spec/fields/held.yaml, Flushed
    pub fn flush(&mut self) -> Result<Flush, StorageError> {
        #[cfg(feature = "counters")]
        let _phase = crate::Phase::enter("held flush");
        match self {
            Self::Text(chars) => chars.flush(),
            Self::Kinds(containers) => containers.flush(),
        }
    }
}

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

/// docs/spec/fields/base.yaml, Device, Trailed
#[derive(Debug)]
pub enum Basis {
    Fold(Option<Value>),
    Page,
    Seed,
}

/// docs/spec/fields/kinds.yaml, Opaque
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

/// docs/spec/fields/lineage.yaml, Held
pub struct Texts {
    held: FxHashSet<String>,
}

impl Texts {
    /// docs/spec/fields/lineage.yaml, Pair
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
