//! docs/spec/fields/merge.yaml, Last; docs/spec/sync/peers.yaml, Folded

use std::collections::BTreeMap;

use crate::held::record::Dot;

use super::{Draft, Rank, Roomed, Seat};

/// docs/spec/fields/merge.yaml, Last
#[derive(Debug, Default)]
pub struct Own {
    records: BTreeMap<i64, Draft>,
    lent: BTreeMap<i64, Rank>,
}

/// docs/spec/fields/merge.yaml, Last
#[derive(Debug, Default)]
pub(super) struct Resolved {
    pub(super) moved: Vec<(Dot, Rank, Rank)>,
    pub(super) compared: u64,
}

impl std::ops::Deref for Own {
    type Target = BTreeMap<i64, Draft>;

    fn deref(&self) -> &Self::Target {
        &self.records
    }
}

impl Own {
    /// docs/spec/fields/merge.yaml, Last
    pub(super) fn load(records: impl IntoIterator<Item = Draft>) -> Self {
        let mut own = Self {
            records: records
                .into_iter()
                .map(|record| (record.counter, record))
                .collect(),
            lent: BTreeMap::new(),
        };
        drop(own.resolve(i64::MAX, &[], None, i64::MIN));
        own
    }

    /// docs/spec/fields/merge.yaml, Last
    #[must_use]
    pub(super) fn rank(&self, record: &Draft) -> Rank {
        match record.seat {
            Seat::Framed(_) => record.frame_rank(),
            Seat::Alone => self
                .lent
                .get(&record.counter)
                .copied()
                .unwrap_or_else(|| record.frame_rank()),
        }
    }

    /// docs/spec/fields/merge.yaml, Last
    #[must_use]
    pub(super) fn rank_at(&self, counter: i64) -> Option<Rank> {
        self.records.get(&counter).map(|record| self.rank(record))
    }

    /// docs/spec/fields/merge.yaml, Last
    pub(crate) fn get_mut(&mut self, counter: i64) -> Option<&mut Draft> {
        self.records.get_mut(&counter)
    }

    /// docs/spec/fields/merge.yaml, Last
    pub(super) fn values_mut(&mut self) -> std::collections::btree_map::ValuesMut<'_, i64, Draft> {
        self.records.values_mut()
    }

    /// docs/spec/fields/merge.yaml, Last
    pub(crate) fn range_mut(
        &mut self,
        counters: std::ops::RangeFrom<i64>,
    ) -> std::collections::btree_map::RangeMut<'_, i64, Draft> {
        self.records.range_mut(counters)
    }

    /// docs/spec/fields/merge.yaml, Last
    pub(super) fn above(&self, counter: i64) -> Option<Rank> {
        let (_, next) = self.records.range(counter.saturating_add(1)..).next()?;
        match next.seat {
            Seat::Framed(_) => Some(next.frame_rank()),
            Seat::Alone => self.lent.get(&next.counter).copied(),
        }
    }

    /// docs/spec/fields/log.yaml, Reseeded
    pub(super) fn place(&mut self, record: Draft) {
        self.lent.remove(&record.counter);
        self.records.insert(record.counter, record);
    }

    /// docs/spec/fields/merge.yaml, Last
    pub(super) fn settle(&mut self, low: i64, top: i64) -> Resolved {
        let above = self.above(top);
        self.resolve(top, &[], above, low)
    }

    /// docs/spec/sync/peers.yaml, Folded; docs/spec/fields/merge.yaml, Last
    pub(super) fn frame(
        &mut self,
        counters: &[i64],
        room: Roomed,
    ) -> (Vec<(i64, Rank, Option<Roomed>)>, Resolved) {
        let mut framing: Vec<i64> = counters
            .iter()
            .copied()
            .filter(|counter| {
                self.records
                    .get(counter)
                    .is_some_and(|record| record.room() != Some(room))
            })
            .collect();
        framing.sort_unstable();
        framing.dedup();
        let mut framed = Vec::with_capacity(framing.len());
        for counter in &framing {
            let was = self.rank_at(*counter);
            let Some(record) = self.records.get_mut(counter) else {
                continue;
            };
            let unframed = record.room();
            record.seat = Seat::Framed(room);
            self.lent.remove(counter);
            if let Some(was) = was {
                framed.push((*counter, was, unframed));
            }
        }
        let (Some(&low), Some(&top)) = (framing.first(), framing.last()) else {
            return (framed, Resolved::default());
        };
        let resolved = self.resolve(top, &framing, None, low);
        (framed, resolved)
    }

    /// docs/spec/fields/conflicts.yaml, Fix; docs/spec/fields/merge.yaml, Last
    pub(super) fn remove(&mut self, counter: i64) -> Option<(Draft, Rank, Resolved)> {
        let rank = self.rank_at(counter)?;
        let record = self.records.remove(&counter)?;
        self.lent.remove(&counter);
        let resolved = match record.seat {
            Seat::Framed(_) => {
                let above = self.above(counter);
                self.resolve(counter.saturating_sub(1), &[], above, counter)
            }
            Seat::Alone => Resolved::default(),
        };
        Some((record, rank, resolved))
    }

    /// docs/spec/fields/log.yaml, Reseeded; docs/spec/fields/merge.yaml, Last
    pub(super) fn take(&mut self, counters: &[i64]) -> Vec<(Draft, Rank)> {
        let mut taken = Vec::with_capacity(counters.len());
        for counter in counters {
            let Some(rank) = self.rank_at(*counter) else {
                continue;
            };
            if let Some(record) = self.records.remove(counter) {
                self.lent.remove(counter);
                taken.push((record, rank));
            }
        }
        taken
    }

    /// docs/spec/fields/merge.yaml, Last
    fn resolve(&mut self, top: i64, framing: &[i64], above: Option<Rank>, floor: i64) -> Resolved {
        let mut lender = above;
        let mut named = framing.iter().rev().peekable();
        let mut resolved = Resolved::default();
        let mut lent = Vec::new();
        for (counter, record) in self.records.range(..=top).rev() {
            resolved.compared += 1;
            while named.next_if(|named| **named > *counter).is_some() {
                resolved.compared += 1;
            }
            resolved.compared += 1;
            let named = named.next_if_eq(&counter).is_some();
            match record.seat {
                Seat::Framed(_) if !named && *counter < floor => break,
                Seat::Framed(_) => lender = Some(record.frame_rank()),
                Seat::Alone => {
                    let was = self.lent.get(counter).copied();
                    if was != lender {
                        let unlent = record.frame_rank();
                        lent.push((*counter, was.unwrap_or(unlent), lender, record.dot()));
                    }
                }
            }
        }
        for (counter, was, to, dot) in lent.into_iter().rev() {
            let to = if let Some(rank) = to {
                self.lent.insert(counter, rank);
                rank
            } else {
                self.lent.remove(&counter);
                self.records.get(&counter).map_or(was, Draft::frame_rank)
            };
            resolved.moved.push((dot, was, to));
        }
        resolved
    }
}
