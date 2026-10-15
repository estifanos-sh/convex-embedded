//! Model A on the v2 engine alone, end to end (gate G3, architecture v2 §2.4): devices author
//! resolved records on their overlay (canonical state, their own overrides, their pending
//! records folded), and a deployment builds each record's `B` from its version root and its
//! writer's records folded on, runs the handler there, resolves the run's diff on `B`, merges
//! when the ids are the record's byte for byte (and, with `root`, when `B`'s view root is the
//! device's), and places it at the head. The two runs, with and without the root, are compared
//! by identity.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use sequence::v2::{Hashes, Layer, Memory, Mint, Placing, Text, TextEdit, TextOp, FOLD};
use sequence::{Diff, Writer};
use value::Value;

#[derive(Clone, Debug)]
pub(crate) struct Record {
    pub(crate) counter: u64,
    pub(crate) base: u64,
    pub(crate) clock: u64,
    /// The device's pin when it authored the record, which the push carries.
    pub(crate) pin: u64,
    pub(crate) edits: Vec<TextEdit>,
    pub(crate) view: [u8; 32],
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) seq: u64,
    pub(crate) writer: Writer,
    pub(crate) counter: u64,
    pub(crate) merged: bool,
    pub(crate) root: [u8; 32],
    pub(crate) ops: Vec<TextOp>,
    /// The base and edits the entry was placed from on its writer's branch: what that writer's
    /// device places as its own, a Head's included.
    pub(crate) base: u64,
    pub(crate) edits: Vec<TextEdit>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    Merge,
    Head,
    None,
}

fn diff(base: &Value, written: &Value) -> Vec<sequence::Change> {
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        _ => String::new(),
    };
    Diff::text_changes(&text(base), &text(written))
}

pub(crate) struct Deployment {
    store: Memory,
    text: Text,
    versions: BTreeMap<u64, Text>,
    folded: BTreeMap<(Writer, u64), (u64, u64, Vec<TextEdit>)>,
    seq: u64,
    root: bool,
    hashes: Hashes,
    /// Records the root check alone made a Head: their run reproduced their ids.
    pub(crate) root_heads: u64,
    pub(crate) rooted: Vec<(Writer, u64)>,
}

impl Deployment {
    pub(crate) fn new(root: bool) -> Self {
        let mut versions = BTreeMap::new();
        versions.insert(0, Text::new(0));
        Self {
            store: Memory::new(),
            text: Text::new(0),
            versions,
            folded: BTreeMap::new(),
            seq: 0,
            root,
            hashes: Hashes::default(),
            root_heads: 0,
            rooted: Vec::new(),
        }
    }

    pub(crate) fn root(&mut self) -> [u8; 32] {
        self.text
            .root(&mut self.store, &mut self.hashes)
            .unwrap_or([0; 32])
    }

    /// `B` for `writer`'s record: its version root and the writer's records past it, each as it
    /// settled: merged as authored, Head'ed as the deployment wrote it.
    fn base(&self, writer: Writer, record: &Record) -> Result<(Memory, Text), String> {
        let (_, version) = self
            .versions
            .range(..=record.base)
            .next_back()
            .ok_or("no version")?;
        let loaded = version
            .load(&self.store)
            .map_err(|error| error.to_string())?;
        let mut text = version.clone();
        let live: HashSet<sequence::Id> =
            self.text.overrides.iter().map(|held| held.first).collect();
        text.overrides.retain(|held| live.contains(&held.first));
        let mut nodes = Layer::new(&loaded, FOLD);
        for (&(held, counter), (base, seq, edits)) in
            self.folded.range((writer, 0)..(writer, record.counter))
        {
            if held != writer || *seq <= record.base {
                continue;
            }
            let placing = Placing {
                writer,
                base: *base,
                seq: FOLD + counter,
                own: true,
                names: false,
            };
            let mut op = 0;
            for edit in edits {
                text.place(&mut nodes, edit, &placing, &mut op)
                    .map_err(|error| format!("fold: {error}"))?;
            }
        }
        let out = text.load(&nodes).map_err(|error| error.to_string())?;
        Ok((out, text))
    }

    fn compile(
        &self,
        writer: Writer,
        record: &Record,
        mint: Mint,
        changes: &[sequence::Change],
    ) -> Result<Vec<TextEdit>, String> {
        let (loaded, mut text) = self.base(writer, record)?;
        let mut nodes = Layer::new(&loaded, FOLD);
        let placing = Placing {
            writer,
            base: record.base,
            seq: FOLD + record.counter,
            own: true,
            names: false,
        };
        let mut mint = mint;
        text.resolve(&mut nodes, changes, &placing, &mut mint)
            .map_err(|error| format!("resolve: {error}"))
    }

    pub(crate) fn push(
        &mut self,
        writer: Writer,
        record: &Record,
        run: &dyn Fn(&Value) -> Value,
    ) -> Result<(Outcome, Option<Entry>), String> {
        self.text
            .expire(&mut self.store, writer, record.pin)
            .map_err(|error| error.to_string())?;
        let (loaded, mut text) = self.base(writer, record)?;
        let shown = text.render(&loaded).map_err(|error| error.to_string())?;
        let base = Value::String(shown);
        let written = run(&base);
        let changes = diff(&base, &written);
        if changes.is_empty() {
            return Ok((Outcome::None, None));
        }
        let compiled = self.compile(writer, record, Mint::new(writer, record.clock), &changes)?;
        let same = compiled == record.edits;
        let rooted = {
            let mut nodes = Layer::new(&loaded, FOLD);
            let mut hashes = Hashes::default();
            text.root(&mut nodes, &mut hashes)
                .map_err(|error| error.to_string())?
                == record.view
        };
        if same && !rooted {
            self.root_heads += 1;
            self.rooted.push((writer, record.counter));
        }
        let rooted = rooted || !self.root;
        let merged = same && rooted;
        let edits = if merged {
            compiled
        } else {
            self.compile(
                writer,
                record,
                Mint::new(Writer::head(writer, record.counter), 0),
                &changes,
            )?
        };
        let seq = self.seq + 1;
        self.store.stamp(seq);
        let placing = Placing {
            writer,
            base: record.base,
            seq,
            own: true,
            names: true,
        };
        let mut ops = Vec::new();
        let mut op = 0;
        for edit in &edits {
            let placed = self
                .text
                .place(&mut self.store, edit, &placing, &mut op)
                .map_err(|error| format!("place: {error}"))?;
            ops.extend(placed.into_iter().map(|placed| placed.op));
        }
        self.seq = seq;
        let root = self.root();
        self.versions.insert(seq, self.text.clone());
        self.folded
            .insert((writer, record.counter), (record.base, seq, edits.clone()));
        Ok((
            if merged {
                Outcome::Merge
            } else {
                Outcome::Head
            },
            Some(Entry {
                seq,
                writer,
                counter: record.counter,
                merged,
                root,
                ops,
                base: record.base,
                edits,
            }),
        ))
    }
}

struct Pending {
    record: Record,
    deps: Vec<u64>,
}

pub(crate) struct Device {
    pub(crate) writer: Writer,
    store: Memory,
    text: Text,
    pub(crate) seq: u64,
    pending: Vec<Pending>,
    refused: BTreeSet<u64>,
    counter: u64,
    clock: u64,
    pub(crate) archived: u64,
    pub(crate) merged: u64,
    hashes: Hashes,
}

impl Device {
    pub(crate) fn new(writer: Writer) -> Self {
        Self {
            writer,
            store: Memory::exclusive(),
            text: Text::new(0),
            seq: 0,
            pending: Vec::new(),
            refused: BTreeSet::new(),
            counter: 0,
            clock: 0,
            archived: 0,
            merged: 0,
            hashes: Hashes::default(),
        }
    }

    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    pub(crate) fn root(&mut self) -> [u8; 32] {
        self.text
            .root(&mut self.store, &mut self.hashes)
            .unwrap_or([0; 32])
    }

    /// The pending records the overlay folds: all but those authored on a refused record's
    /// prediction.
    fn live(&self) -> Vec<&Pending> {
        let mut doomed = self.refused.clone();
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

    /// The pin the device expires its own overrides by: the pin its oldest unresolved record
    /// carried, which the deployment placed it under, or the seq it holds.
    fn expiry(&self) -> u64 {
        self.pending
            .first()
            .map_or(self.seq, |pending| pending.record.pin)
    }

    pub(crate) fn pin(&self) -> u64 {
        self.pending
            .iter()
            .map(|pending| pending.record.base)
            .min()
            .unwrap_or(self.seq)
            .min(self.seq)
    }

    pub(crate) fn author(
        &mut self,
        run: &dyn Fn(&Value) -> Value,
    ) -> Result<Option<Record>, String> {
        let mut nodes = Layer::new(&self.store, FOLD);
        let mut text = self.text.clone();
        let live: Vec<(Record, Vec<u64>)> = self
            .live()
            .iter()
            .map(|pending| (pending.record.clone(), pending.deps.clone()))
            .collect();
        for (record, _) in &live {
            let placing = Placing {
                writer: self.writer,
                base: record.base,
                seq: FOLD + record.counter,
                own: true,
                names: false,
            };
            let mut op = 0;
            for edit in &record.edits {
                text.place(&mut nodes, edit, &placing, &mut op)
                    .map_err(|error| format!("overlay: {error}"))?;
            }
        }
        let shown = Value::String(text.render(&nodes).map_err(|error| error.to_string())?);
        let written = run(&shown);
        let changes = diff(&shown, &written);
        if changes.is_empty() {
            return Ok(None);
        }
        let view = {
            let mut hashes = Hashes::default();
            text.root(&mut nodes, &mut hashes)
                .map_err(|error| error.to_string())?
        };
        self.counter += 1;
        let placing = Placing {
            writer: self.writer,
            base: self.seq,
            seq: FOLD + self.counter,
            own: true,
            names: false,
        };
        let mut mint = Mint::new(self.writer, self.clock);
        let edits = text
            .resolve(&mut nodes, &changes, &placing, &mut mint)
            .map_err(|error| format!("author: {error}"))?;
        let pin = self.pin().min(self.seq);
        let record = Record {
            counter: self.counter,
            base: self.seq,
            clock: self.clock,
            pin,
            edits,
            view,
        };
        self.clock = mint.clock;
        let deps = live.iter().map(|(record, _)| record.counter).collect();
        self.pending.push(Pending {
            record: record.clone(),
            deps,
        });
        Ok(Some(record))
    }

    pub(crate) fn receive(&mut self, entry: &Entry) -> Result<(), String> {
        if entry.seq != self.seq + 1 {
            return Err(format!("entry {} after {}", entry.seq, self.seq));
        }
        self.store.stamp(entry.seq);
        if entry.writer == self.writer {
            let at = self
                .pending
                .iter()
                .position(|pending| pending.record.counter == entry.counter);
            if entry.merged && at.is_none() {
                return Err("an own entry no record is pending for".into());
            }
            let placing = Placing {
                writer: self.writer,
                base: entry.base,
                seq: entry.seq,
                own: true,
                names: false,
            };
            let mut op = 0;
            let mut ops = Vec::new();
            for edit in &entry.edits {
                let placed = self
                    .text
                    .place(&mut self.store, edit, &placing, &mut op)
                    .map_err(|error| format!("own entry: {error}"))?;
                ops.extend(placed.into_iter().map(|placed| placed.op));
            }
            if ops != entry.ops {
                return Err(format!(
                    "own entry {} placed otherwise: {ops:?} entry {:?}",
                    entry.seq, entry.ops
                ));
            }
            if let Some(at) = at {
                self.pending.remove(at);
                if entry.merged {
                    self.merged += 1;
                } else {
                    self.refused.insert(entry.counter);
                    self.archived += 1;
                }
            }
        } else {
            for (index, op) in (0u32..).zip(&entry.ops) {
                self.text
                    .apply(
                        &mut self.store,
                        op,
                        sequence::v2::Tag::new(entry.seq, index),
                        (!entry.merged).then_some(entry.writer),
                    )
                    .map_err(|error| format!("entry {}: {error}", entry.seq))?;
            }
        }
        self.seq = entry.seq;
        if self.root() != entry.root {
            return Err(format!("entry {} reached another root", entry.seq));
        }
        let expiry = self.expiry();
        self.text
            .expire(&mut self.store, self.writer, expiry)
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub(crate) fn settle(&mut self, counter: u64, outcome: Outcome) -> Result<(), String> {
        if outcome != Outcome::Merge {
            if let Some(at) = self
                .pending
                .iter()
                .position(|pending| pending.record.counter == counter)
            {
                self.pending.remove(at);
                self.refused.insert(counter);
                self.archived += 1;
            }
            let expiry = self.expiry();
            self.text
                .expire(&mut self.store, self.writer, expiry)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}
