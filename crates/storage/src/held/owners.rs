//! docs/spec/sync/reclaim.yaml, Owners

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;
use sequence::Writer;
use sequence::chunk::key::{Inc, Tie};
use value::{Reader, Refusal, Writer as Bytes};

use super::flush::Doc;
use super::runs::Runs;
use crate::error::StorageError;

/// docs/spec/sync/peers.yaml, Indexed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retired {
    pub writer: Writer,
    pub index: Option<u32>,
    pub held: u32,
    pub through: i64,
    pub minted: i64,
    pub framed: bool,
    /// docs/spec/principles.yaml, Explicit
    pub ordinal: u64,
}

impl Retired {
    #[must_use]
    pub fn holds(&self) -> u32 {
        self.index.unwrap_or(self.held)
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.raw(&self.writer.0);
        out.option(self.index.as_ref(), &mut |out, index| out.u32(*index));
        out.u32(self.held);
        out.i64(self.through);
        out.i64(self.minted);
        out.bool(self.framed);
        out.u64(self.ordinal);
        out.finish()
    }

    fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let retired = Self {
            writer: Writer(reader.array()?),
            index: reader.option(&mut |reader| reader.u32())?,
            held: reader.u32()?,
            through: reader.i64()?,
            minted: reader.i64()?,
            framed: reader.bool()?,
            ordinal: reader.u64()?,
        };
        reader.finish()?;
        Ok(retired)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Owners {
    pub writer: Option<Writer>,
    /// docs/spec/sync/reclaim.yaml, Owners; docs/spec/principles.yaml, Explicit
    retired: BTreeMap<u64, Retired>,
    /// docs/spec/principles.yaml, Cost
    throughs: BTreeSet<(i64, u64)>,
    /// docs/spec/principles.yaml, Cost
    entries: FxHashMap<Writer, BTreeSet<u64>>,
    /// docs/spec/principles.yaml, Cost
    unnamed_at: BTreeSet<u64>,
    /// docs/spec/principles.yaml, Cost
    unnamed_of: FxHashMap<Writer, BTreeSet<u64>>,
    /// docs/spec/principles.yaml, Cost
    unnamed_ties: FxHashMap<Tie, Writer>,
    /// docs/spec/principles.yaml, Cost
    indexes: FxHashMap<u32, usize>,
    /// docs/spec/sync/peers.yaml, Indexed
    unframed: BTreeSet<u64>,
    /// docs/spec/fields/held.yaml, Flushed
    unsaved: BTreeSet<u64>,
    pub framed: Option<Writer>,
    /// docs/spec/sync/peers.yaml, Indexed
    pub spent: BTreeMap<Tie, u32>,
    /// docs/spec/sync/peers.yaml, Indexed
    pub(super) taken: Runs,
    /// docs/spec/principles.yaml, Explicit
    ordinal: u64,
}

/// docs/spec/sync/peers.yaml, Indexed
pub(super) const RETIRED: u32 = u32::MAX - 1;

/// docs/spec/principles.yaml, Cost
#[cfg(feature = "counters")]
pub static OWNED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(feature = "counters")]
pub(super) fn owned(read: usize) {
    OWNED.fetch_add(read as u64, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(feature = "counters"))]
pub(super) const fn owned(_: usize) {}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn exhausted() -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        "a field holds a writer under every index past its dictionary's".to_owned(),
    )
}

impl Owners {
    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn retired(&self) -> impl DoubleEndedIterator<Item = &Retired> + ExactSizeIterator + '_ {
        owned(self.retired.len());
        self.retired.values()
    }

    /// docs/spec/principles.yaml, Cost
    fn indexed(&mut self) {
        self.throughs.clear();
        self.entries.clear();
        self.unnamed_at.clear();
        self.unnamed_of.clear();
        self.unnamed_ties.clear();
        self.indexes.clear();
        self.unframed.clear();
        for (ordinal, retired) in &self.retired {
            self.throughs.insert((retired.through, *ordinal));
            self.entries
                .entry(retired.writer)
                .or_default()
                .insert(*ordinal);
            if let Some(index) = retired.index {
                *self.indexes.entry(index).or_default() += 1;
            } else {
                self.unnamed_at.insert(*ordinal);
                self.unnamed_of
                    .entry(retired.writer)
                    .or_default()
                    .insert(*ordinal);
                self.unnamed_ties
                    .insert(retired.writer.tie(), retired.writer);
            }
            if !retired.framed {
                self.unframed.insert(*ordinal);
            }
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub fn retires(&self, writer: Writer) -> bool {
        owned(1);
        self.entries.contains_key(&writer)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    #[must_use]
    pub fn holds(&self, index: u32) -> bool {
        owned(1);
        self.indexes.contains_key(&index)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn name(&mut self, writer: Writer, index: u32) -> Option<Retired> {
        owned(1);
        let at = *self.entries.get(&writer)?.first()?;
        let retired = self.retired.get_mut(&at)?;
        if retired.index.is_some() {
            return None;
        }
        retired.index = Some(index);
        let named = *retired;
        self.unnamed_at.remove(&at);
        self.drop_unnamed(writer, at);
        *self.indexes.entry(index).or_default() += 1;
        self.unsaved.insert(at);
        self.untie(writer);
        Some(named)
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn untie(&mut self, writer: Writer) {
        if !self.unnamed_entry(writer) && self.unnamed_ties.get(&writer.tie()) == Some(&writer) {
            self.unnamed_ties.remove(&writer.tie());
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn drop_unnamed(&mut self, writer: Writer, ordinal: u64) {
        if let Some(at) = self.unnamed_of.get_mut(&writer) {
            at.remove(&ordinal);
            if at.is_empty() {
                self.unnamed_of.remove(&writer);
            }
        }
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn retake(&mut self, through: i64) -> Option<Retired> {
        let mut last = self.retired.last_entry()?;
        let ordinal = *last.key();
        let retired = last.get_mut();
        let taken = *retired;
        retired.through = through;
        self.throughs.remove(&(taken.through, ordinal));
        self.throughs.insert((through, ordinal));
        self.unsaved.insert(ordinal);
        Some(taken)
    }

    #[must_use]
    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn of(&self, counter: i64) -> Option<&Retired> {
        owned(1);
        let (_, ordinal) = self.throughs.range((counter, 0)..).next()?;
        self.retired.get(ordinal)
    }

    #[must_use]
    pub fn minter(&self, counter: i64) -> Option<&Retired> {
        self.retired
            .values()
            .inspect(|_| owned(1))
            .find(|retired| counter < retired.minted)
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub fn writer_of(&self, counter: i64) -> Option<Writer> {
        self.of(counter)
            .map(|retired| retired.writer)
            .or(self.writer)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn retire(
        &mut self,
        index: Option<u32>,
        through: i64,
        minted: i64,
    ) -> Result<Option<Retired>, StorageError> {
        let Some(writer) = self.writer else {
            return Ok(None);
        };
        self.retirable()?;
        let ordinal = self.ordinal;
        let held = self.taken.highest(RETIRED, 0).ok_or_else(exhausted)?;
        self.taken.hold(held);
        let retired = Retired {
            writer,
            index,
            held,
            through,
            minted,
            framed: self.framed == Some(writer),
            ordinal,
        };
        self.ordinal += 1;
        self.entries.entry(writer).or_default().insert(ordinal);
        if let Some(index) = index {
            *self.indexes.entry(index).or_default() += 1;
        } else {
            self.unnamed_at.insert(ordinal);
            self.unnamed_of.entry(writer).or_default().insert(ordinal);
            self.unnamed_ties.insert(writer.tie(), writer);
        }
        if !retired.framed {
            self.unframed.insert(ordinal);
        }
        self.throughs.insert((through, ordinal));
        self.unsaved.insert(ordinal);
        self.retired.insert(ordinal, retired);
        Ok(Some(retired))
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn retirable(&self) -> Result<(), StorageError> {
        if self.writer.is_none() {
            return Ok(());
        }
        if u32::try_from(self.ordinal).is_err() {
            return Err(exhausted());
        }
        self.taken
            .highest(RETIRED, 0)
            .map(drop)
            .ok_or_else(exhausted)
    }

    #[must_use]
    pub const fn taken(&self) -> &Runs {
        &self.taken
    }

    /// docs/spec/sync/peers.yaml, Indexed
    #[must_use]
    pub fn index_of(&self, tie: Tie) -> Option<u32> {
        self.retired
            .values()
            .find(|retired| retired.writer.tie() == tie)
            .map(Retired::holds)
            .or_else(|| self.spent.get(&tie).copied())
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn frame(&mut self) -> bool {
        let mut marked = self.writer.is_some() && self.framed != self.writer;
        self.framed = self.writer;
        for ordinal in std::mem::take(&mut self.unframed) {
            if let Some(retired) = self.retired.get_mut(&ordinal) {
                retired.framed = true;
                self.unsaved.insert(ordinal);
                marked = true;
            }
        }
        marked
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn remove(&mut self, ordinal: u64) -> bool {
        let Some(retired) = self.retired.remove(&ordinal) else {
            return false;
        };
        self.taken.free(retired.held);
        if let Some(index) = retired.index {
            if retired.framed {
                self.spent.insert(retired.writer.tie(), index);
            }
            if let Some(count) = self.indexes.get_mut(&index) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    self.indexes.remove(&index);
                }
            }
        }
        self.throughs.remove(&(retired.through, ordinal));
        self.unframed.remove(&ordinal);
        if let Some(at) = self.entries.get_mut(&retired.writer) {
            at.remove(&ordinal);
            if at.is_empty() {
                self.entries.remove(&retired.writer);
            }
        }
        if self.unnamed_at.remove(&ordinal) {
            self.drop_unnamed(retired.writer, ordinal);
            self.untie(retired.writer);
        }
        self.unsaved.insert(ordinal);
        true
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn spend(&mut self, writer: Writer) -> bool {
        let ordinals = self.entries.get(&writer).cloned().unwrap_or_default();
        owned(ordinals.len());
        let mut spent = false;
        for ordinal in ordinals {
            spent |= self.remove(ordinal);
        }
        spent
    }

    /// docs/spec/sync/reclaim.yaml, Owners; docs/spec/fields/held.yaml, Flushed
    pub fn retire_unheld(
        &mut self,
        left: impl IntoIterator<Item = i64>,
        holds: &dyn Fn(i64, i64) -> bool,
    ) -> bool {
        let mut touched = self.unsaved.clone();
        touched.extend(
            left.into_iter()
                .filter_map(|counter| self.of(counter).map(|retired| retired.ordinal)),
        );
        let mut spent = false;
        for ordinal in touched {
            owned(1);
            let Some(retired) = self.retired.get(&ordinal) else {
                continue;
            };
            if retired.index.is_none() {
                continue;
            }
            let from = self
                .retired
                .range(..ordinal)
                .next_back()
                .map_or(i64::MIN, |(_, before)| before.through);
            if !holds(from.saturating_add(1), retired.through) {
                spent |= self.remove(ordinal);
            }
        }
        spent
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub fn unnamed(&self, writer: Writer) -> bool {
        owned(1);
        let before = self
            .entries
            .get(&writer)
            .and_then(|at| at.first().copied())
            .unwrap_or(u64::MAX);
        self.unnamed_at.first().is_some_and(|first| *first < before)
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub fn unnamed_entry(&self, writer: Writer) -> bool {
        owned(1);
        self.unnamed_of.contains_key(&writer)
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn ranges(&self, writer: Writer) -> impl Iterator<Item = (i64, i64)> + '_ {
        self.entries
            .get(&writer)
            .into_iter()
            .flatten()
            .filter_map(|at| {
                owned(1);
                let from = self
                    .retired
                    .range(..*at)
                    .next_back()
                    .map_or(i64::MIN, |(_, before)| before.through.saturating_add(1));
                Some((from, self.retired.get(at)?.through))
            })
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub fn unnamed_tie(&self, tie: Tie) -> Option<Writer> {
        owned(1);
        self.unnamed_ties.get(&tie).copied()
    }

    /// docs/spec/sync/reclaim.yaml, Owners; docs/spec/principles.yaml, Explicit
    #[must_use]
    pub const fn ordinal(&self) -> u64 {
        self.ordinal
    }

    /// docs/spec/sync/reclaim.yaml, Owners; docs/spec/principles.yaml, Explicit
    pub fn unnamed_from(&self, ordinal: u64) -> impl Iterator<Item = Writer> + '_ {
        self.unnamed_at.range(ordinal..).filter_map(|at| {
            owned(1);
            self.retired.get(at).map(|retired| retired.writer)
        })
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn unnamed_writers(&self) -> impl Iterator<Item = Writer> + '_ {
        self.unnamed_at.iter().filter_map(|at| {
            owned(1);
            self.retired.get(at).map(|retired| retired.writer)
        })
    }

    /// docs/spec/fields/held.yaml, Flushed
    #[must_use]
    pub fn flushed(&self) -> bool {
        self.unsaved.is_empty()
    }

    /// docs/spec/fields/held.yaml, Flushed
    #[must_use]
    pub fn head(&self) -> Self {
        Self {
            writer: self.writer,
            framed: self.framed,
            spent: self.spent.clone(),
            ordinal: self.ordinal,
            ..Self::default()
        }
    }

    /// docs/spec/fields/held.yaml, Flushed
    pub fn flush(
        &mut self,
        docs: &mut Vec<(u32, Doc, Inc, Option<Vec<u8>>)>,
    ) -> Result<(), StorageError> {
        for ordinal in std::mem::take(&mut self.unsaved) {
            let number = u32::try_from(ordinal).map_err(|_| exhausted())?;
            docs.push((
                0,
                Doc::Retired,
                number,
                self.retired.get(&ordinal).map(Retired::encode),
            ));
        }
        Ok(())
    }

    /// docs/spec/fields/held.yaml, Flushed
    pub fn restore<'d>(
        &mut self,
        docs: impl IntoIterator<Item = &'d [u8]>,
    ) -> Result<(), StorageError> {
        for bytes in docs {
            let retired = Retired::decode(bytes)
                .map_err(|refusal| StorageError::unread("a held retired owner", &refusal))?;
            self.taken.hold(retired.held);
            self.retired.insert(retired.ordinal, retired);
        }
        self.indexed();
        Ok(())
    }

    pub fn encode(&self, out: &mut Bytes) {
        out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.option(self.framed.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.u64(self.ordinal);
        out.count(self.spent.len());
        for (tie, index) in &self.spent {
            out.u64(*tie);
            out.u32(*index);
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let writer = reader.option(&mut |reader| reader.array().map(Writer))?;
        let framed = reader.option(&mut |reader| reader.array().map(Writer))?;
        let ordinal = reader.u64()?;
        let n = reader.count()?;
        let mut spent = BTreeMap::new();
        for _ in 0..n {
            spent.insert(reader.u64()?, reader.u32()?);
        }
        Ok(Self {
            writer,
            framed,
            spent,
            ordinal,
            ..Self::default()
        })
    }
}
