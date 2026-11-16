//! Model A end to end on the v2 field, in one process (docs/spec/fields/merge.yaml, Merged,
//! docs/spec/fields/drops.yaml, Purge): devices author resolved records on their overlay (their
//! canonical field with their pending records folded on), and a deployment builds each record's `B`
//! (the version at its base with its writer's records past it folded on), runs the handler there,
//! compiles the run's write on `B`, places the record as authored when the compile is its edits
//! byte for byte and the run's own compile as a Head otherwise, expires each writer's overrides at
//! its pin and collects at the floor. Devices apply the feed: their own records and Heads on their
//! branch, every other entry by its ids, each checked against the entry's root.
//! `bench/walker/sim.ts` is the same.

use std::collections::{BTreeMap, HashMap};

use sequence::v2::{FOLD, Field, Hashes, Memory, Mint, Op, OpForm, Placed, Placing, Tag};
use sequence::{Diff, Edits, Entry, Error, Kind, Own, Path, Record, Write, Writer};
use value::{Domain, Value};

/// How a push settled: the record's edits placed as authored, or the run's own compile as a
/// Head, empty where the run wrote nothing the field does not hold.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    Merge,
    Head,
}

impl Outcome {
    #[must_use]
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Head => "head",
        }
    }
}

/// The deployment's writer, under which a collection's drops are logged.
const DEPLOYMENT: Writer = Writer([2; 17]);

/// The one field a harness record writes, and its name there.
const FIELD: &[u8] = b"field";

/// A placed record as the deployment keeps it for later folds.
struct Folded {
    base: u64,
    pin: u64,
    seq: u64,
    minter: Writer,
    clock: u64,
    edits: Vec<sequence::v2::Edit>,
}

/// What a run's deployment or a device counted that a check must find zero of.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tally {
    pub(crate) drops: u64,
    pub(crate) purges: u64,
    pub(crate) errors: u64,
    pub(crate) first: Option<String>,
}

impl Tally {
    pub(crate) fn fail(&mut self, what: String) {
        self.errors += 1;
        if self.first.is_none() {
            self.first = Some(what);
        }
    }
}

pub(crate) struct Deployment {
    kind: Kind,
    pub(crate) head: Field,
    pub(crate) seq: u64,
    versions: BTreeMap<u64, Field>,
    heads: BTreeMap<u64, Own>,
    records: BTreeMap<(Writer, u64), Folded>,
    pins: HashMap<Writer, u64>,
    /// Each entry's base: a drop stands below every base a record past the floor read.
    bases: BTreeMap<u64, u64>,
    /// The pages the head is written to, every version kept.
    memory: Memory,
    pub(crate) tally: Tally,
}

impl Deployment {
    pub(crate) fn new(kind: Kind) -> Result<Self, Error> {
        let head = Field::new(&kind)?;
        let mut versions = BTreeMap::new();
        versions.insert(0, head.clone());
        Ok(Self {
            kind,
            head,
            seq: 0,
            versions,
            heads: BTreeMap::new(),
            records: BTreeMap::new(),
            pins: HashMap::new(),
            bases: BTreeMap::new(),
            memory: Memory::default(),
            tally: Tally::default(),
        })
    }

    /// `B` for `writer`'s record `counter` at `base`: the version there with the writer's earlier
    /// records placed past it folded on, and the fold index the record itself takes.
    fn base(&self, writer: Writer, base: u64, counter: u64) -> Result<(Field, u64), Error> {
        let (_, version) = self
            .versions
            .range(..=base)
            .next_back()
            .ok_or_else(|| Error::mismatch("no version"))?;
        let mut field = version.clone();
        let mut index = 0;
        for folded in self
            .records
            .range((writer, 0)..(writer, counter))
            .map(|(_, folded)| folded)
        {
            if folded.seq <= base {
                continue;
            }
            index += 1;
            let placing = Placing {
                writer,
                base: folded.base,
                pin: folded.pin,
                seq: FOLD + index,
                own: true,
                names: false,
            };
            field.place(
                &folded.edits,
                &placing,
                &mut Mint::new(folded.minter, folded.clock),
            )?;
        }
        Ok((field, index + 1))
    }

    /// The handler's write on `b`, compiled under `minter` from `clock`.
    fn compile(
        b: &mut Field,
        written: &Value,
        placing: &Placing,
        (minter, clock): (Writer, u64),
    ) -> Result<Vec<sequence::v2::Edit>, Error> {
        let mut changes = Diff::edits(b, written, minter, clock)?;
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        Mint::renumber(&mut changes, minter, clock);
        b.resolve(changes, placing, &mut Mint::new(minter, clock))
    }

    /// The run's verdict on `B`: whether it merges, and the edits the deployment places.
    fn verdict(
        &self,
        (writer, counter): (Writer, u64),
        (base, pin, clock): (u64, u64, u64),
        edits: &[sequence::v2::Edit],
        run: &dyn Fn(&Value) -> Value,
    ) -> Result<(bool, Vec<sequence::v2::Edit>), Error> {
        let (mut b, index) = self.base(writer, base, counter)?;
        let value = match b.value() {
            Ok(value) => value,
            // The handler's read is refused, so it writes nothing: an empty Head.
            Err(Error::Limit(_)) => return Ok((false, Vec::new())),
            Err(error) => return Err(error),
        };
        let written = run(&value);
        let placing = Placing {
            writer,
            base,
            pin,
            seq: FOLD + index,
            own: true,
            names: false,
        };
        let resolved = Self::compile(&mut b.clone(), &written, &placing, (writer, clock))?;
        if resolved == edits {
            return Ok((true, resolved));
        }
        let head = Writer::head(writer, counter);
        Ok((false, Self::compile(&mut b, &written, &placing, (head, 0))?))
    }

    /// Sequence `record` of `writer`, whose handler `run` writes a value from the `B` it reads.
    pub(crate) fn push(
        &mut self,
        writer: Writer,
        record: &Record,
        pin: u64,
        run: &dyn Fn(&Value) -> Value,
    ) -> Result<(Outcome, Entry), Error> {
        let write = field(record);
        let base = write.base;
        let Edits::Resolved(edits) = &write.edits else {
            return Err(Error::mismatch("a record of positional edits"));
        };
        let counter = record.counter;
        let (merged, placed) =
            self.verdict((writer, counter), (base, pin, record.clock), edits, run)?;
        let seq = self.seq + 1;
        let placing = Placing {
            writer,
            base,
            pin,
            seq,
            own: true,
            names: true,
        };
        let (minter, from) = if merged {
            (writer, record.clock)
        } else {
            (Writer::head(writer, counter), 0)
        };
        let ops: Vec<Op> = self
            .head
            .place(&placed, &placing, &mut Mint::new(minter, from))?
            .into_iter()
            .map(|(path, placed)| Op {
                path,
                form: placed.op,
            })
            .collect();
        let root = self.head.root(&mut Hashes::default())?;
        let entry = if merged {
            Entry {
                seq,
                writer,
                counter,
                head_of: None,
                refused: None,
                root: Some(root),
                resolved: ops,
            }
        } else {
            self.heads.insert(
                seq,
                Own {
                    counter,
                    base,
                    clock: 0,
                    writer: minter,
                    edits: Vec::new(),
                    fixes: Vec::new(),
                    resolved: placed.clone(),
                },
            );
            Entry {
                seq,
                writer: minter,
                counter: 0,
                head_of: Some((writer, counter)),
                refused: None,
                root: Some(root),
                resolved: ops,
            }
        };
        self.records.insert(
            (writer, counter),
            Folded {
                base,
                pin,
                seq,
                minter,
                clock: from,
                edits: placed,
            },
        );
        self.commit(&entry, base);
        let outcome = if merged {
            Outcome::Merge
        } else {
            Outcome::Head
        };
        Ok((outcome, entry))
    }

    fn commit(&mut self, entry: &Entry, base: u64) {
        self.seq = entry.seq;
        self.bases.insert(entry.seq, base);
        self.versions.insert(self.seq, self.head.clone());
    }

    /// The Head the deployment wrote at `seq`, which its writer's device places as its own.
    pub(crate) fn written(&self, seq: u64) -> Option<&Own> {
        self.heads.get(&seq)
    }

    /// `writer`'s pin rose to `pin`: its overrides and marks at or below it expire.
    pub(crate) fn pin(&mut self, writer: Writer, pin: u64) {
        self.pins.insert(writer, pin);
        if let Err(error) = self.head.expire(writer, pin) {
            self.tally.fail(format!("expiry: {error}"));
        }
    }

    fn floor(&self) -> u64 {
        self.pins.values().copied().min().unwrap_or(0)
    }

    /// Drop every tombstone collection allows at the head, as an entry, then purge every dropped
    /// run the floor and its `named` watermark have passed: the drops' entry, when there are any.
    pub(crate) fn collect(&mut self) -> Result<Option<Entry>, Error> {
        let floor = self.floor();
        let low = self
            .bases
            .range(floor + 1..)
            .map(|(_, base)| *base)
            .min()
            .unwrap_or(u64::MAX);
        let drops = self.head.drops(floor, low)?;
        let mut logged = None;
        if !drops.is_empty() {
            let seq = self.seq + 1;
            for (index, op) in (0u32..).zip(&drops) {
                if let OpForm::Drop(runs) = &op.form {
                    self.tally.drops += runs.iter().map(|(_, len)| u64::from(*len)).sum::<u64>();
                }
                self.head.apply(op, Tag::new(seq, index), None)?;
            }
            let entry = Entry {
                seq,
                writer: DEPLOYMENT,
                counter: 0,
                head_of: None,
                refused: None,
                root: Some(self.head.root(&mut Hashes::default())?),
                resolved: drops,
            };
            let base = self.seq;
            self.commit(&entry, base);
            logged = Some(entry);
        }
        let before = self.head.tombstones();
        self.head.purge(floor)?;
        self.tally.purges += before - self.head.tombstones();
        self.versions.insert(self.seq, self.head.clone());
        Ok(logged)
    }

    /// The head written as pages and opened again from its tops: its tops' digest, and whether
    /// the opened field renders the head and has its root.
    pub(crate) fn reopen(&mut self) -> Result<(String, bool), Error> {
        self.memory.stamp(self.seq);
        let tops = self
            .head
            .persist(&mut self.memory, &mut Hashes::default())?;
        let mut opened = Field::open(&self.kind, &self.memory, &tops)?;
        let same = opened.root(&mut Hashes::default())? == self.head.root(&mut Hashes::default())?
            && opened.value()? == self.head.value()?;
        Ok((short(&tops), same))
    }
}

/// One of a device's records it holds unresolved: the seq it stands on, its floor, its first
/// clock and its resolved edits.
struct Pending {
    base: u64,
    pin: u64,
    clock: u64,
    edits: Vec<sequence::v2::Edit>,
}

pub(crate) struct Device {
    pub(crate) writer: Writer,
    pub(crate) canonical: Field,
    pub(crate) seq: u64,
    pending: BTreeMap<u64, Pending>,
    counter: u64,
    clock: u64,
    /// Records the deployment settled Head, whose write the device archives.
    pub(crate) archived: u64,
    pub(crate) tally: Tally,
}

impl Device {
    pub(crate) fn new(kind: &Kind, writer: Writer) -> Result<Self, Error> {
        Ok(Self {
            writer,
            canonical: Field::new(kind)?,
            seq: 0,
            pending: BTreeMap::new(),
            counter: 0,
            clock: 0,
            archived: 0,
            tally: Tally::default(),
        })
    }

    const fn placing(writer: Writer, counter: u64, held: &Pending) -> Placing {
        Placing {
            writer,
            base: held.base,
            pin: held.pin,
            seq: FOLD + counter,
            own: true,
            names: false,
        }
    }

    /// What its handlers read: the canonical field with every pending record folded on in
    /// counter order. A record whose edits name what the overlay no longer holds stays out.
    pub(crate) fn overlay(&self) -> Result<Field, Error> {
        let mut overlay = self.canonical.clone();
        for (counter, held) in &self.pending {
            let mut next = overlay.clone();
            match next.place(
                &held.edits,
                &Self::placing(self.writer, *counter, held),
                &mut Mint::new(self.writer, held.clock),
            ) {
                Ok(_) => overlay = next,
                Err(Error::Mismatch(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(overlay)
    }

    /// The pin its records hold the field at: the lowest floor a pending record folds at, else
    /// the seq it holds.
    pub(crate) fn pin(&self) -> u64 {
        self.pending
            .values()
            .map(|held| held.pin)
            .min()
            .unwrap_or(self.seq)
    }

    /// The floor a pending record `counter` stands at: its own.
    pub(crate) fn floor(&self, counter: u64) -> u64 {
        self.pending.get(&counter).map_or(self.seq, |held| held.pin)
    }

    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    /// The handler's write of `run` on the overlay, resolved there and kept as a pending record:
    /// the record, none when the write leaves the overlay as it is.
    pub(crate) fn author(
        &mut self,
        run: &dyn Fn(&Value) -> Value,
    ) -> Result<Option<Record>, Error> {
        let mut overlay = self.overlay()?;
        let written = run(&overlay.value()?);
        let mut changes = Diff::edits(&overlay, &written, self.writer, self.clock)?;
        if changes.is_empty() {
            return Ok(None);
        }
        Mint::renumber(&mut changes, self.writer, self.clock);
        let counter = self.counter;
        let pin = self
            .pending
            .values()
            .map(|held| held.pin)
            .min()
            .unwrap_or(self.seq)
            .min(self.seq);
        let placing = Placing {
            writer: self.writer,
            base: self.seq,
            pin,
            seq: FOLD + counter,
            own: true,
            names: false,
        };
        let mut mint = Mint::new(self.writer, self.clock);
        let edits = overlay.resolve(changes, &placing, &mut mint)?;
        if edits.is_empty() {
            return Ok(None);
        }
        let record = Record {
            counter,
            clock: self.clock,
            since: self.pending.keys().next().copied().unwrap_or(counter),
            fields: vec![Write {
                field: FIELD.to_vec(),
                base: self.seq,
                cap: None,
                edits: Edits::Resolved(edits.clone()),
                sig: None,
            }],
        };
        self.pending.insert(
            counter,
            Pending {
                base: self.seq,
                pin,
                clock: self.clock,
                edits,
            },
        );
        self.counter += 1;
        self.clock = mint.clock;
        Ok(Some(record))
    }

    /// One canonical entry, in order: this writer's own record or Head placed on its branch,
    /// every other entry applied by its ids, the root checked; then its overrides expire at its
    /// pin and the runs its pin has passed are purged.
    pub(crate) fn receive(&mut self, entry: &Entry, written: Option<&Own>) -> Result<(), Error> {
        if entry.seq != self.seq + 1 {
            return Err(Error::mismatch("an entry out of order"));
        }
        let mine = entry.writer == self.writer && self.pending.contains_key(&entry.counter);
        let headed = entry
            .head_of
            .filter(|(of, counter)| *of == self.writer && self.pending.contains_key(counter));
        if mine {
            let held = self
                .pending
                .remove(&entry.counter)
                .ok_or_else(|| Error::mismatch("a pending record"))?;
            let placing = Placing {
                writer: self.writer,
                base: held.base,
                pin: held.pin,
                seq: entry.seq,
                own: true,
                names: true,
            };
            let placed = self.canonical.place(
                &held.edits,
                &placing,
                &mut Mint::new(self.writer, held.clock),
            )?;
            self.same(entry, &placed);
        } else if let (Some((of, counter)), Some(head)) = (headed, written) {
            let held = self
                .pending
                .remove(&counter)
                .ok_or_else(|| Error::mismatch("a pending record"))?;
            self.archived += 1;
            let placing = Placing {
                writer: of,
                base: head.base,
                pin: held.pin,
                seq: entry.seq,
                own: true,
                names: true,
            };
            let placed = self.canonical.place(
                &head.resolved,
                &placing,
                &mut Mint::new(head.writer, head.clock),
            )?;
            self.same(entry, &placed);
        } else {
            for (index, op) in (0u32..).zip(&entry.resolved) {
                self.canonical.apply(
                    op,
                    Tag::new(entry.seq, index),
                    entry.head_of.map(|(of, _)| of),
                )?;
            }
        }
        self.seq = entry.seq;
        if entry.root.is_some() && Some(self.canonical.root(&mut Hashes::default())?) != entry.root
        {
            self.tally
                .fail(format!("the root after entry {}", entry.seq));
        }
        let pin = self.pin();
        self.canonical.expire(self.writer, pin)?;
        self.canonical.purge(pin)
    }

    /// Whether the ops its own placement gave are the entry's.
    fn same(&mut self, entry: &Entry, placed: &[(Path, Placed)]) {
        let same = placed.len() == entry.resolved.len()
            && placed
                .iter()
                .zip(&entry.resolved)
                .all(|((path, placed), op)| op.path == *path && op.form == placed.op);
        if !same {
            self.tally.fail(format!(
                "own record {} placed apart from its entry",
                entry.seq
            ));
        }
    }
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
