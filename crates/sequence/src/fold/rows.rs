use std::cmp::Ordering;
use std::collections::BTreeSet;

use rustc_hash::FxHashMap;
use value::{Reader, Refusal, Writer as Bytes};

use crate::id::{Writer, SAFE, WRITER};
use crate::v2::codec::Writers;

use super::row::Frontier;
use super::Work;

pub(super) const NONE: u32 = u32::MAX;

pub(super) const FLOOR: u32 = 0;

/// docs/spec/fields/merge.yaml, Pending
pub const PENDING: u64 = SAFE;

#[derive(Clone, Copy)]
pub(super) struct Meta {
    pub(super) writer: u32,
    pub(super) counter: u64,
    pub(super) stamp: u64,
    pub(super) sum: u64,
    pub(super) pending: bool,
}

#[derive(Default)]
pub(super) struct Rows {
    writers: Vec<Writer>,
    slots: FxHashMap<Writer, u32>,
    pub(super) metas: Vec<Meta>,
    dots: FxHashMap<(u32, u64), u32>,
    counters: Vec<BTreeSet<u64>>,
    spent: FxHashMap<Writer, u64>,
    answered: FxHashMap<Writer, u64>,
    free: Vec<u32>,
    floor: Frontier,
    ground: u64,
    sown: Vec<Option<(u32, bool)>>,
}

/// docs/spec/fields/merge.yaml, Filter
pub(super) struct Seen {
    through: Option<Vec<u64>>,
    pub(super) own: Dot,
    pub(super) unknown: Vec<u32>,
    pub(super) low: u32,
}

pub(super) struct Lens {
    pub(super) slot: u32,
    pub(super) seen: Seen,
}

pub(super) struct Scope<'a> {
    pub(super) rows: &'a Rows,
    pub(super) lenses: &'a [Lens],
    pub(super) work: &'a mut Work,
}

pub(super) type Order = (u64, Writer, u64, u32);

pub(super) type Dot = (u32, u64);

pub(super) const NOBODY: Dot = (NONE, 0);

fn write_counters(out: &mut Bytes, ids: &mut Writers, counters: &[(Writer, u64)]) {
    out.count(counters.len());
    for (writer, counter) in counters {
        ids.writer(out, writer);
        out.u64(*counter);
    }
}

fn read_counters(
    reader: &mut Reader<'_>,
    ids: &mut Writers,
) -> Result<Vec<(Writer, u64)>, Refusal> {
    let count = reader.count()?;
    let mut out = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let writer = ids.read_writer(reader)?;
        out.push((writer, reader.u64()?));
    }
    Ok(out)
}

impl Rows {
    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn encode(&self, out: &mut Bytes, ids: &mut Writers, stamped: bool) {
        let frontier = self.frontier();
        write_counters(out, ids, frontier.entries());
        let mut spent: Vec<(Writer, u64)> = self
            .spent
            .iter()
            .filter(|(writer, counter)| **counter > frontier.get(writer))
            .map(|(writer, counter)| (*writer, *counter))
            .collect();
        spent.sort_unstable();
        write_counters(out, ids, &spent);
        if stamped {
            let stamp = self
                .dots
                .values()
                .map(|row| self.metas[*row as usize].stamp)
                .max()
                .unwrap_or(0);
            out.u64(stamp.max(self.ground));
        }
    }

    pub(super) fn decode(
        reader: &mut Reader<'_>,
        ids: &mut Writers,
        stamped: bool,
    ) -> Result<Self, Refusal> {
        let mut rows = Self::default();
        let writer = rows.slot(&Writer([0; WRITER]));
        let floor = read_counters(reader, ids)?;
        for (named, counter) in &floor {
            let slot = rows.slot(named);
            rows.counters[slot as usize].insert(*counter);
        }
        for (named, counter) in read_counters(reader, ids)? {
            rows.spend(&named, counter);
        }
        if stamped {
            rows.ground = reader.u64()?;
        }
        rows.metas.push(Meta {
            writer,
            counter: 0,
            stamp: rows.ground,
            sum: 0,
            pending: false,
        });
        rows.floor = Frontier::new(floor);
        Ok(rows)
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn seed(&mut self, writer: &Writer, counter: u64, stamp: u64) -> u32 {
        let writer = self.slot(writer);
        self.metas.push(Meta {
            writer,
            counter,
            stamp,
            sum: 0,
            pending: false,
        });
        u32::try_from(self.metas.len() - 1).unwrap_or(NONE)
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn sow(&mut self, writer: &Writer, counter: u64, (base, rise): (u32, bool)) -> u32 {
        let row = self.seed(writer, counter, 0);
        let at = row as usize;
        if self.sown.len() <= at {
            self.sown.resize(at + 1, None);
        }
        self.sown[at] = Some((base, rise));
        row
    }

    pub(super) fn reserve(&mut self, rows: usize) {
        self.metas.reserve(rows);
    }

    pub(super) fn reserve_sown(&mut self, runs: usize) {
        self.reserve(runs);
        self.sown
            .reserve((self.metas.len() + runs).saturating_sub(self.sown.len()));
    }

    pub(super) fn dot(&self, row: u32) -> Dot {
        let meta = &self.metas[row as usize];
        (meta.writer, meta.counter)
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn minted(&self, row: u32, node: u32) -> Dot {
        let (writer, counter) = self.dot(row);
        match self.sown.get(row as usize).copied().flatten() {
            Some((base, true)) => (writer, counter + u64::from(node - base)),
            Some((base, false)) => (writer, counter - u64::from(node - base)),
            None => (writer, counter),
        }
    }

    pub(super) fn floored(&self, writer: &Writer, counter: u64) -> bool {
        counter <= self.floor.get(writer)
    }

    pub(super) fn below(&self, frontier: &Frontier, own: Option<&Writer>) -> bool {
        self.floor
            .entries()
            .iter()
            .any(|(writer, counter)| Some(writer) != own && frontier.get(writer) < *counter)
    }

    pub(super) const fn sunk(&self, stamp: u64) -> bool {
        stamp <= self.ground
    }

    pub(super) fn slot(&mut self, writer: &Writer) -> u32 {
        if let Some(slot) = self.slots.get(writer) {
            return *slot;
        }
        let slot = u32::try_from(self.writers.len()).unwrap_or(NONE);
        self.writers.push(*writer);
        self.slots.insert(*writer, slot);
        self.counters.push(BTreeSet::new());
        slot
    }

    pub(super) fn known(&self, writer: &Writer) -> Option<u32> {
        self.slots.get(writer).copied()
    }

    pub(super) fn find(&self, writer: &Writer, counter: u64) -> Option<u32> {
        let slot = self.slots.get(writer)?;
        self.dots.get(&(*slot, counter)).copied()
    }

    /// docs/spec/fields/merge.yaml, Withheld
    pub(super) fn answered(&self, writer: &Writer) -> u64 {
        let spent = self.spent.get(writer).copied().unwrap_or(0);
        let answered = self.answered.get(writer).copied().unwrap_or(0);
        spent.max(answered).max(self.floor.get(writer))
    }

    /// docs/spec/fields/merge.yaml, Withheld
    pub(super) fn answer(&mut self, frontier: &Frontier) {
        for (writer, counter) in frontier.entries() {
            let answered = self.answered.entry(*writer).or_insert(0);
            *answered = (*answered).max(*counter);
        }
    }

    pub(super) fn highest(&self, writer: &Writer) -> u64 {
        let held = self
            .slots
            .get(writer)
            .and_then(|slot| self.counters[*slot as usize].last().copied());
        held.unwrap_or(0)
            .max(self.spent.get(writer).copied().unwrap_or(0))
    }

    pub(super) fn spend(&mut self, writer: &Writer, counter: u64) {
        let spent = self.spent.entry(*writer).or_insert(0);
        *spent = (*spent).max(counter);
    }

    pub(super) fn add(&mut self, writer: &Writer, counter: u64, stamp: u64) -> u32 {
        let slot = self.slot(writer);
        let meta = Meta {
            writer: slot,
            counter,
            stamp,
            sum: 0,
            pending: false,
        };
        let row = if let Some(row) = self.free.pop() {
            self.metas[row as usize] = meta;
            row
        } else {
            self.metas.push(meta);
            u32::try_from(self.metas.len() - 1).unwrap_or(NONE)
        };
        self.dots.insert((slot, counter), row);
        self.counters[slot as usize].insert(counter);
        row
    }

    pub(super) fn forget(&mut self, row: u32) {
        let meta = self.metas[row as usize];
        self.dots.remove(&(meta.writer, meta.counter));
        self.counters[meta.writer as usize].remove(&meta.counter);
        self.free.push(row);
    }

    /// docs/spec/fields/merge.yaml, Purged
    pub(super) fn covered(&self, row: u32, floor: &Frontier) -> bool {
        let meta = &self.metas[row as usize];
        !meta.pending && meta.counter <= floor.get(&self.writers[meta.writer as usize])
    }

    #[cfg(feature = "bench")]
    pub(super) fn slots(&self) -> (usize, usize) {
        (self.metas.len(), self.metas.len() - self.free.len())
    }

    /// docs/spec/fields/merge.yaml, Frontier
    pub(super) fn frontier(&self) -> Frontier {
        Frontier::new(
            self.writers
                .iter()
                .zip(&self.counters)
                .filter_map(|(writer, held)| held.last().map(|counter| (*writer, *counter)))
                .collect(),
        )
    }

    pub(super) fn writer(&self, row: u32) -> &Writer {
        &self.writers[self.metas[row as usize].writer as usize]
    }

    #[cfg(feature = "bench")]
    pub(super) fn name(&self, (writer, counter): Dot) -> (Writer, u64) {
        (self.writers[writer as usize], counter)
    }

    pub(super) fn named(&self, slot: u32) -> &Writer {
        &self.writers[slot as usize]
    }

    pub(super) fn key(&self, row: u32, index: u32) -> Order {
        let meta = &self.metas[row as usize];
        (meta.stamp, *self.writer(row), meta.counter, index)
    }

    pub(super) fn order(&self, (a, at): (u32, u32), (b, bt): (u32, u32)) -> Ordering {
        let (left, right) = (&self.metas[a as usize], &self.metas[b as usize]);
        left.stamp
            .cmp(&right.stamp)
            .then_with(|| self.writer(a).cmp(self.writer(b)))
            .then(left.counter.cmp(&right.counter))
            .then(at.cmp(&bt))
    }

    pub(super) fn names(&self, frontier: &Frontier, own: Dot, dot: Dot) -> bool {
        dot == own || frontier.get(&self.writers[dot.0 as usize]) >= dot.1
    }

    pub(super) fn through(&self, frontier: &Frontier) -> Vec<u64> {
        self.writers
            .iter()
            .map(|writer| frontier.get(writer))
            .collect()
    }

    pub(super) fn lens(&self, slot: u32) -> Lens {
        Lens {
            slot,
            seen: Seen {
                through: Some(
                    self.counters
                        .iter()
                        .map(|held| held.last().copied().unwrap_or(0))
                        .collect(),
                ),
                own: NOBODY,
                unknown: Vec::new(),
                low: NONE,
            },
        }
    }

    pub(super) fn moved(
        &self,
        (old, new): (&[u64], &[u64]),
        entering: &mut Vec<u32>,
        leaving: &mut Vec<u32>,
    ) {
        for (slot, held) in self.counters.iter().enumerate() {
            let (from, to) = (
                old.get(slot).copied().unwrap_or(0),
                new.get(slot).copied().unwrap_or(0),
            );
            if from == to {
                continue;
            }
            let writer = u32::try_from(slot).unwrap_or(NONE);
            let (low, high, into) = if from < to {
                (from, to, &mut *entering)
            } else {
                (to, from, &mut *leaving)
            };
            for counter in held.range(low + 1..=high) {
                if let Some(row) = self.dots.get(&(writer, *counter)) {
                    into.push(*row);
                }
            }
        }
    }

    pub(super) fn names_all(&self, frontier: &Frontier, own: u32) -> bool {
        (0u32..)
            .zip(self.counters.iter().zip(&self.writers))
            .all(|(slot, (held, writer))| {
                let mut above = held.range(frontier.get(writer) + 1..);
                above.next().is_none_or(|counter| {
                    self.dots.get(&(slot, *counter)) == Some(&own) && above.next().is_none()
                })
            })
    }

    pub(super) fn knows(&self, frontier: &Frontier, own: u32) -> Seen {
        Seen {
            through: Some(self.through(frontier)),
            own: self.owned(own),
            unknown: Vec::new(),
            low: NONE,
        }
    }

    pub(super) fn owned(&self, own: u32) -> Dot {
        if own == NONE {
            NOBODY
        } else {
            self.dot(own)
        }
    }

    /// docs/spec/fields/merge.yaml, Filter
    pub(super) fn seen(&self, frontier: Option<&Frontier>, own: u32) -> Seen {
        let Some(frontier) = frontier else {
            return Seen::all();
        };
        let through = self.through(frontier);
        let mut unknown = Vec::new();
        let mut low = NONE;
        for (slot, (held, known)) in self.counters.iter().zip(&through).enumerate() {
            let slot = u32::try_from(slot).unwrap_or(NONE);
            for counter in held.range(known + 1..) {
                let Some(row) = self.dots.get(&(slot, *counter)).copied() else {
                    continue;
                };
                if row == own {
                    continue;
                }
                if low == NONE || self.order((row, 0), (low, 0)) == Ordering::Less {
                    low = row;
                }
                unknown.push(row);
            }
        }
        Seen {
            through: (!unknown.is_empty()).then_some(through),
            own: self.owned(own),
            unknown,
            low,
        }
    }
}

impl Seen {
    pub(super) fn holds(&self) -> &[u64] {
        self.through.as_deref().unwrap_or_default()
    }

    pub(super) fn position(&mut self, through: Vec<u64>) -> Option<Vec<u64>> {
        self.through.replace(through)
    }

    pub(super) const fn all() -> Self {
        Self {
            through: None,
            own: NOBODY,
            unknown: Vec::new(),
            low: NONE,
        }
    }

    pub(super) const fn whole(&self) -> bool {
        self.through.is_none()
    }

    pub(super) fn knows(&self, dot: Dot) -> bool {
        if dot == self.own {
            return true;
        }
        let Some(through) = &self.through else {
            return true;
        };
        through
            .get(dot.0 as usize)
            .is_some_and(|known| dot.1 <= *known)
    }
}
