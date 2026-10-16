//! Gate G1 (architecture v2 §11): the v2 engine run beside the oracle deployment, record for
//! record, and held to it and to full per-writer branches. The oracle (`sim::Deployment`) decides
//! each push; the candidate builds the record's `B` from its version root and its writer's
//! records folded on, resolves the oracle's settled record on it, places it at the head on its
//! writer's branch (the shared order with that writer's overrides), and is checked:
//!
//! - its `B` renders the oracle's;
//! - its canonical ops, ranked where they applied, are the oracle's, and its root the entry's;
//! - every writer's branch, rebuilt from the shared order and its overrides, is that writer's
//!   full branch (`Full`, the spike's `rlanes` for text), after every placement, purge and expiry;
//! - its resolution of each record is the full branch's;
//! - a device's frame (its own overrides only) resolves every pending record as the deployment's.
//!
//! Collection runs by the spike's rule: drops by §8.2, purges by the `named` watermark with FIX 3,
//! and expiry by pin.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use sequence::v2::{
    EditForm, Hashes, Memory, Mint, Nodes, OpForm, Page, Placed, Placing, Roots, Text, TextEdit,
    TextOp, Under, FOLD,
};
use sequence::{Canon, Change, Id, Op, Own, Writer};
use value::Value;

/// One full branch item: its stored origins, where it was placed, whether its branch's writer
/// placed it, and the seqs that took it out and dropped it.
#[derive(Clone, Debug)]
struct Item {
    left: Option<Id>,
    right: Option<Id>,
    seq: u64,
    own: bool,
    del: Option<u64>,
    dropped: Option<u64>,
}

/// A writer's full branch, as the spike's `rlanes` keeps it for text.
#[derive(Clone, Debug, Default)]
pub(crate) struct Full {
    order: Vec<Id>,
    items: HashMap<Id, Item>,
    /// Origins it was asked to read that it does not hold.
    missing: u64,
}

/// A record's events as a full branch resolves them.
#[derive(Clone, Debug, PartialEq)]
enum Event {
    Insert {
        left: Option<Id>,
        right: Option<Id>,
        ids: Vec<Id>,
    },
    Delete {
        targets: Vec<Id>,
    },
}

impl Full {
    fn alive(&self, id: &Id) -> bool {
        self.items[id].del.is_none()
    }

    fn index(&self, id: &Id) -> Option<usize> {
        self.order.iter().position(|held| held == id)
    }

    /// Just past the visible item before `pos`.
    fn cursor(&self, pos: u64) -> usize {
        if pos == 0 {
            return 0;
        }
        let mut seen = 0u64;
        for (at, id) in self.order.iter().enumerate() {
            if self.alive(id) {
                seen += 1;
                if seen == pos {
                    return at + 1;
                }
            }
        }
        self.order.len()
    }

    fn visible(&self, from: u64, len: u64) -> Vec<Id> {
        let mut out = Vec::new();
        let mut seen = 0u64;
        for id in &self.order {
            if self.alive(id) {
                if seen >= from && seen < from + len {
                    out.push(*id);
                }
                seen += 1;
            }
        }
        out
    }

    /// A canonical insert: right after the visible item before `pos`.
    fn chain_insert(&mut self, pos: u64, ids: &[Id], seq: u64) {
        let at = self.cursor(pos);
        let right = self.order.get(at).copied();
        let mut left = at.checked_sub(1).map(|at| self.order[at]);
        for (offset, id) in ids.iter().enumerate() {
            self.order.insert(at + offset, *id);
            self.items.insert(
                *id,
                Item {
                    left,
                    right,
                    seq,
                    own: false,
                    del: None,
                    dropped: None,
                },
            );
            left = Some(*id);
        }
    }

    fn chain_delete(&mut self, pos: u64, len: u64, seq: u64) {
        for id in self.visible(pos, len) {
            if let Some(item) = self.items.get_mut(&id) {
                item.del.get_or_insert(seq);
            }
        }
    }

    fn chain(&mut self, ops: &[Canon], seq: u64) {
        for canon in ops {
            match &canon.op {
                Op::Insert {
                    rank, first, text, ..
                } => {
                    let ids: Vec<Id> = (0..text.chars().count())
                        .map(|offset| first.add(u32::try_from(offset).unwrap_or(0)))
                        .collect();
                    self.chain_insert(u64::from(*rank), &ids, seq);
                }
                Op::Delete { rank, len, .. } => {
                    self.chain_delete(u64::from(*rank), u64::from(*len), seq);
                }
                _ => {}
            }
        }
    }

    /// What it held at `base`: placed at or before it. A dropped item stays, absent only from a
    /// record whose base is past its drop.
    fn at(&self, base: u64) -> Self {
        let mut out = Self::default();
        for id in &self.order {
            let item = &self.items[id];
            if item.seq <= base {
                let mut item = item.clone();
                item.del = item.del.filter(|del| *del <= base);
                out.order.push(*id);
                out.items.insert(*id, item);
            }
        }
        out
    }

    /// `FugueMax` (rlanes `insert`): the scan stops at the first item the record knows.
    fn insert(
        &mut self,
        left: Option<Id>,
        right: Option<Id>,
        ids: &[Id],
        seq: u64,
        base: u64,
        own: bool,
    ) {
        let len = self.order.len();
        let known = |item: &Item| item.seq <= base || item.own || item.seq >= FOLD;
        let absent = |item: &Item| sequence::v2::absent(item.dropped, base);
        let index = |id: &Id| self.index(id).unwrap_or(len);
        let norm = |at: usize| {
            let mut at = at;
            while at < len && self.items[&self.order[at]].dropped.is_some() {
                at += 1;
            }
            at
        };
        let li = left.map(|id| index(&id));
        if li == Some(len) {
            self.missing += 1;
            return;
        }
        let start = li.map_or(0, |at| at + 1);
        let ri = norm(right.map_or(len, |id| index(&id)));
        let mine = li.map_or(-1, signed);
        let mut dest = start;
        let mut passed = start;
        let mut scanning = false;
        let mut at = start;
        loop {
            if !scanning {
                dest = passed;
            }
            if at >= len || at == ri {
                break;
            }
            let item = &self.items[&self.order[at]];
            if absent(item) {
                at += 1;
                continue;
            }
            if known(item) {
                break;
            }
            let theirs = item.left.map_or(-1, |id| signed(index(&id)));
            let oright = norm(item.right.map_or(len, |id| index(&id)));
            if theirs < mine {
                break;
            }
            if theirs == mine {
                scanning = oright < ri;
            }
            at += 1;
            passed = at;
        }
        let mut prev = left;
        for (offset, id) in ids.iter().enumerate() {
            self.order.insert(dest + offset, *id);
            self.items.insert(
                *id,
                Item {
                    left: prev,
                    right,
                    seq,
                    own,
                    del: None,
                    dropped: None,
                },
            );
            prev = Some(*id);
        }
    }

    fn apply(&mut self, events: &[Event], seq: u64, base: u64) {
        for event in events {
            match event {
                Event::Insert { left, right, ids } => {
                    self.insert(*left, *right, ids, seq, base, true);
                }
                Event::Delete { targets } => {
                    for id in targets {
                        if let Some(item) = self.items.get_mut(id) {
                            item.del.get_or_insert(seq);
                        }
                    }
                }
            }
        }
    }

    /// Resolve positional changes on this `B`, applying them as it goes.
    fn resolve(
        &mut self,
        changes: &[Change],
        mut clock: u64,
        writer: Writer,
        seq: u64,
        base: u64,
    ) -> Vec<Event> {
        let mut out = Vec::new();
        for change in changes {
            match change {
                Change::Insert { rank, text } if !text.is_empty() => {
                    let at = self.cursor(u64::from(*rank));
                    let left = at.checked_sub(1).map(|at| self.order[at]);
                    let right = self.order[at..]
                        .iter()
                        .find(|id| !sequence::v2::absent(self.items[*id].dropped, base))
                        .copied();
                    let ids: Vec<Id> = (0..text.chars().count() as u64)
                        .map(|offset| Id {
                            writer,
                            clock: clock + offset,
                        })
                        .collect();
                    clock += ids.len() as u64;
                    let mut prev = left;
                    for (offset, id) in ids.iter().enumerate() {
                        self.order.insert(at + offset, *id);
                        self.items.insert(
                            *id,
                            Item {
                                left: prev,
                                right,
                                seq,
                                own: true,
                                del: None,
                                dropped: None,
                            },
                        );
                        prev = Some(*id);
                    }
                    out.push(Event::Insert { left, right, ids });
                }
                Change::Delete { rank, len } if *len > 0 => {
                    let targets = self.visible(u64::from(*rank), u64::from(*len));
                    for id in &targets {
                        if let Some(item) = self.items.get_mut(id) {
                            item.del = Some(seq);
                        }
                    }
                    out.push(Event::Delete { targets });
                }
                _ => {}
            }
        }
        out
    }

    /// Take `branch`'s order for the items this branch holds: the order a record reads once its
    /// writer's overrides at or below its floor stand expired. An item one holds and the other
    /// does not (purged on one side only) keeps the full branch's order.
    fn follow(&mut self, branch: &[Id]) {
        let order: Vec<Id> = branch
            .iter()
            .filter(|id| self.items.contains_key(id))
            .copied()
            .collect();
        if order.len() == self.order.len() {
            self.order = order;
        }
    }

    fn drop_ids(&mut self, ids: &[Id], seq: u64) {
        for id in ids {
            if let Some(item) = self.items.get_mut(id) {
                item.dropped = Some(seq);
            }
        }
    }

    fn purge(&mut self, ids: &HashSet<Id>) {
        self.order.retain(|id| !ids.contains(id));
        self.items.retain(|id, _| !ids.contains(id));
    }
}

fn signed(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// A merged record as the candidate keeps it for later folds, with the full branch's events.
#[derive(Clone)]
struct Folded {
    base: u64,
    /// The record's floor (`Placing::pin`): its branch at every placement holds only the
    /// overrides placed past it.
    pin: u64,
    seq: u64,
    edits: Vec<EditForm>,
    events: Vec<Event>,
}

/// G1's counters.
#[derive(Clone, Debug, Default)]
pub(crate) struct Gates {
    pub(crate) placements: u64,
    pub(crate) mismatches: u64,
    pub(crate) roots: u64,
    pub(crate) b_checked: u64,
    pub(crate) b_mismatches: u64,
    pub(crate) errors: u64,
    pub(crate) rebuild_checks: u64,
    pub(crate) rebuild_mismatches: u64,
    pub(crate) resolve_checked: u64,
    pub(crate) resolve_differ: u64,
    pub(crate) dev_checked: u64,
    pub(crate) dev_differ: u64,
    pub(crate) held_max: usize,
    pub(crate) held_bound_breaks: u64,
    pub(crate) expired: u64,
    pub(crate) expired_read: u64,
    pub(crate) marks_expired: u64,
    pub(crate) drops: u64,
    pub(crate) purges: u64,
    pub(crate) kept: u64,
    pub(crate) waited_named: u64,
    /// Pages a reopen read back through the page codec, and those that came back otherwise.
    pub(crate) codec_pages: u64,
    /// Placements of records whose base stands below an earlier own Head entry's seq.
    pub(crate) under_head: u64,
    /// Placements of records whose base is a drop's seq.
    pub(crate) at_drop: u64,
    pub(crate) codec_differ: u64,
    /// Head placements' canonical ops, their bytes, and the items integration compared.
    pub(crate) ops: u64,
    pub(crate) op_bytes: u64,
    pub(crate) scans: u64,
    pub(crate) first: Option<String>,
    pub(crate) firsts: BTreeMap<&'static str, String>,
}

impl Gates {
    fn fail(&mut self, kind: &'static str, what: String) {
        if self.first.is_none() {
            self.first = Some(what.clone());
        }
        self.firsts.entry(kind).or_insert(what);
    }
}

pub(crate) struct Candidate {
    /// Whether the field is a rich text.
    rich: bool,
    store: Memory,
    text: Text,
    versions: BTreeMap<u64, Text>,
    folded: BTreeMap<(Writer, u64), Folded>,
    fulls: BTreeMap<Writer, Full>,
    observer: Full,
    seq: u64,
    hashes: Hashes,
    /// Each row's base, for the drop rule's `low`.
    bases: Vec<u64>,
    /// Each writer's overrides as its device holds them (by run), and the expired ones by seq.
    devices: HashMap<Writer, BTreeSet<Id>>,
    expired: HashMap<Writer, u64>,
    /// The newest seq a Head entry written for each writer's record was placed at.
    headed: HashMap<Writer, u64>,
    /// The seqs drops took items out at.
    drops: BTreeSet<u64>,
    pub(crate) gates: Gates,
    /// What the v2 engine's pushes allocated: `B`, the resolution and the placement.
    pub(crate) spent: crate::Spent,
}

impl Candidate {
    pub(crate) fn new(writers: &[Writer], rich: bool) -> Self {
        let empty = if rich { Text::rich(0) } else { Text::new(0) };
        let mut versions = BTreeMap::new();
        versions.insert(0, empty.clone());
        Self {
            rich,
            store: Memory::new(),
            text: empty,
            versions,
            folded: BTreeMap::new(),
            fulls: writers
                .iter()
                .map(|writer| (*writer, Full::default()))
                .collect(),
            observer: Full::default(),
            seq: 0,
            hashes: Hashes::default(),
            bases: Vec::new(),
            devices: writers
                .iter()
                .map(|writer| (*writer, BTreeSet::new()))
                .collect(),
            expired: HashMap::new(),
            headed: HashMap::new(),
            drops: BTreeSet::new(),
            gates: Gates::default(),
            spent: crate::Spent::default(),
        }
    }

    /// The head's runs in the run codec, beside its placements' ops and scans.
    pub(crate) fn size(&self) -> String {
        let runs = self.text.order.runs().unwrap_or_default();
        crate::size(
            &runs,
            (self.gates.ops, self.gates.op_bytes, self.gates.scans),
        )
    }

    pub(crate) fn hashes(&self) -> Hashes {
        self.hashes
    }

    /// A record's floor: the lowest base among it and its writer's records its `B` folds, the
    /// records pending when it was authored.
    fn floor(&self, writer: Writer, base: u64, counter: u64) -> u64 {
        self.folded
            .range((writer, 0)..(writer, counter))
            .filter(|((held, _), folded)| *held == writer && folded.seq > base)
            .map(|(_, folded)| folded.base)
            .min()
            .unwrap_or(base)
            .min(base)
    }

    /// `B` for `writer`'s record at `base`: the version root there, loaded with its overrides as
    /// they stood, and the writer's merged records placed past it folded on, in counter order,
    /// each at its own floor. `devices` keeps only the overrides the writer's device holds.
    fn base(&self, writer: Writer, base: u64, counter: u64, device: bool) -> Result<Text, String> {
        let (_, version) = self
            .versions
            .range(..=base)
            .next_back()
            .ok_or("no version at or below the base")?;
        let mut text = version.clone();
        if device {
            let held = self.devices.get(&writer).cloned().unwrap_or_default();
            text.overrides
                .retain(|held_one| held_one.writer != writer || held.contains(&held_one.first));
        }
        for (&(held, held_counter), folded) in self.folded.range((writer, 0)..(writer, counter)) {
            if held != writer || folded.seq <= base {
                continue;
            }
            let placing = Placing {
                writer,
                base: folded.base,
                pin: folded.pin,
                seq: FOLD + held_counter,
                own: true,
                names: false,
            };
            let mut op = 0;
            for edit in &folded.edits {
                text.place(edit, &placing, &mut op)
                    .map_err(|error| format!("fold: {error}"))?;
            }
        }
        Ok(text)
    }

    fn full_base(&self, writer: Writer, base: u64, counter: u64) -> Full {
        let mut full = self.fulls[&writer].at(base);
        for (&(held, held_counter), folded) in self.folded.range((writer, 0)..(writer, counter)) {
            if held != writer || folded.seq <= base {
                continue;
            }
            full.apply(&folded.events, FOLD + held_counter, folded.base);
        }
        full
    }

    /// One push the oracle decided: `own` its settled record, `merged` whether it merged, `b` the
    /// text its `B` rendered, and its entry's seq, ops and root.
    #[expect(clippy::too_many_arguments, reason = "the oracle's push, whole")]
    #[expect(
        clippy::too_many_lines,
        reason = "a placement and its checks, end to end"
    )]
    pub(crate) fn push(
        &mut self,
        writer: Writer,
        counter: u64,
        base: u64,
        own: &Own,
        merged: bool,
        b: &Value,
        seq: u64,
        ops: &[Canon],
        root: [u8; 32],
    ) {
        self.gates.placements += 1;
        if self.drops.contains(&base) {
            self.gates.at_drop += 1;
        }
        if self.headed.get(&writer).is_some_and(|seq| base < *seq) {
            self.gates.under_head += 1;
        }
        if let Some(expired) = self.expired.get(&writer) {
            if base < *expired {
                self.gates.expired_read += 1;
            }
        }
        let changes: Vec<Change> = own.edits.iter().map(|edit| edit.change.clone()).collect();
        let floor = self.floor(writer, base, counter);
        let (mut usage, _) = crate::HEAP.measure(|| -> Result<(), String> {
            let mut b = self.base(writer, base, counter, false)?;
            let mut mint = Mint::new(own.writer, own.clock);
            let placing = Placing {
                writer,
                base,
                pin: floor,
                seq: FOLD + counter,
                own: true,
                names: false,
            };
            b.resolve(changes.clone(), &placing, &mut mint)
                .map(|_| ())
                .map_err(|error| error.to_string())
        });
        let resolved = (|| -> Result<Vec<EditForm>, String> {
            let mut text = self.base(writer, base, counter, false)?;
            let rendered = text.value().map_err(|error| error.to_string())?;
            self.gates.b_checked += 1;
            if rendered != *b {
                self.gates.b_mismatches += 1;
                self.gates.fail(
                    "b",
                    format!("B of {counter} at {base}: {rendered:?} oracle {b:?}"),
                );
            }
            // The writer's branch as this record reads it: its overrides placed at or below its
            // floor stand expired, the item at its shared position, as `expire` resyncs a full
            // branch once a pin passes them.
            let branch = branch(&text, writer, floor)?;
            let mut mint = Mint::new(own.writer, own.clock);
            let placing = Placing {
                writer,
                base,
                pin: floor,
                seq: FOLD + counter,
                own: true,
                names: false,
            };
            let edits = text
                .resolve(changes.clone(), &placing, &mut mint)
                .map_err(|error| format!("resolve: {error}"))?;
            let mut full = self.full_base(writer, base, counter);
            full.follow(&branch);
            let events = full.resolve(&changes, own.clock, own.writer, FOLD + counter, base);
            self.gates.resolve_checked += 1;
            if !same(&edits, &events) {
                self.gates.resolve_differ += 1;
                self.gates.fail(
                    "resolve",
                    format!("resolution of {counter}: v2 {edits:?} full {events:?}"),
                );
            }
            if self.devices.get(&writer).is_some_and(|held| {
                let deployment: BTreeSet<Id> = self
                    .text
                    .overrides
                    .iter()
                    .filter(|held| held.writer == writer)
                    .map(|held| held.first)
                    .collect();
                *held != deployment
            }) {
                let mut text = self.base(writer, base, counter, true)?;
                let mut mint = Mint::new(own.writer, own.clock);
                let device = text
                    .resolve(changes.clone(), &placing, &mut mint)
                    .map_err(|error| format!("device resolve: {error}"))?;
                if device != edits {
                    self.gates.dev_differ += 1;
                }
            }
            self.gates.dev_checked += 1;
            self.folded.insert(
                (writer, counter),
                Folded {
                    base,
                    pin: floor,
                    seq,
                    edits: edits.clone(),
                    events,
                },
            );
            Ok(edits)
        })();
        let edits = match resolved {
            Ok(edits) => edits,
            Err(error) => {
                self.gates.errors += 1;
                self.gates.fail("error", format!("push {counter}: {error}"));
                Vec::new()
            }
        };
        let placing = Placing {
            writer,
            base,
            pin: floor,
            seq,
            own: true,
            names: true,
        };
        let mut placed: Vec<Placed> = Vec::new();
        let mut op = 0;
        let mut failed = Vec::new();
        let text = &mut self.text;
        let (placing_usage, ()) = crate::HEAP.measure(|| {
            for edit in &edits {
                match text.place(edit, &placing, &mut op) {
                    Ok(out) => placed.extend(out),
                    Err(error) => failed.push(error.to_string()),
                }
            }
        });
        usage.blocks += placing_usage.blocks;
        usage.allocated += placing_usage.allocated;
        self.spent.add(usage);
        for error in failed {
            self.gates.errors += 1;
            self.gates
                .fail("error", format!("place {counter}: {error}"));
        }
        for held in &placed {
            let mut bytes = value::Writer::new();
            sequence::v2::Op {
                path: Vec::new(),
                form: held.op.clone(),
            }
            .write(&mut bytes);
            self.gates.ops += 1;
            self.gates.op_bytes += bytes.finish().len() as u64;
            self.gates.scans += held.scanned;
        }
        let mine = positional(&placed);
        let theirs = coalesce(ops);
        if mine != theirs {
            self.gates.mismatches += 1;
            self.gates.fail(
                "ops",
                format!(
                    "placement of {counter} at {seq} ({}): v2 {mine:?} oracle {theirs:?}",
                    if merged { "merge" } else { "head" }
                ),
            );
        }
        match self.text.root(&mut self.hashes) {
            Ok(mine) if mine == root => {}
            _ => {
                self.gates.roots += 1;
                self.gates.fail("root", format!("root after {seq}"));
            }
        }
        let held = self.devices.entry(writer).or_default();
        for held_one in &self.text.overrides {
            if held_one.writer == writer && held_one.placed.seq == seq {
                held.insert(held_one.first);
            }
        }
        let events = self
            .folded
            .get(&(writer, counter))
            .map_or_else(Vec::new, |folded| folded.events.clone());
        if let Some(full) = self.fulls.get_mut(&writer) {
            full.apply(&events, seq, base);
        }
        for (held, full) in &mut self.fulls {
            if *held != writer {
                full.chain(ops, seq);
            }
        }
        self.observer.chain(ops, seq);
        if !merged {
            self.headed.insert(writer, seq);
        }
        self.seq = seq;
        self.bases.push(base);
        self.versions.insert(seq, self.text.clone());
        self.check("placement");
    }

    /// Every writer's branch from the shared order and its overrides, against its full branch.
    fn check(&mut self, when: &str) {
        let Ok(shared) = self.text.order.runs() else {
            self.gates.errors += 1;
            return;
        };
        let order: Vec<Id> = shared
            .iter()
            .flat_map(|run| (0..run.len).map(move |offset| run.first.add(offset)))
            .collect();
        self.gates.rebuild_checks += 1;
        if order != self.observer.order {
            self.gates.rebuild_mismatches += 1;
            self.gates.fail(
                "shared",
                format!("shared order after {when} at {}", self.seq),
            );
        }
        let writers: Vec<Writer> = self.fulls.keys().copied().collect();
        for writer in writers {
            let Ok(frame) =
                sequence::v2::Frame::new(&self.text.order, writer, &self.text.overrides)
            else {
                self.gates.errors += 1;
                continue;
            };
            let mut branch = Vec::with_capacity(order.len());
            for segment in frame.segments() {
                let from = usize::try_from(segment.from).unwrap_or(0);
                let to = usize::try_from(segment.to).unwrap_or(0);
                branch.extend_from_slice(&order[from..to]);
            }
            self.gates.rebuild_checks += 1;
            if branch != self.fulls[&writer].order {
                self.gates.rebuild_mismatches += 1;
                let at = branch
                    .iter()
                    .zip(&self.fulls[&writer].order)
                    .position(|(a, b)| a != b);
                self.gates.fail(
                    "branch",
                    format!(
                        "branch of {:02x?} after {when} at {}: first difference at {at:?} of {}/{}",
                        &writer.0[..3],
                        self.seq,
                        branch.len(),
                        self.fulls[&writer].order.len()
                    ),
                );
            }
        }
    }

    /// Overrides the deployment holds now, the most of any writer.
    pub(crate) fn sample(&mut self, k: u64) {
        let mut per: HashMap<Writer, usize> = HashMap::new();
        for held in &self.text.overrides {
            *per.entry(held.writer).or_default() += 1;
        }
        let most = per.values().copied().max().unwrap_or(0);
        self.gates.held_max = self.gates.held_max.max(most);
        if most as u64 > 2 * k + 10 {
            self.gates.held_bound_breaks += 1;
        }
    }

    /// Expire each writer's overrides and FIX 4 marks its pin has reached; each full branch then
    /// holds what its writer's frame does, as the spike's expiry rebuilt it.
    pub(crate) fn expire(&mut self, pins: &HashMap<Writer, u64>) {
        for (writer, pin) in pins {
            let marks = self
                .text
                .marks
                .iter()
                .filter(|mark| mark.writer == *writer && mark.seq <= *pin)
                .count();
            let floor = sequence::v2::Override::floor(&self.text.overrides, *writer, *pin);
            let newest = self
                .text
                .overrides
                .iter()
                .filter(|held| held.writer == *writer && held.placed.seq <= floor)
                .map(|held| held.placed.seq)
                .max();
            match self.text.expire(*writer, *pin) {
                Ok(gone) => {
                    self.gates.expired += gone as u64;
                    self.gates.marks_expired += marks as u64;
                    if let Some(newest) = newest {
                        let entry = self.expired.entry(*writer).or_default();
                        *entry = (*entry).max(newest);
                        if let Some(held) = self.devices.get_mut(writer) {
                            let live: BTreeSet<Id> = self
                                .text
                                .overrides
                                .iter()
                                .filter(|held| held.writer == *writer)
                                .map(|held| held.first)
                                .collect();
                            held.retain(|first| live.contains(first));
                        }
                        self.resync(*writer);
                    }
                }
                Err(error) => {
                    self.gates.errors += 1;
                    self.gates.fail("error", format!("expiry: {error}"));
                }
            }
        }
        self.versions.insert(self.seq, self.text.clone());
        self.check("expiry");
    }

    fn resync(&mut self, writer: Writer) {
        let Ok(shared) = self.text.order.runs() else {
            return;
        };
        let order: Vec<Id> = shared
            .iter()
            .flat_map(|run| (0..run.len).map(move |offset| run.first.add(offset)))
            .collect();
        if let Ok(frame) = sequence::v2::Frame::new(&self.text.order, writer, &self.text.overrides)
        {
            let mut out = Vec::with_capacity(order.len());
            for segment in frame.segments() {
                out.extend_from_slice(
                    &order[usize::try_from(segment.from).unwrap_or(0)
                        ..usize::try_from(segment.to).unwrap_or(0)],
                );
            }
            if let Some(full) = self.fulls.get_mut(&writer) {
                full.order = out;
            }
        }
    }

    /// Drop every tombstone §8.2 allows at the head, then purge every dropped run the floor and
    /// its `named` watermark have passed, none an override carries or names (FIX 3).
    #[expect(clippy::too_many_lines, reason = "the drop rule, then the purge rule")]
    pub(crate) fn collect(&mut self, floor: u64) {
        // A drop is an entry of its own: the seq after the head's, which the next record placed
        // shares here, since the oracle logs no drops.
        let head = self.seq + 1;
        let low = self
            .bases
            .iter()
            .skip(usize::try_from(floor).unwrap_or(0))
            .copied()
            .min()
            .unwrap_or(u64::MAX);
        let mut named: HashSet<Id> = HashSet::new();
        for full in self.fulls.values().chain(std::iter::once(&self.observer)) {
            for item in full.items.values() {
                if item.seq > floor && item.seq < FOLD {
                    named.extend(item.left);
                    named.extend(item.right);
                }
            }
        }
        let Ok(runs) = self.text.order.runs() else {
            self.gates.errors += 1;
            return;
        };
        let mut drops: Vec<(Id, u32)> = Vec::new();
        for run in &runs {
            if run.deleted.is_none() || run.dropped.is_some() {
                continue;
            }
            let mut start: Option<u32> = None;
            for offset in 0..=run.len {
                let take = offset < run.len
                    && run
                        .deleted_at(offset)
                        .is_some_and(|deleted| deleted.seq <= floor && deleted.seq <= low)
                    && !named.contains(&run.first.add(offset));
                match (take, start) {
                    (true, None) => start = Some(offset),
                    (false, Some(from)) => {
                        drops.push((run.first.add(from), offset - from));
                        start = None;
                    }
                    _ => {}
                }
            }
        }
        for (first, len) in &drops {
            if let Err(error) = self.text.order.drop_run(first, *len, head) {
                self.gates.errors += 1;
                self.gates.fail("error", format!("drop: {error}"));
            }
            let ids: Vec<Id> = (0..*len).map(|offset| first.add(offset)).collect();
            for full in self
                .fulls
                .values_mut()
                .chain(std::iter::once(&mut self.observer))
            {
                full.drop_ids(&ids, head);
            }
            self.gates.drops += u64::from(*len);
            self.drops.insert(head);
        }
        let Ok(runs) = self.text.order.runs() else {
            self.gates.errors += 1;
            return;
        };
        let mut overridden: HashSet<Id> = HashSet::new();
        for held in &self.text.overrides {
            overridden.insert(held.first);
            if let Under::After(id) = held.under {
                overridden.insert(id);
            }
        }
        let mut purged: HashSet<Id> = HashSet::new();
        for run in runs {
            let Some(dropped) = run.dropped else { continue };
            if dropped > floor {
                continue;
            }
            if run.named > floor {
                self.gates.waited_named += 1;
                continue;
            }
            if (0..run.len).any(|offset| overridden.contains(&run.first.add(offset))) {
                self.gates.kept += 1;
                continue;
            }
            match self.text.order.purge(&run.first, run.len) {
                Ok(()) => {
                    self.gates.purges += 1;
                    purged.extend((0..run.len).map(|offset| run.first.add(offset)));
                }
                Err(error) => {
                    self.gates.errors += 1;
                    self.gates.fail("error", format!("purge: {error}"));
                }
            }
        }
        if !purged.is_empty() {
            for full in self
                .fulls
                .values_mut()
                .chain(std::iter::once(&mut self.observer))
            {
                full.purge(&purged);
            }
        }
        self.versions.insert(head, self.text.clone());
        self.check("purge");
    }

    /// A lifecycle event of `writer`'s device (gate 4's driver): what becomes of the overrides it
    /// holds. With `carry` (the design: a snapshot carries them, a reclaim re-attributes them on
    /// both sides) nothing; without it a snapshot loses them on the device, and a reclaim on
    /// both sides.
    pub(crate) fn event(&mut self, writer: Writer, kind: &str, carry: bool) {
        if kind == "reopen" {
            self.reopen();
            return;
        }
        if carry {
            return;
        }
        match kind {
            "snapshot" => {
                if let Some(held) = self.devices.get_mut(&writer) {
                    held.clear();
                }
            }
            "reclaim" => {
                if let Some(held) = self.devices.get_mut(&writer) {
                    held.clear();
                }
                if self.text.expire(writer, u64::MAX).is_err() {
                    self.gates.errors += 1;
                }
                self.resync(writer);
            }
            _ => {}
        }
    }

    /// The head persisted (the pages changed since the last reopen, at the head's seq), every
    /// page it reaches written through the page codec and read back, as a reopened store reads
    /// its pages: each must decode to a page that encodes to the same bytes, and the field opened
    /// from the pages must render and root as the head does.
    fn reopen(&mut self) {
        self.store.stamp(self.seq);
        let mut hashes = Hashes::default();
        let Ok(roots) = self.text.persist(&mut self.store, &mut hashes) else {
            self.gates.errors += 1;
            return;
        };
        let Ok(pages) = pages(&self.store, &roots) else {
            self.gates.errors += 1;
            return;
        };
        for page in pages {
            self.gates.codec_pages += 1;
            let bytes = page.encode();
            let again = match &*page {
                Page::Order(_) => sequence::v2::OrderPage::decode(&bytes).map(|page| page.encode()),
                Page::View(_) => sequence::v2::ViewPage::decode(&bytes).map(|page| page.encode()),
            };
            if again.ok().as_ref() != Some(&bytes) {
                self.gates.codec_differ += 1;
            }
        }
        let opened = Text::open(
            0,
            &self.store,
            &roots,
            (self.text.overrides.clone(), self.text.marks.clone()),
            self.rich,
        );
        let Ok(mut opened) = opened else {
            self.gates.codec_differ += 1;
            return;
        };
        if opened.value().ok() != self.text.value().ok()
            || opened.root(&mut hashes).ok() != self.text.root(&mut self.hashes).ok()
            || opened.order.runs().ok() != self.text.order.runs().ok()
        {
            self.gates.codec_differ += 1;
        }
    }

    /// Unexpired overrides of `writer` the deployment holds above `pin`.
    pub(crate) fn live(&self, writer: &Writer, pin: u64) -> usize {
        self.text
            .overrides
            .iter()
            .filter(|held| held.writer == *writer && held.placed.seq > pin)
            .count()
    }
}

/// `writer`'s branch of `text` for a record of floor `pin`: the shared order, its runs spliced
/// as the writer's overrides placed past the floor put them.
fn branch(text: &Text, writer: Writer, pin: u64) -> Result<Vec<Id>, String> {
    let shared = text.order.runs().map_err(|error| error.to_string())?;
    let order: Vec<Id> = shared
        .iter()
        .flat_map(|run| (0..run.len).map(move |offset| run.first.add(offset)))
        .collect();
    let frame = sequence::v2::Frame::standing(&text.order, writer, &text.overrides, pin)
        .map_err(|error| error.to_string())?;
    let mut out = Vec::with_capacity(order.len());
    for segment in frame.segments() {
        out.extend_from_slice(
            &order[usize::try_from(segment.from).unwrap_or(0)
                ..usize::try_from(segment.to).unwrap_or(0)],
        );
    }
    Ok(out)
}

/// Every page the roots reach, read from `store`.
pub(crate) fn pages(store: &dyn Nodes, roots: &Roots) -> Result<Vec<std::sync::Arc<Page>>, String> {
    let mut out = Vec::new();
    let mut stack: Vec<sequence::v2::Key> = Vec::new();
    stack.extend(roots.order.iter().map(|top| top.key.clone()));
    for top in [&roots.view, &roots.marks] {
        if let Some(sequence::v2::Item {
            node: sequence::v2::Node::Page(key),
            ..
        }) = top
        {
            stack.push(key.clone());
        }
    }
    while let Some(key) = stack.pop() {
        let page = store.read(&key).map_err(|error| error.to_string())?;
        // A group's pages share its key, which their parent names once a page.
        let mut push = |child: &sequence::v2::Key| {
            if stack.last() != Some(child) {
                stack.push(child.clone());
            }
        };
        match &*page {
            Page::Order(order) => {
                if let sequence::v2::Body::Branch(children) = &order.body {
                    for child in children {
                        push(&child.key);
                    }
                }
            }
            Page::View(view) => {
                for item in &view.items {
                    if let sequence::v2::Node::Page(child) = &item.node {
                        push(child);
                    }
                }
            }
        }
        out.push(page);
    }
    Ok(out)
}

/// The candidate's resolution against the full branch's: inserts by origins, deletes by their
/// first and last targets. The full branch resolves no mark.
fn same(edits: &[EditForm], events: &[Event]) -> bool {
    let edits: Vec<&TextEdit> = edits
        .iter()
        .filter_map(|edit| match edit {
            EditForm::Text(edit) => Some(edit),
            _ => None,
        })
        .collect();
    edits.len() == events.len()
        && edits
            .iter()
            .zip(events)
            .all(|(edit, event)| match (*edit, event) {
                (
                    TextEdit::Insert { left, right, .. },
                    Event::Insert {
                        left: l, right: r, ..
                    },
                ) => left == l && right == r,
                (TextEdit::Delete(range), Event::Delete { targets }) => {
                    targets.first() == Some(&range.first) && targets.last() == Some(&range.last)
                }
                _ => false,
            })
}

#[derive(Debug, PartialEq)]
enum Ranked {
    Insert {
        rank: u64,
        left: Option<Id>,
        first: Id,
        text: String,
    },
    Delete {
        rank: u64,
        len: u64,
    },
    Mark {
        rank: u64,
        len: u64,
        key: String,
        value: Option<Value>,
    },
}

fn positional(placed: &[Placed]) -> Vec<Ranked> {
    let mut out: Vec<Ranked> = Vec::new();
    for held in placed {
        match &held.op {
            OpForm::Mark(op) => out.push(Ranked::Mark {
                rank: held.rank,
                len: held.len,
                key: op.key.clone(),
                value: op.value.clone(),
            }),
            OpForm::Text(TextOp::Insert { left, first, text }) => out.push(Ranked::Insert {
                rank: held.rank,
                left: *left,
                first: *first,
                text: text.clone(),
            }),
            OpForm::Text(TextOp::Delete(_)) => match out.last_mut() {
                Some(Ranked::Delete { rank, len }) if *rank == held.rank => *len += held.len,
                _ => out.push(Ranked::Delete {
                    rank: held.rank,
                    len: held.len,
                }),
            },
            OpForm::List(_) | OpForm::Keyed(_) | OpForm::Drop(_) => {}
        }
    }
    out
}

fn coalesce(ops: &[Canon]) -> Vec<Ranked> {
    let mut out: Vec<Ranked> = Vec::new();
    for canon in ops {
        match &canon.op {
            Op::Insert {
                rank,
                left,
                first,
                text,
            } => out.push(Ranked::Insert {
                rank: u64::from(*rank),
                left: *left,
                first: *first,
                text: text.clone(),
            }),
            Op::Delete { rank, len, .. } => match out.last_mut() {
                Some(Ranked::Delete {
                    rank: held,
                    len: total,
                }) if *held == u64::from(*rank) => *total += u64::from(*len),
                _ => out.push(Ranked::Delete {
                    rank: u64::from(*rank),
                    len: u64::from(*len),
                }),
            },
            Op::Mark {
                rank,
                len,
                key,
                value,
                ..
            } => out.push(Ranked::Mark {
                rank: u64::from(*rank),
                len: u64::from(*len),
                key: key.clone(),
                value: value.clone(),
            }),
            _ => {}
        }
    }
    out
}

/// A rich text's v2 root built afresh from `chars`, the oracle's scalars with their ids and the
/// marks each renders: each id-consecutive stretch inserted after the one before it, then each
/// maximal stretch of one key and value marked, as no history of either engine shapes it.
pub(crate) fn rebuilt(chars: &[sequence::Char]) -> Result<[u8; 32], String> {
    let mut text = Text::rich(0);
    let mut seq = 0u64;
    let mut left: Option<Id> = None;
    let mut at = 0;
    while at < chars.len() {
        let first = chars[at].id;
        let mut end = at + 1;
        while end < chars.len() && chars[end - 1].id.precedes(&chars[end].id) {
            end += 1;
        }
        seq += 1;
        let run: String = chars[at..end].iter().map(|held| held.ch).collect();
        text.apply(
            &OpForm::Text(TextOp::Insert {
                left,
                first,
                text: run,
            }),
            sequence::v2::Tag::new(seq, 0),
            None,
        )
        .map_err(|error| error.to_string())?;
        left = Some(chars[end - 1].id);
        at = end;
    }
    for (from, to, key, value) in sequence::mark_runs(chars) {
        seq += 1;
        let op = OpForm::Mark(sequence::v2::MarkOp {
            interval: sequence::v2::Interval {
                first: chars[from as usize].id,
                last: chars[to as usize - 1].id,
            },
            key,
            value: Some(value),
        });
        text.apply(&op, sequence::v2::Tag::new(seq, 0), None)
            .map_err(|error| error.to_string())?;
    }
    text.root(&mut Hashes::default())
        .map_err(|error| error.to_string())
}
