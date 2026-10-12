//! Model A end to end, in one process: a deployment that sequences every record (protocol §2.2,
//! §4.2, §4.4) and devices that author against their view, apply the feed by visible rank and
//! check every root (§2.6, §4.1). `sequence/kinds/sim.ts` is the same.

use std::collections::{BTreeMap, BTreeSet};

use crate::id::{Hash, Writer};

use crate::diff::Diff;
use crate::lanes::{direct, Fix, Lanes, Own, Row};
use crate::op::{Canon, Edit, Entry, Record};
use crate::pages::Pager;
use crate::schema::Kind;
use crate::state::{State, VIEW};
use crate::value::Value;

/// How a push settled: its record's ops entered the log as authored, the run's own compile did
/// (the device archives a `rejected` revision), or the run wrote nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Merge,
    Head,
    None,
}

impl Outcome {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Head => "head",
            Self::None => "none",
        }
    }
}

/// What the deployment's pushes did over a run.
#[derive(Clone, Debug, Default)]
pub struct Tally {
    /// Pushes whose `B` was rebuilt from canonical(S) and the writer's records past S.
    pub rebuilt: u64,
    /// The sequencer's repairs: placements taken out, and tree moves the cycle law reverted.
    pub fixups: u64,
    pub cycles: u64,
    /// The most entries a branch replayed.
    pub depth: u64,
}

/// What one push did, for the cost report.
#[derive(Clone, Debug, Default)]
pub struct Work {
    /// Rows a branch read into its lanes, and events.
    pub rows: u64,
    pub events: u64,
    /// Whether `B` was the head, read without a rebuild.
    pub head: bool,
}

pub struct Deployment {
    pub kind: Kind,
    pub rows: Vec<Row>,
    pub head: State,
    checkpoints: BTreeMap<u64, State>,
    /// The deployment writer's next clock, which a Head outcome mints from.
    clock: u64,
    pub work: Work,
    pub tally: Tally,
}

const CHECKPOINT: u64 = 64;

impl Deployment {
    #[must_use]
    pub fn new(kind: Kind) -> Self {
        let head = State::new(kind.clone());
        let mut checkpoints = BTreeMap::new();
        checkpoints.insert(0, head.clone());
        Self {
            kind,
            rows: Vec::new(),
            head,
            checkpoints,
            clock: 0,
            work: Work::default(),
            tally: Tally::default(),
        }
    }

    #[must_use]
    pub fn seq(&self) -> u64 {
        self.rows.len() as u64
    }

    /// `canonical(seq)`: the newest checkpoint at or below it and the entries past it.
    pub fn canonical(&self, seq: u64) -> Result<State, String> {
        if seq == self.seq() {
            return Ok(self.head.clone());
        }
        let (at, state) = self
            .checkpoints
            .range(..=seq)
            .next_back()
            .ok_or("kinds: no checkpoint")?;
        let mut state = state.clone();
        for row in &self.rows[index(*at)..index(seq)] {
            for (index, canon) in (0u32..).zip(&row.ops) {
                state.apply(canon, (row.seq, index))?;
            }
        }
        Ok(state)
    }

    /// Sequence `record` from replica `writer`, whose handler `run` writes a value from the `B`
    /// it reads.
    #[expect(clippy::too_many_lines, reason = "a push, end to end")]
    pub fn push(
        &mut self,
        writer: Writer,
        record: &Record,
        run: &dyn Fn(&Value) -> Value,
    ) -> Result<(Outcome, Option<Entry>), String> {
        let base = record.base;
        let head = self.seq();
        let past: Vec<Own> = self.rows[index(base)..]
            .iter()
            .filter(|row| row.writer == writer)
            .filter_map(|row| row.own.clone())
            .collect();
        // The floor stands below every base an own entry the branch replays as authored stood on:
        // the records past S, and every own entry past a base so found (a chain of pipelined
        // records reaches back as far as its first one's base).
        let mut chain = base;
        for row in self.rows.iter().rev() {
            if row.seq <= chain {
                break;
            }
            if let (true, Some(own)) = (row.writer == writer, &row.own) {
                chain = chain.min(own.base);
            }
        }
        let floor = chain + 1;
        let alone = self.rows[index(base)..]
            .iter()
            .all(|row| row.writer == writer && row.ops.iter().all(|canon| !canon.fixup));
        self.work = Work {
            head: alone,
            ..Work::default()
        };
        // `B`: the head itself when nothing but this writer's own entries stand past its base;
        // otherwise canonical(S) and its own records past S, folded as its device folded them.
        let mut fixes = Vec::new();
        let rebuilt;
        let pinned;
        let view: &State = if alone {
            pinned = None;
            &self.head
        } else {
            let start = self.canonical(floor - 1)?;
            let mut lanes = Lanes::new(&start, writer);
            let mut state = start.clone();
            for row in &self.rows[index(floor - 1)..index(base)] {
                lanes.row(row);
                for (index, canon) in (0u32..).zip(&row.ops) {
                    state.apply(canon, (row.seq, index))?;
                }
            }
            let mut scratch = Vec::new();
            for own in &past {
                lanes.integrate(
                    &mut state,
                    own,
                    VIEW + own.counter,
                    true,
                    Some(None),
                    &mut scratch,
                    &mut fixes,
                )?;
            }
            self.work.rows += base + 1 - floor;
            self.work.events += lanes.events;
            pinned = Some(start);
            rebuilt = state;
            &rebuilt
        };
        let written = run(&view.render(&[]));
        let compiled = Diff::edits(view, &written, writer, record.clock)?;
        if compiled.is_empty() {
            return Ok((Outcome::None, None));
        }
        let merged = Edit::bytes(&compiled) == Edit::bytes(&record.edits);
        let own = if merged {
            Own {
                counter: record.counter,
                base,
                clock: record.clock,
                writer,
                edits: compiled,
                fixes,
            }
        } else {
            Own {
                counter: head + 1,
                base,
                clock: self.clock,
                writer: Writer::deployment(),
                edits: Diff::edits(view, &written, Writer::deployment(), self.clock)?,
                fixes,
            }
        };
        let mut ops: Vec<Canon> = Vec::new();
        if let Some(start) = pinned {
            let mut lanes = Lanes::new(&start, writer);
            for row in &self.rows[index(floor - 1)..] {
                lanes.row(row);
            }
            self.work.rows += head + 1 - floor;
            let mut scratch = Vec::new();
            lanes.integrate(
                &mut self.head,
                &own,
                head + 1,
                false,
                merged.then_some(Some(head + 1)),
                &mut ops,
                &mut scratch,
            )?;
            self.work.events += lanes.events;
        } else {
            direct(&mut self.head, &own, head + 1, &mut ops)?;
        }
        if !alone {
            self.tally.rebuilt += 1;
            self.tally.depth = self.tally.depth.max(head + 1 - floor);
        }
        for canon in ops.iter().filter(|canon| canon.fixup) {
            self.tally.fixups += 1;
            self.tally.cycles += u64::from(matches!(canon.op, crate::op::Op::Place { .. }));
        }
        let seq = head + 1;
        let entry = Entry {
            seq,
            writer: own.writer,
            counter: own.counter,
            root: Pager::default().root(&self.head),
            ops: ops.clone(),
        };
        if !merged {
            self.clock += own.edits.iter().map(Edit::minted).sum::<u64>();
        }
        self.rows.push(Row {
            seq,
            writer: own.writer,
            counter: own.counter,
            ops,
            own: merged.then_some(own),
        });
        if seq.is_multiple_of(CHECKPOINT) {
            self.checkpoints.insert(seq, self.head.clone());
        }
        Ok((
            if merged {
                Outcome::Merge
            } else {
                Outcome::Head
            },
            Some(entry),
        ))
    }
}

/// A record the device has not seen settle, with the repairs its view made and the pending
/// records that view folded.
#[derive(Clone, Debug)]
struct Pending {
    record: Record,
    fixes: Vec<Fix>,
    deps: Vec<u64>,
}

pub struct Device {
    pub writer: Writer,
    pub canonical: State,
    pub seq: u64,
    rows: Vec<Row>,
    pending: Vec<Pending>,
    /// Canonical states at the bases pending records stand on.
    bases: BTreeMap<u64, State>,
    counter: u64,
    clock: u64,
    /// Records that settled without merging.
    refused: BTreeSet<u64>,
    pub archived: u64,
}

impl Device {
    #[must_use]
    pub fn new(kind: Kind, writer: Writer) -> Self {
        Self {
            writer,
            canonical: State::new(kind),
            seq: 0,
            rows: Vec::new(),
            pending: Vec::new(),
            bases: BTreeMap::new(),
            counter: 0,
            clock: 0,
            refused: BTreeSet::new(),
            archived: 0,
        }
    }

    #[must_use]
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    fn own(&self, pending: &Pending) -> Own {
        Own {
            counter: pending.record.counter,
            base: pending.record.base,
            clock: pending.record.clock,
            writer: self.writer,
            edits: pending.record.edits.clone(),
            fixes: pending.fixes.clone(),
        }
    }

    /// The device's view: canonical(seq) and its pending records, folded; and the repairs that
    /// took.
    /// The seq the device's branch starts past: below every pending record's base, and every
    /// base an own entry it replays as authored stood on.
    /// The pending records the view folds: all but those authored on a refused record's
    /// prediction, whose ranks mean nothing without it. Each still settles on its own.
    fn live(&self) -> Vec<&Pending> {
        let mut doomed: BTreeSet<u64> = self.refused.clone();
        let mut live = Vec::new();
        for pending in &self.pending {
            if pending.deps.iter().any(|dep| doomed.contains(dep)) {
                doomed.insert(pending.record.counter);
            } else {
                live.push(pending);
            }
        }
        live
    }

    fn chain(&self, pending: &[&Pending]) -> Option<u64> {
        let mut chain = pending.iter().map(|held| held.record.base).min()?;
        for row in self.rows.iter().rev() {
            if row.seq <= chain {
                break;
            }
            if let Some(own) = &row.own {
                chain = chain.min(own.base);
            }
        }
        Some(chain)
    }

    pub fn view(&self) -> Result<(State, Vec<Fix>), String> {
        let Some(floor) = self.chain(&self.live()) else {
            return Ok((self.canonical.clone(), Vec::new()));
        };
        let start = self.bases.get(&floor).ok_or("kinds: no pinned base")?;
        let mut lanes = Lanes::new(start, self.writer);
        for row in &self.rows[index(floor)..index(self.seq)] {
            lanes.row(row);
        }
        let mut state = self.canonical.clone();
        let mut fixes = Vec::new();
        let mut scratch = Vec::new();
        for pending in self.live() {
            lanes.integrate(
                &mut state,
                &self.own(pending),
                VIEW + pending.record.counter,
                true,
                Some(None),
                &mut scratch,
                &mut fixes,
            )?;
        }
        Ok((state, fixes))
    }

    /// Author a record: the handler `run` writes a value from the view it reads.
    pub fn author(&mut self, run: &dyn Fn(&Value) -> Value) -> Result<Option<Record>, String> {
        let (view, fixes) = self.view()?;
        let deps = self.live().iter().map(|held| held.record.counter).collect();
        let written = run(&view.render(&[]));
        let edits = Diff::edits(&view, &written, self.writer, self.clock)?;
        if edits.is_empty() {
            return Ok(None);
        }
        self.counter += 1;
        let record = Record {
            counter: self.counter,
            base: self.seq,
            clock: self.clock,
            edits,
        };
        self.clock += record.minted();
        self.bases
            .entry(self.seq)
            .or_insert_with(|| self.canonical.clone());
        self.pending.push(Pending {
            record: record.clone(),
            fixes,
            deps,
        });
        Ok(Some(record))
    }

    /// Apply a canonical entry by visible rank, its ids checked, and check its root.
    pub fn receive(&mut self, entry: &Entry) -> Result<(), String> {
        if entry.seq != self.seq + 1 {
            return Err(format!("kinds: entry {} after {}", entry.seq, self.seq));
        }
        for (index, canon) in (0u32..).zip(&entry.ops) {
            self.canonical.apply(canon, (entry.seq, index))?;
        }
        if Pager::default().root(&self.canonical) != entry.root {
            return Err(format!("kinds: entry {} reached another root", entry.seq));
        }
        let own = if entry.writer == self.writer {
            let at = self
                .pending
                .iter()
                .position(|held| held.record.counter == entry.counter)
                .ok_or("kinds: an own entry no record is pending for")?;
            let pending = self.pending.remove(at);
            Some(self.own(&pending))
        } else {
            None
        };
        self.rows.push(Row {
            seq: entry.seq,
            writer: entry.writer,
            counter: entry.counter,
            ops: entry.ops.clone(),
            own,
        });
        self.seq = entry.seq;
        self.forget();
        Ok(())
    }

    /// A settlement: a record that did not merge leaves the pending set, archived.
    pub fn settle(&mut self, counter: u64, outcome: Outcome) {
        if outcome != Outcome::Merge {
            if let Some(at) = self
                .pending
                .iter()
                .position(|held| held.record.counter == counter)
            {
                self.pending.remove(at);
                self.refused.insert(counter);
                self.archived += 1;
            }
            self.forget();
        }
    }

    /// Drop the canonical states no branch can start from again.
    fn forget(&mut self) {
        // A doomed record can still merge, and its own row is then replayed at its base.
        let pending: Vec<&Pending> = self.pending.iter().collect();
        match self.chain(&pending) {
            Some(floor) => self.bases.retain(|base, _| *base >= floor),
            None => self.bases.clear(),
        }
    }

    /// How far back the device's branch reaches: the entries it replays.
    #[must_use]
    pub fn depth(&self) -> u64 {
        self.chain(&self.live()).map_or(0, |floor| self.seq - floor)
    }
}

/// A seq as an index into the log.
fn index(seq: u64) -> usize {
    usize::try_from(seq).unwrap_or(usize::MAX)
}

/// A short digest of some bytes, for a trace line.
#[must_use]
pub fn short(bytes: &[u8]) -> String {
    let digest = Hash::of("trace", &[bytes]);
    let mut out = String::with_capacity(16);
    for byte in &digest[..8] {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(byte & 15), 16).unwrap_or('0'));
    }
    out
}
