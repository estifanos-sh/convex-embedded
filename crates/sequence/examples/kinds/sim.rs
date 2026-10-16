//! Model A end to end, in one process: a deployment that sequences every record (protocol §2.2,
//! §4.2, §4.4) and devices that author against their view, apply the feed by visible rank and
//! check every root (§2.6, §4.1). `sequence/kinds/sim.ts` is the same.

use std::collections::{BTreeMap, BTreeSet};

use sequence::{
    direct, Canon, Diff, Edit, Entry, Error, Fix, Kind, Lanes, Own, Pager, Record, Row, State,
    Write, Writer, VIEW,
};
use value::{Domain, Value};

/// How a push settled: its record's ops entered the log as authored, the run's own compile did
/// (the device archives a `rejected` revision), or the run wrote nothing. A Head is its writer's
/// own on its branch, as a merged record is: a later record's `B` folds it as the deployment
/// wrote it (protocol §4.4, `component/sequenced/base.ts`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    Merge,
    Head,
    None,
}

impl Outcome {
    #[must_use]
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Head => "head",
            Self::None => "none",
        }
    }
}

/// What the deployment's pushes did over a run.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tally {
    /// Pushes whose `B` was rebuilt from canonical(S) and the writer's records past S.
    pub(crate) rebuilt: u64,
    /// The sequencer's repairs: placements taken out, and tree moves the cycle law reverted.
    pub(crate) fixups: u64,
    pub(crate) cycles: u64,
    /// The most entries a branch replayed.
    pub(crate) depth: u64,
}

/// What one push did, for the cost report.
#[derive(Clone, Debug, Default)]
pub(crate) struct Work {
    /// Rows a branch read into its lanes, and events.
    pub(crate) rows: u64,
    pub(crate) events: u64,
}

pub(crate) struct Deployment {
    pub(crate) rows: Vec<Row>,
    pub(crate) head: State,
    checkpoints: BTreeMap<u64, State>,
    pub(crate) work: Work,
    pub(crate) tally: Tally,
    /// The last push's settled record, whether it merged, and the text of the `B` it ran on:
    /// what the v2 candidate is held to.
    pub(crate) last: Option<(Own, bool, Value)>,
}

const CHECKPOINT: u64 = 64;

impl Deployment {
    #[must_use]
    pub(crate) fn new(kind: Kind) -> Self {
        let head = State::new(kind);
        let mut checkpoints = BTreeMap::new();
        checkpoints.insert(0, head.clone());
        Self {
            rows: Vec::new(),
            head,
            checkpoints,
            work: Work::default(),
            tally: Tally::default(),
            last: None,
        }
    }

    #[must_use]
    pub(crate) fn seq(&self) -> u64 {
        self.rows.len() as u64
    }

    /// `canonical(seq)`: the newest checkpoint at or below it and the entries past it.
    pub(crate) fn canonical(&self, seq: u64) -> Result<State, Error> {
        if seq == self.seq() {
            return Ok(self.head.clone());
        }
        let (at, state) = self
            .checkpoints
            .range(..=seq)
            .next_back()
            .ok_or_else(|| Error::mismatch("no checkpoint"))?;
        let mut state = state.clone();
        for row in &self.rows[index(*at)..index(seq)] {
            for (index, canon) in (0u32..).zip(&row.ops) {
                state.apply(canon, (row.seq, index))?;
            }
        }
        Ok(state)
    }

    /// The deployment's write a Head entry at `seq` carries, as its writer's branch replays it.
    #[must_use]
    pub(crate) fn written(&self, seq: u64) -> Option<&Own> {
        let row = self.rows.get(index(seq.checked_sub(1)?))?;
        row.head_of.and(row.own.as_ref())
    }

    /// Sequence `record` from replica `writer`, whose handler `run` writes a value from the `B`
    /// it reads.
    #[expect(clippy::too_many_lines, reason = "a push, end to end")]
    pub(crate) fn push(
        &mut self,
        writer: Writer,
        record: &Record,
        run: &dyn Fn(&Value) -> Value,
    ) -> Result<(Outcome, Option<Entry>), Error> {
        let base = field(record).base;
        let head = self.seq();
        let past: Vec<Own> = self.rows[index(base)..]
            .iter()
            .filter(|row| row.of(writer))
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
            if let (true, Some(own)) = (row.of(writer), &row.own) {
                chain = chain.min(own.base);
            }
        }
        let floor = chain + 1;
        let alone = self.rows[index(base)..]
            .iter()
            .all(|row| row.of(writer) && row.ops.iter().all(|canon| !canon.fixup));
        self.work = Work::default();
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
        let rendered = view.render(&[]);
        let written = run(&rendered);
        let compiled = Diff::edits(view, &written, writer, record.clock)?;
        self.last = None;
        if compiled.is_empty() {
            return Ok((Outcome::None, None));
        }
        // A positional edit names a place in the view it was authored on: it merges only on a
        // `B` with that view's root (§4.4).
        let sequence::Edits::Positional {
            view: authored,
            edits: carried,
        } = &field(record).edits
        else {
            return Err(sequence::Error::mismatch("a record of resolved edits"));
        };
        let placed =
            !carried.iter().any(Edit::positional) || Pager::default().root(view) == *authored;
        let merged = placed && Edit::bytes(&compiled) == Edit::bytes(carried);
        let own = if merged {
            Own {
                resolved: Vec::new(),
                counter: record.counter,
                base,
                clock: record.clock,
                writer,
                edits: compiled,
                fixes,
            }
        } else {
            let author = Writer::head(writer, record.counter);
            Own {
                resolved: Vec::new(),
                counter: record.counter,
                base,
                clock: 0,
                writer: author,
                edits: Diff::edits(view, &written, author, 0)?,
                fixes,
            }
        };
        self.last = Some((own.clone(), merged, rendered));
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
                Some(Some(head + 1)),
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
            self.tally.cycles += u64::from(matches!(canon.op, sequence::Op::Place { .. }));
        }
        let seq = head + 1;
        let entry = Entry {
            resolved: Vec::new(),
            seq,
            writer: own.writer,
            counter: own.counter,
            head_of: (!merged).then_some((writer, record.counter)),
            root: Some(Pager::default().root(&self.head)),
            ops: ops.clone(),
        };
        self.rows.push(Row {
            seq,
            writer: own.writer,
            counter: own.counter,
            head_of: entry.head_of,
            ops,
            own: Some(own),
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

pub(crate) struct Device {
    pub(crate) writer: Writer,
    pub(crate) canonical: State,
    pub(crate) seq: u64,
    rows: Vec<Row>,
    pending: Vec<Pending>,
    /// Canonical states at the bases pending records stand on.
    bases: BTreeMap<u64, State>,
    counter: u64,
    clock: u64,
    /// Records that settled without merging.
    refused: BTreeSet<u64>,
    /// Records answered Head whose entry has not landed, by counter: their bases stay pinned, as
    /// the entry replays on the branch at its base.
    awaiting: BTreeMap<u64, u64>,
    pub(crate) archived: u64,
}

impl Device {
    #[must_use]
    pub(crate) fn new(kind: Kind, writer: Writer) -> Self {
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
            awaiting: BTreeMap::new(),
            archived: 0,
        }
    }

    #[must_use]
    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    fn own(&self, pending: &Pending) -> Own {
        Own {
            resolved: Vec::new(),
            counter: pending.record.counter,
            base: field(&pending.record).base,
            clock: pending.record.clock,
            writer: self.writer,
            edits: positional(&pending.record).to_vec(),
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
        Some(self.reach(pending.iter().map(|held| field(&held.record).base).min()?))
    }

    fn reach(&self, from: u64) -> u64 {
        let mut chain = from;
        for row in self.rows.iter().rev() {
            if row.seq <= chain {
                break;
            }
            if let Some(own) = &row.own {
                chain = chain.min(own.base);
            }
        }
        chain
    }

    pub(crate) fn view(&self) -> Result<(State, Vec<Fix>), Error> {
        let Some(floor) = self.chain(&self.live()) else {
            return Ok((self.canonical.clone(), Vec::new()));
        };
        let start = self
            .bases
            .get(&floor)
            .ok_or_else(|| Error::mismatch("no pinned base"))?;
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
    pub(crate) fn author(
        &mut self,
        run: &dyn Fn(&Value) -> Value,
    ) -> Result<Option<Record>, Error> {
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
            clock: self.clock,
            since: self.counter,
            fields: vec![Write {
                field: b"field".to_vec(),
                base: self.seq,
                cap: None,
                edits: sequence::Edits::Positional {
                    view: Pager::default().root(&view),
                    edits,
                },
                sig: None,
            }],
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

    /// Apply a canonical entry by visible rank, its ids checked, and check its root. `head` is
    /// the deployment's write a Head entry of this device's record carries, which the device's
    /// branch replays as its own.
    pub(crate) fn receive(&mut self, entry: &Entry, head: Option<&Own>) -> Result<(), Error> {
        if entry.seq != self.seq + 1 {
            return Err(Error::mismatch(format!(
                "entry {} after {}",
                entry.seq, self.seq
            )));
        }
        for (index, canon) in (0u32..).zip(&entry.ops) {
            self.canonical.apply(canon, (entry.seq, index))?;
        }
        if Some(Pager::default().root(&self.canonical)) != entry.root {
            return Err(Error::mismatch(format!(
                "entry {} reached another root",
                entry.seq
            )));
        }
        let own = if entry.writer == self.writer {
            let at = self
                .pending
                .iter()
                .position(|held| held.record.counter == entry.counter)
                .ok_or_else(|| Error::mismatch("an own entry no record is pending for"))?;
            let pending = self.pending.remove(at);
            Some(self.own(&pending))
        } else if let Some((_, counter)) = entry.head_of.filter(|(of, _)| *of == self.writer) {
            self.awaiting.remove(&counter);
            self.refuse(counter);
            Some(
                head.cloned()
                    .ok_or_else(|| Error::mismatch("an own Head entry without its write"))?,
            )
        } else {
            None
        };
        self.rows.push(Row {
            seq: entry.seq,
            writer: entry.writer,
            counter: entry.counter,
            head_of: entry.head_of,
            ops: entry.ops.clone(),
            own,
        });
        self.seq = entry.seq;
        self.forget();
        Ok(())
    }

    /// A settlement: a record that did not merge leaves the pending set, archived.
    pub(crate) fn settle(&mut self, counter: u64, outcome: Outcome) {
        if outcome != Outcome::Merge {
            if outcome == Outcome::Head {
                if let Some(held) = self
                    .pending
                    .iter()
                    .find(|held| held.record.counter == counter)
                {
                    self.awaiting.insert(counter, field(&held.record).base);
                }
            }
            self.refuse(counter);
            self.forget();
        }
    }

    fn refuse(&mut self, counter: u64) {
        if let Some(at) = self
            .pending
            .iter()
            .position(|held| held.record.counter == counter)
        {
            self.pending.remove(at);
            self.refused.insert(counter);
            self.archived += 1;
        }
    }

    /// Drop the canonical states no branch can start from again.
    fn forget(&mut self) {
        // A doomed record can still merge, and its own row is then replayed at its base.
        let pending: Vec<&Pending> = self.pending.iter().collect();
        let low = pending
            .iter()
            .map(|held| field(&held.record).base)
            .chain(self.awaiting.values().copied())
            .min();
        match low.map(|low| self.reach(low)) {
            Some(floor) => self.bases.retain(|base, _| *base >= floor),
            None => self.bases.clear(),
        }
    }

    /// The device's pin: the lowest base among its unresolved records, or the seq it holds.
    #[must_use]
    pub(crate) fn pin(&self) -> u64 {
        self.pending
            .iter()
            .map(|held| field(&held.record).base)
            .min()
            .unwrap_or(self.seq)
            .min(self.seq)
    }

    /// How far back the device's branch reaches: the entries it replays.
    #[must_use]
    pub(crate) fn depth(&self) -> u64 {
        self.chain(&self.live()).map_or(0, |floor| self.seq - floor)
    }
}

/// A seq as an index into the log.
fn index(seq: u64) -> usize {
    usize::try_from(seq).unwrap_or(usize::MAX)
}

/// A short digest of some bytes, for a trace line.
#[must_use]
pub(crate) fn short(bytes: &[u8]) -> String {
    let digest = Domain::FILE.hash(bytes);
    let mut out = String::with_capacity(16);
    for byte in &digest[..8] {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(byte & 15), 16).unwrap_or('0'));
    }
    out
}

/// The one field a harness record writes.
pub(crate) fn field(record: &Record) -> &Write {
    &record.fields[0]
}

/// The positional edits a harness record's one field carries: every kind but a v2 text's.
pub(crate) fn positional(record: &Record) -> &[Edit] {
    match &field(record).edits {
        sequence::Edits::Positional { edits, .. } => edits,
        sequence::Edits::Resolved(_) => &[],
    }
}
