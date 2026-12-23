//! docs/spec/sync/reclaim.yaml, Owners

use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Writer;
use sequence::chunk::key::Tie;
use value::{Reader, Refusal, Writer as Bytes};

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
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Owners {
    pub writer: Option<Writer>,
    /// docs/spec/sync/reclaim.yaml, Owners
    retired: Vec<Retired>,
    /// docs/spec/principles.yaml, Cost
    entries: FxHashMap<Writer, Vec<usize>>,
    /// docs/spec/principles.yaml, Cost
    unnamed_at: std::collections::BTreeSet<usize>,
    /// docs/spec/principles.yaml, Cost
    unnamed_ties: FxHashMap<Tie, Writer>,
    /// docs/spec/principles.yaml, Cost
    indexes: FxHashSet<u32>,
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
    #[must_use]
    pub fn retired(&self) -> &[Retired] {
        owned(self.retired.len());
        &self.retired
    }

    /// docs/spec/principles.yaml, Cost
    fn indexed(&mut self) {
        self.entries.clear();
        self.unnamed_at.clear();
        self.unnamed_ties.clear();
        self.indexes.clear();
        for (at, retired) in self.retired.iter().enumerate() {
            self.entries.entry(retired.writer).or_default().push(at);
            if retired.index.is_none() {
                self.unnamed_at.insert(at);
                self.unnamed_ties
                    .insert(retired.writer.tie(), retired.writer);
            }
            self.indexes.extend(retired.index);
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
        self.indexes.contains(&index)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn name(&mut self, writer: Writer, index: u32) -> Option<Retired> {
        owned(1);
        let at = *self.entries.get(&writer)?.first()?;
        let retired = self.retired.get_mut(at)?;
        if retired.index.is_some() {
            return None;
        }
        retired.index = Some(index);
        let named = *retired;
        self.unnamed_at.remove(&at);
        self.indexes.insert(index);
        if !self.unnamed_entry(writer) {
            self.unnamed_ties.remove(&writer.tie());
        }
        Some(named)
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn retake(&mut self, through: i64) -> Option<Retired> {
        let retired = self.retired.last_mut()?;
        let taken = *retired;
        retired.through = through;
        Some(taken)
    }

    #[must_use]
    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn of(&self, counter: i64) -> Option<&Retired> {
        owned(1);
        self.retired.get(
            self.retired
                .partition_point(|retired| retired.through < counter),
        )
    }

    #[must_use]
    pub fn minter(&self, counter: i64) -> Option<&Retired> {
        self.retired.iter().find(|retired| counter < retired.minted)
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
        let held = self.taken.highest(RETIRED, 0).ok_or_else(exhausted)?;
        self.taken.hold(held);
        let retired = Retired {
            writer,
            index,
            held,
            through,
            minted,
            framed: self.framed == Some(writer),
            ordinal: self.ordinal,
        };
        self.ordinal += 1;
        self.entries
            .entry(writer)
            .or_default()
            .push(self.retired.len());
        if index.is_none() {
            self.unnamed_at.insert(self.retired.len());
            self.unnamed_ties.insert(writer.tie(), writer);
        }
        self.indexes.extend(index);
        self.retired.push(retired);
        Ok(Some(retired))
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn retirable(&self) -> Result<(), StorageError> {
        if self.writer.is_none() {
            return Ok(());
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
            .iter()
            .find(|retired| retired.writer.tie() == tie)
            .map(Retired::holds)
            .or_else(|| self.spent.get(&tie).copied())
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn frame(&mut self) -> bool {
        let mut marked = self.writer.is_some() && self.framed != self.writer;
        self.framed = self.writer;
        for retired in &mut self.retired {
            marked |= !retired.framed;
            retired.framed = true;
        }
        marked
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn spend(&mut self, kept: &dyn Fn(usize, &Retired) -> bool) -> bool {
        let before = self.retired.len();
        let mut at = 0;
        let (spent, taken) = (&mut self.spent, &mut self.taken);
        self.retired.retain(|retired| {
            let keeps = kept(at, retired);
            at += 1;
            if !keeps {
                taken.free(retired.held);
                if let Some(index) = retired.index
                    && retired.framed
                {
                    spent.insert(retired.writer.tie(), index);
                }
            }
            keeps
        });
        let spent = self.retired.len() != before;
        if spent {
            self.indexed();
        }
        spent
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn retire_unheld(&mut self, holds: &dyn Fn(i64, i64) -> bool) -> bool {
        let mut floors = Vec::with_capacity(self.retired.len());
        let mut floor = i64::MIN;
        for retired in &self.retired {
            floors.push(floor);
            floor = retired.through;
        }
        self.spend(&|at, retired| {
            let from = floors.get(at).copied().unwrap_or(i64::MIN);
            retired.index.is_none() || holds(from.saturating_add(1), retired.through)
        })
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub fn unnamed(&self, writer: Writer) -> bool {
        owned(1);
        let before = self
            .entries
            .get(&writer)
            .and_then(|at| at.first().copied())
            .unwrap_or(self.retired.len());
        self.unnamed_at.first().is_some_and(|first| *first < before)
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub fn unnamed_entry(&self, writer: Writer) -> bool {
        self.entries.get(&writer).is_some_and(|at| {
            owned(at.len());
            at.iter().any(|at| self.unnamed_at.contains(at))
        })
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn ranges(&self, writer: Writer) -> impl Iterator<Item = (i64, i64)> + '_ {
        self.entries
            .get(&writer)
            .into_iter()
            .flatten()
            .filter_map(|at| {
                owned(1);
                let from = at
                    .checked_sub(1)
                    .and_then(|before| self.retired.get(before))
                    .map_or(i64::MIN, |before| before.through.saturating_add(1));
                Some((from, self.retired.get(*at)?.through))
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
        let from = self
            .retired
            .partition_point(|retired| retired.ordinal < ordinal);
        self.unnamed_at.range(from..).filter_map(|at| {
            owned(1);
            self.retired.get(*at).map(|retired| retired.writer)
        })
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn unnamed_writers(&self) -> impl Iterator<Item = Writer> + '_ {
        self.unnamed_at.iter().filter_map(|at| {
            owned(1);
            self.retired.get(*at).map(|retired| retired.writer)
        })
    }

    pub fn encode(&self, out: &mut Bytes) {
        out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.option(self.framed.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.count(self.retired.len());
        for retired in &self.retired {
            out.raw(&retired.writer.0);
            out.option(retired.index.as_ref(), &mut |out, index| out.u32(*index));
            out.u32(retired.held);
            out.i64(retired.through);
            out.i64(retired.minted);
            out.bool(retired.framed);
            out.u64(retired.ordinal);
        }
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
        let n = reader.count()?;
        let mut retired = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            retired.push(Retired {
                writer: Writer(reader.array()?),
                index: reader.option(&mut |reader| reader.u32())?,
                held: reader.u32()?,
                through: reader.i64()?,
                minted: reader.i64()?,
                framed: reader.bool()?,
                ordinal: reader.u64()?,
            });
        }
        let ordinal = reader.u64()?;
        let n = reader.count()?;
        let mut spent = BTreeMap::new();
        for _ in 0..n {
            spent.insert(reader.u64()?, reader.u32()?);
        }
        let mut taken = Runs::default();
        for each in &retired {
            taken.hold(each.held);
        }
        let mut owners = Self {
            writer,
            retired,
            framed,
            spent,
            taken,
            ordinal,
            ..Self::default()
        };
        owners.indexed();
        Ok(owners)
    }
}
