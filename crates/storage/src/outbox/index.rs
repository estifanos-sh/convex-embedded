//! docs/spec/storage/outbox.md, Index

use super::Looked;
use super::base::Based;
use super::file::RESERVE;
use super::file::Taken;
use super::frame::Called;
use super::frame::Frame;
use super::item::Item;
use super::record::Kept;
use super::record::Plain;
use super::record::RECORD;
use super::record::Record;
use super::record::Row;
use super::record::Spot;
use super::record::records;
use super::rename::UNBOUND;
use crate::error::StorageError;
use rustc_hash::FxHashMap;

pub(super) struct Call {
    pub(super) id: String,
    pub(super) identity: String,
    pub(super) spot: Spot,
    pub(super) stands: Vec<Option<usize>>,
    pub(super) stance: Stance,
    /// docs/spec/storage/migration.md, Policy
    pub(super) cut: bool,
}

/// docs/spec/storage/outbox.md, Named, Parked
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stance {
    Named,
    Parked,
    Gated,
}

/// docs/spec/storage/outbox.md, Base
pub(super) struct Stood {
    pub(super) spot: Spot,
    pub(super) row: Row,
    uses: usize,
    pub(super) newest: bool,
    pub(super) counted: bool,
}

/// docs/spec/storage/outbox.md, Base
#[derive(Default)]
struct Part {
    calls: usize,
    bases: Vec<usize>,
}

/// docs/spec/storage/outbox.md, Index
#[derive(Default)]
pub struct Rows {
    pub(super) calls: Vec<Option<Call>>,
    pub(super) at: FxHashMap<String, usize>,
    pub(super) stood: Vec<Stood>,
    /// docs/spec/storage/outbox.md, Base
    pub(super) keys: FxHashMap<Row, usize>,
    parts: FxHashMap<String, Part>,
    /// docs/spec/storage/outbox.md, Kept
    pub(super) items: FxHashMap<Row, Spot>,
    /// docs/spec/storage/outbox.md, Kept
    records: FxHashMap<(u64, usize), usize>,
    /// docs/spec/storage/outbox.md, Named, Parked
    pub(super) vacated: Option<(String, usize, (Stance, bool))>,
    /// docs/spec/storage/outbox.md, Compact
    pub(super) saved: Option<Saved>,
    /// docs/spec/storage/outbox.md, Compact
    #[cfg(feature = "counters")]
    pub(super) read: std::cell::Cell<u64>,
}

/// docs/spec/storage/outbox.md, Compact
pub(super) struct Saved {
    pub(super) below: usize,
    pub(super) calls: FxHashMap<usize, Call>,
    pub(super) stood: usize,
    pub(super) bases: FxHashMap<usize, Began>,
}

/// docs/spec/storage/outbox.md, Compact
#[derive(Clone, Copy)]
pub(super) struct Began {
    pub(super) counted: bool,
    pub(super) newest: bool,
}

impl Stood {
    /// docs/spec/storage/outbox.md, Compact
    pub(super) const fn began(&self) -> Began {
        Began {
            counted: self.counted,
            newest: self.counted && self.newest,
        }
    }
}

impl Rows {
    /// docs/spec/storage/outbox.md, Compact
    fn save(&mut self, base: usize) {
        if let Some(saved) = &mut self.saved
            && base < saved.stood
            && let Some(stood) = self.stood.get(base)
        {
            saved.bases.entry(base).or_insert_with(|| stood.began());
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn began(&self, base: usize) -> Option<Began> {
        #[cfg(feature = "counters")]
        self.read.set(self.read.get() + 1);
        let saved = self.saved.as_ref().filter(|saved| base < saved.stood)?;
        saved
            .bases
            .get(&base)
            .copied()
            .or_else(|| self.stood.get(base).map(Stood::began))
    }

    /// docs/spec/storage/outbox.md, Live
    fn weigh(&mut self, base: usize, live: &mut u64, dead: &mut u64) {
        let calls = |identity: &str| self.parts.get(identity).map_or_default(|part| part.calls);
        let Some(stood) = self.stood.get(base) else {
            return;
        };
        let counted = stood.uses > 0 || (stood.newest && calls(&stood.row.0) > 0);
        let weight = stood.spot.weight;
        let Some(stood) = self.stood.get_mut(base) else {
            return;
        };
        if counted == stood.counted {
            return;
        }
        self.save(base);
        let Some(stood) = self.stood.get_mut(base) else {
            return;
        };
        stood.counted = counted;
        if counted {
            *dead -= weight;
            *live += weight;
        } else {
            *live -= weight;
            *dead += weight;
        }
    }
}

/// docs/spec/storage/outbox.md, Batch
#[derive(Clone, Copy)]
pub(super) struct Batch {
    pub(super) sequence: u64,
    pub(super) spot: Spot,
}

/// docs/spec/storage/outbox.md, Index
#[derive(Default)]
pub struct Index {
    pub(super) rows: Looked,
    /// docs/spec/storage/outbox.md, Renames
    pub(super) bound: FxHashMap<String, FxHashMap<String, String>>,
    /// docs/spec/storage/outbox.md, Renames
    pub(super) renamed: FxHashMap<String, Vec<String>>,
    rewrites: u64,
    pub kept: Kept,
    pub(super) listed: u64,
    /// docs/spec/storage/outbox.md, Compact
    pub(super) called: u64,
    pub dead: u64,
    pub(super) calls: u64,
    /// docs/spec/storage/outbox.md, Compact
    pub(super) waits: u64,
    /// docs/spec/storage/outbox.md, Batch
    pub(super) store: Option<[u8; 16]>,
    pub(super) floor: Option<([u8; 16], u64)>,
    pub(super) batches: std::collections::VecDeque<Batch>,
    /// docs/spec/storage/outbox.md, Compact
    pub(super) batched: u64,
    /// docs/spec/storage/outbox.md, Rot
    pub(super) rot: Option<u64>,
    /// docs/spec/storage/outbox.md, Rot; docs/spec/storage/end.md, Sync
    pub(super) passed: Vec<(u64, u64)>,
    /// docs/spec/storage/outbox.md, Kept
    pub(super) itemed: u64,
}

impl Index {
    pub(super) fn scanning() -> Self {
        Self {
            rows: Looked::Transient(Rows::default()),
            ..Self::default()
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn sized(calls: usize, stood: usize) -> Self {
        let mut at = FxHashMap::default();
        at.reserve(calls);
        Self {
            rows: Looked::Transient(Rows {
                calls: Vec::with_capacity(calls),
                at,
                stood: Vec::with_capacity(stood),
                ..Rows::default()
            }),
            ..Self::default()
        }
    }

    /// docs/spec/storage/outbox.md, Live
    pub(super) fn frame(
        &mut self,
        (at, length): (u64, u64),
        payload: &[u8],
        each: &mut dyn FnMut(&Record<'_>),
    ) -> Result<(), StorageError> {
        let records = records(payload)?;
        let whole = records.len() == 1;
        let mut weights = 0;
        for (record, from, size) in records {
            each(&record);
            let weight = if whole {
                length
            } else {
                (RECORD + size) as u64
            };
            weights += weight;
            let spot = Spot {
                at,
                length,
                from,
                size,
                weight,
            };
            self.record(record, spot)?;
        }
        self.dead += length.saturating_sub(weights);
        Ok(())
    }

    pub(super) fn record(&mut self, record: Record<'_>, spot: Spot) -> Result<(), StorageError> {
        match record {
            Record::Plain(plain) => {
                self.take(plain, spot);
                Ok(())
            }
            Record::Coded { id, identity, body } => self.take_coded(&id, identity, body, spot),
            Record::Based {
                identity,
                table,
                key,
            } => {
                self.take_based((identity.to_owned(), table.to_owned(), key), spot);
                Ok(())
            }
            Record::Store(store) => {
                self.take_store(store, spot.weight);
                Ok(())
            }
            Record::Batch { sequence, .. } => {
                self.take_batch(sequence, spot);
                Ok(())
            }
            Record::Items(keys) => {
                self.take_items(keys, spot);
                Ok(())
            }
        }
    }

    pub(super) fn take(&mut self, frame: Plain<'_>, spot: Spot) {
        match frame {
            Plain::Settled(ids) => {
                self.take_settled(ids.len(), &mut ids.iter().map(String::as_str), spot.weight);
            }
            Plain::Bound { identity, pairs } => self.take_bound(&identity, &pairs, spot.weight),
            Plain::Kept(kept) => self.take_kept(kept.into_owned(), spot.weight),
            Plain::Cut(id) => self.take_cut(&id, spot.weight),
        }
    }

    pub(super) fn taken(&mut self, taken: Taken<'_>, spot: Spot) -> Result<(), StorageError> {
        match taken {
            Taken::Call { id, identity, body } => self.take_coded(id, identity, body, spot),
            Taken::Based(identity, body) => {
                let (_, table, key) = Based::head(body)?;
                self.take_based((identity.to_owned(), table.to_owned(), key), spot);
                Ok(())
            }
            Taken::Settled(frames) => {
                self.take_settled(frames.len(), &mut Frame::settled(frames), spot.weight);
                Ok(())
            }
            Taken::Bound(identity, pairs) => {
                self.take_bound(identity, pairs, spot.weight);
                Ok(())
            }
            Taken::Store(store) => {
                self.take_store(store, spot.weight);
                Ok(())
            }
            Taken::Batch(sequence) => {
                self.take_batch(sequence, spot);
                Ok(())
            }
            Taken::Item(body) => {
                self.take_items(Item::keys(body)?, spot);
                Ok(())
            }
            Taken::Kept(kept) => {
                self.take_kept(kept.clone(), spot.weight);
                Ok(())
            }
            Taken::Cut(id) => {
                self.take_cut(id, spot.weight);
                Ok(())
            }
        }
    }

    /// docs/spec/storage/outbox.md, Index
    pub(super) fn take_coded(
        &mut self,
        id: &str,
        identity: &str,
        body: &[u8],
        spot: Spot,
    ) -> Result<(), StorageError> {
        let (stands, stance) = if self.rows.rows().is_some() {
            Called::decode(body)?.stands()
        } else {
            (Vec::new(), Stance::Parked)
        };
        self.take_call(id, identity, (&stands, stance), spot);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Coded, Named
    fn take_call(
        &mut self,
        id: &str,
        identity: &str,
        (stands, stance): (&[(String, String)], Stance),
        spot: Spot,
    ) {
        let Some(held) = self.rows.rows_mut() else {
            self.called += spot.weight;
            self.calls += 1;
            return;
        };
        // docs/spec/storage/outbox.md, Live
        if held.at.contains_key(id) {
            self.dead += spot.weight;
            return;
        }
        let part = held.parts.entry(identity.to_owned()).or_default();
        part.calls += 1;
        let mut waking = if part.calls == 1 {
            part.bases.clone()
        } else {
            Vec::new()
        };
        let mut stood = Vec::with_capacity(stands.len());
        for (table, key) in stands {
            let base = held
                .keys
                .get(&(identity.to_owned(), table.clone(), key.clone()))
                .copied();
            if let Some(base) = base
                && let Some(stands) = held.stood.get_mut(base)
            {
                stands.uses += 1;
                waking.push(base);
            }
            stood.push(base);
        }
        for base in waking {
            held.weigh(base, &mut self.called, &mut self.dead);
        }
        self.called += spot.weight;
        self.calls += 1;
        let vacated = held
            .vacated
            .take()
            .filter(|(vacated, _, (was, _))| {
                vacated == id && (*was == Stance::Named) == (stance == Stance::Named)
            })
            .map(|(_, at, (_, cut))| (at, cut));
        // docs/spec/storage/migration.md, Policy
        let call = Some(Call {
            id: id.to_owned(),
            identity: identity.to_owned(),
            spot,
            stands: stood,
            stance,
            cut: vacated.is_some_and(|(_, cut)| cut),
        });
        if let Some((at, entry)) =
            vacated.and_then(|(at, _)| held.calls.get_mut(at).map(|entry| (at, entry)))
        {
            *entry = call;
            held.at.insert(id.to_owned(), at);
        } else {
            held.at.insert(id.to_owned(), held.calls.len());
            held.calls.push(call);
        }
    }

    /// docs/spec/storage/outbox.md, Base
    pub(super) fn take_based(&mut self, row: Row, spot: Spot) {
        let Some(held) = self.rows.rows_mut() else {
            self.called += spot.weight;
            return;
        };
        self.dead += spot.weight;
        let base = held.stood.len();
        let identity = row.0.clone();
        held.stood.push(Stood {
            spot,
            row: row.clone(),
            uses: 0,
            newest: true,
            counted: false,
        });
        if let Some(before) = held.keys.insert(row, base) {
            held.save(before);
            if let Some(stood) = held.stood.get_mut(before) {
                stood.newest = false;
            }
            held.weigh(before, &mut self.called, &mut self.dead);
        }
        held.parts.entry(identity).or_default().bases.push(base);
        held.weigh(base, &mut self.called, &mut self.dead);
    }

    fn take_settled(&mut self, count: usize, ids: &mut dyn Iterator<Item = &str>, weight: u64) {
        self.dead += weight;
        let Some(held) = self.rows.rows_mut() else {
            let settled = (count as u64).min(self.calls);
            if settled > 0 {
                let share = if settled == self.calls {
                    self.called
                } else {
                    self.called / self.calls * settled
                };
                self.called -= share;
                self.dead += share;
                self.calls -= settled;
            }
            return;
        };
        for id in ids {
            let Some((index, call)) = held
                .at
                .remove(id)
                .and_then(|index| held.calls[index].take().map(|call| (index, call)))
            else {
                continue;
            };
            held.vacated = Some((call.id.clone(), index, (call.stance, call.cut)));
            self.calls -= 1;
            self.called -= call.spot.weight;
            self.dead += call.spot.weight;
            for &base in call.stands.iter().flatten() {
                if let Some(stood) = held.stood.get_mut(base) {
                    stood.uses -= 1;
                }
                held.weigh(base, &mut self.called, &mut self.dead);
            }
            // docs/spec/storage/outbox.md, Base
            if let Some(part) = held.parts.get_mut(&call.identity) {
                part.calls -= 1;
                if part.calls == 0 {
                    for base in std::mem::take(&mut part.bases) {
                        held.save(base);
                        let Some(stood) = held.stood.get_mut(base) else {
                            continue;
                        };
                        if stood.newest {
                            stood.newest = false;
                            if held.keys.get(&stood.row) == Some(&base) {
                                held.keys.remove(&stood.row);
                            }
                        }
                        held.weigh(base, &mut self.called, &mut self.dead);
                    }
                }
            }
            // docs/spec/storage/outbox.md, Compact
            if let Some(saved) = &mut held.saved
                && index < saved.below
            {
                saved.calls.entry(index).or_insert(call);
            }
        }
    }

    /// docs/spec/storage/migration.md, Policy
    fn take_cut(&mut self, id: &str, weight: u64) {
        self.dead += weight;
        if let Some(held) = self.rows.rows_mut()
            && let Some(&at) = held.at.get(id)
            && let Some(call) = held.calls.get_mut(at).and_then(Option::as_mut)
        {
            call.cut = true;
        }
    }

    /// docs/spec/storage/outbox.md, Kept
    fn take_items(&mut self, keys: Vec<Row>, spot: Spot) {
        self.itemed += spot.weight;
        let Some(held) = self.rows.rows_mut() else {
            return;
        };
        held.records.insert((spot.at, spot.from), keys.len());
        for key in keys {
            let Some(older) = held.items.insert(key, spot) else {
                continue;
            };
            let at = (older.at, older.from);
            if let Some(live) = held.records.get_mut(&at) {
                *live -= 1;
                if *live == 0 {
                    held.records.remove(&at);
                    self.itemed -= older.weight;
                    self.dead += older.weight;
                }
            }
        }
    }

    fn take_bound(&mut self, identity: &str, pairs: &[(String, String)], weight: u64) {
        self.dead += weight;
        if pairs.is_empty() {
            return;
        }
        let fresh = !self.renamed.contains_key(identity);
        self.renamed
            .entry(identity.to_owned())
            .or_default()
            .extend(pairs.iter().map(|(from, _)| from.clone()));
        if fresh {
            self.rewrites = self.rewriting(&self.kept);
        }
        self.bound
            .entry(identity.to_owned())
            .or_default()
            .extend(pairs.iter().cloned());
    }

    /// docs/spec/storage/outbox.md, Renames
    pub(super) fn bound(&self, identity: &str) -> &FxHashMap<String, String> {
        self.bound.get(identity).unwrap_or(&UNBOUND)
    }

    /// docs/spec/storage/outbox.md, Shelved
    fn take_kept(&mut self, kept: Kept, weight: u64) {
        self.dead += self.listed;
        self.listed = if kept.any() {
            weight
        } else {
            self.dead += weight;
            0
        };
        self.rewrites = self.rewriting(&kept);
        self.kept = kept;
    }

    /// docs/spec/storage/outbox.md, Batch
    fn take_store(&mut self, store: [u8; 16], weight: u64) {
        self.dead += weight;
        if self.store == Some(store) {
            return;
        }
        self.dead += std::mem::take(&mut self.batched);
        self.batches.clear();
        self.store = Some(store);
        self.rot = None;
    }

    /// docs/spec/storage/outbox.md, Rot
    pub(super) fn take_rot(&mut self, at: u64, weight: u64) {
        self.dead += weight;
        self.rot = Some(at);
        self.passed.push((at, weight));
    }

    /// docs/spec/storage/end.md, Torn
    pub(super) fn lost(&self, store: &[u8; 16]) -> bool {
        self.rot.is_some_and(|rot| {
            self.store != Some(*store)
                || self.batches.front().is_none_or(|batch| batch.spot.at < rot)
        })
    }

    pub(super) fn take_batch(&mut self, sequence: u64, spot: Spot) {
        let below = self
            .floor
            .is_some_and(|(of, floor)| Some(of) == self.store && sequence < floor);
        if self.store.is_none() || below {
            self.dead += spot.weight;
            return;
        }
        self.batched += spot.weight;
        self.batches.push_back(Batch { sequence, spot });
    }

    /// docs/spec/storage/outbox.md, Recycled
    pub(super) fn retire(&mut self, store: [u8; 16], floor: u64) {
        let floor = match self.floor {
            Some((of, before)) if of == store => before.max(floor),
            _ => floor,
        };
        self.floor = Some((store, floor));
        if self.store != Some(store) {
            return;
        }
        while let Some(batch) = self.batches.pop_front_if(|batch| batch.sequence < floor) {
            self.batched -= batch.spot.weight;
            self.dead += batch.spot.weight;
        }
    }

    fn rewriting(&self, kept: &Kept) -> u64 {
        kept.runs
            .iter()
            .filter(|run| self.renamed.contains_key(&run.identity))
            .map(|run| run.length)
            .sum()
    }

    /// docs/spec/storage/outbox.md, Compact
    pub const fn live(&self) -> u64 {
        self.called + self.batched + self.listed + self.itemed
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn due(&self, end: u64) -> bool {
        end >= self.waits && self.dead >= (self.live() + self.rewrites).max(RESERVE as u64)
    }
}

pub(crate) type Latest = FxHashMap<(String, String), u64>;
