//! The deployment the device harness runs against, in process, on the v2 engine: the head and every
//! version, the log, each record as its writer's in-flight records fold it for a later `B`, and
//! the deployment's half of a record's settlement: its run compiled on `B` and compared with the
//! device's edits (model A), placed as written or as a Head. Collection drops and purges by the
//! tombstone rule (§8.2) under a floor of the pins it was told.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use sequence::v2::{
    self, EditForm, Hashes, Memory, Mint, Nodes, OpForm, Placing, Roots, Text, TextEdit, FOLD,
};
use sequence::{Answer, Change, Diff, Entry, Id, Own, Writer};
use value::Value;

/// What a device's handler does: delete `remove` scalars at `rank` and insert `text` there, on
/// whatever value it reads.
#[derive(Clone, Debug, Default)]
pub(crate) struct Intent {
    pub(crate) rank: usize,
    pub(crate) remove: usize,
    pub(crate) text: String,
    /// What the device's handler read.
    pub(crate) seen: String,
    /// The deployment's run writes otherwise than the device's, so the record settles Head.
    pub(crate) diverge: bool,
    /// The push answers merged, and the deployment then writes the record's Head with no
    /// changes, as it does for a record whose placement would cross a Convex limit.
    pub(crate) empty: bool,
    /// A text with marks's handler arguments (`apps::mutate`), which it runs in place of the
    /// rest.
    pub(crate) params: [u32; 4],
}

impl Intent {
    /// What the handler writes on `value`: a plain text's string, or a text with marks's value.
    pub(crate) fn write(&self, value: &Value) -> Value {
        if super::device::rich() && self.params == [0; 4] {
            return self.splice(value);
        }
        if super::device::rich() {
            let params = if self.diverge && !self.empty {
                super::apps::diverge(self.params)
            } else {
                self.params
            };
            return super::apps::mutate("rich", value, params);
        }
        Value::String(self.apply(match value {
            Value::String(text) => text,
            _ => "",
        }))
    }

    /// A text intent on a text with marks: its marks kept where their characters stay, none on
    /// what it inserts.
    fn splice(&self, value: &Value) -> Value {
        let Value::Object(fields) = value else {
            return value.clone();
        };
        let text = match fields.get("text") {
            Some(Value::String(text)) => text.as_str(),
            _ => "",
        };
        let written = self.apply(text);
        let len = text.chars().count();
        let at = self.rank.min(len);
        let end = (at + self.remove).min(len);
        let inserted = written.chars().count() + end - at - len;
        let moved = |p: usize| {
            if p <= at {
                p
            } else {
                p.max(end) - end + at + inserted
            }
        };
        let number = |value: Option<&Value>| match value {
            Some(Value::Float64(number)) => format!("{number:.0}").parse().unwrap_or(0),
            _ => 0,
        };
        let mut marks = Vec::new();
        if let Some(Value::Array(held)) = fields.get("marks") {
            for mark in held {
                let Value::Object(mark) = mark else { continue };
                let (from, to): (usize, usize) = (number(mark.get("from")), number(mark.get("to")));
                for (from, to) in [(from, to.min(at)), (from.max(end), to)] {
                    let (from, to) = (moved(from), moved(to));
                    if from < to {
                        let mut out = mark.clone();
                        let float =
                            |at: usize| Value::Float64(f64::from(u32::try_from(at).unwrap_or(0)));
                        out.insert("from", float(from));
                        out.insert("to", float(to));
                        marks.push(Value::Object(out));
                    }
                }
            }
        }
        let mut out = fields.clone();
        out.insert("marks", Value::Array(marks));
        out.insert("text", Value::String(written));
        Value::Object(out)
    }

    pub(crate) fn apply(&self, value: &str) -> String {
        let chars: Vec<char> = value.chars().collect();
        let at = self.rank.min(chars.len());
        let end = (at + self.remove).min(chars.len());
        let mut out: String = chars[..at].iter().collect();
        out.push_str(&self.text);
        if self.diverge && !self.empty {
            out.push('#');
        }
        out.extend(&chars[end..]);
        out
    }
}

struct Folded {
    base: u64,
    pin: u64,
    seq: u64,
    edits: Vec<EditForm>,
}

#[derive(Default, Debug)]
pub(crate) struct Counts {
    pub(crate) records: u64,
    /// Heads written with no changes for records their pushes answered merged.
    pub(crate) empties: u64,
    pub(crate) merged: u64,
    pub(crate) heads: u64,
    /// Records whose device resolution differed from the deployment's on its `B`.
    pub(crate) differ: u64,
    pub(crate) errors: u64,
    pub(crate) first: Option<String>,
    pub(crate) drops: u64,
    pub(crate) purges: u64,
    /// Records whose edits named a dropped or purged id when pushed, by whether their writer's
    /// pin held the floor.
    pub(crate) named_pinned: u64,
    pub(crate) named_pinned_merged: u64,
    pub(crate) named_unpinned: u64,
    pub(crate) named_unpinned_headed: u64,
    pub(crate) held_max: usize,
}

impl Counts {
    pub(crate) fn fail(&mut self, what: String) {
        self.errors += 1;
        if self.first.is_none() {
            self.first = Some(what);
        }
    }
}

/// A snapshot as `open` and `read` answer it: its seq, its items, its tops, its root and the
/// records of the opener's writer it holds.
pub(crate) type Snapshot = (u64, Vec<Vec<u8>>, Vec<u8>, [u8; 32], Vec<u64>);

pub(crate) struct Deployment {
    pub(crate) head: Text,
    pub(crate) seq: u64,
    versions: BTreeMap<u64, Text>,
    pub(crate) log: Vec<Entry>,
    pub(crate) heads: BTreeMap<u64, Own>,
    records: BTreeMap<(Writer, u64), Folded>,
    /// A fresh writer's earlier writers, whose records and overrides its `B` reads as its own.
    aliases: HashMap<Writer, Vec<Writer>>,
    /// The pins the floor is taken over, by writer.
    pub(crate) pins: HashMap<Writer, u64>,
    /// The bases of the entries placed, by seq.
    bases: BTreeMap<u64, u64>,
    pub(crate) counts: Counts,
    /// Every snapshot's pages: a page a version shares with an earlier snapshot keeps its row.
    memory: Memory,
    /// Some runs write otherwise than their device's: a record whose `B` folds one of them
    /// resolves apart by design, so none is counted.
    pub(crate) diverging: bool,
}

const DEPLOYMENT: Writer = Writer([2; 17]);

fn text_edits(edits: &[v2::Edit]) -> Vec<EditForm> {
    edits.iter().map(|edit| edit.form.clone()).collect()
}

fn named(edit: &EditForm) -> Vec<Id> {
    match edit {
        EditForm::Text(TextEdit::Insert { left, right, .. }) => {
            left.iter().chain(right.iter()).copied().collect()
        }
        EditForm::Text(TextEdit::Delete(range)) => vec![range.first, range.last],
        _ => Vec::new(),
    }
}

impl Deployment {
    pub(crate) fn new() -> Self {
        let mut versions = BTreeMap::new();
        versions.insert(0, super::device::text());
        Self {
            head: super::device::text(),
            seq: 0,
            versions,
            log: Vec::new(),
            heads: BTreeMap::new(),
            records: BTreeMap::new(),
            aliases: HashMap::new(),
            pins: HashMap::new(),
            bases: BTreeMap::new(),
            counts: Counts::default(),
            memory: Memory::new(),
            diverging: false,
        }
    }

    fn writers(&self, writer: Writer) -> Vec<Writer> {
        let mut out = self.aliases.get(&writer).cloned().unwrap_or_default();
        out.push(writer);
        out
    }

    /// `B` for `writer`'s record at `base`: the version there, its overrides as they stood, its
    /// earlier writers' runs read as its own, then its records placed past the base folded on.
    fn base(&self, writer: Writer, base: u64, counter: u64) -> Result<Text, sequence::Error> {
        let (_, version) = self
            .versions
            .range(..=base)
            .next_back()
            .ok_or_else(|| sequence::Error::mismatch("no version"))?;
        let mut text = version.clone();
        let writers = self.writers(writer);
        for &from in &writers {
            if from != writer {
                text.reattribute(from, writer)?;
            }
        }
        let mut index = 0;
        for &from in &writers {
            let end = if from == writer { counter } else { u64::MAX };
            for ((_, _), folded) in self.records.range((from, 0)..(from, end)) {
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
                let mut op = 0;
                for edit in &folded.edits {
                    text.place(edit, &placing, &mut op)?;
                }
            }
        }
        Ok(text)
    }

    /// The fold index the record itself takes in its `B`.
    fn after(&self, writer: Writer, base: u64, counter: u64) -> u64 {
        let mut index = 1;
        for from in self.writers(writer) {
            let end = if from == writer { counter } else { u64::MAX };
            index += self
                .records
                .range((from, 0)..(from, end))
                .filter(|(_, folded)| folded.seq > base)
                .count() as u64;
        }
        index
    }

    /// The oldest state the deployment keeps, which a record whose pin never landed is read at
    /// when its base is below it.
    pub(crate) fn floor(&self) -> u64 {
        self.pins.values().copied().min().unwrap_or(self.seq)
    }

    /// One record of `writer` (its wire counter): its run compiled on its `B`, placed as the
    /// device wrote it when that compile is its edits, else as a Head.
    #[expect(clippy::too_many_arguments, reason = "one record's whole push")]
    #[expect(
        clippy::too_many_lines,
        reason = "a record's compile, verdict and placement, end to end"
    )]
    pub(crate) fn push(
        &mut self,
        writer: Writer,
        counter: u64,
        (base, pin): (u64, u64),
        clock: u64,
        edits: &[v2::Edit],
        intent: &Intent,
        pinned: bool,
    ) -> Answer {
        self.counts.records += 1;
        let edits = text_edits(edits);
        let seq = self.seq + 1;
        let read = if pinned { base } else { base.max(self.floor()) };
        let ids: Vec<Id> = edits.iter().flat_map(named).collect();
        let names_dropped = ids.iter().any(|id| match self.head.order.locate(id) {
            Ok(Some(spot)) => spot.run.dropped.is_some(),
            _ => true,
        });
        let compiled = (|| -> Result<(Text, Vec<EditForm>), sequence::Error> {
            let mut b = self.base(writer, read, counter)?;
            let changes: Vec<Change> = if super::device::rich() {
                let shown = b.value()?;
                let marks = b.marks()?;
                Diff::rich_changes(
                    ((b.chunks(), b.chunks_rev()), &marks),
                    &intent.write(&shown),
                )?
            } else {
                let shown = b.render()?;
                Diff::text_changes(
                    (
                        std::iter::once(shown.as_str()),
                        std::iter::once(shown.as_str()),
                    ),
                    &intent.apply(&shown),
                )
            };
            let placing = Placing {
                writer,
                base: read,
                pin,
                seq: FOLD + self.after(writer, read, counter),
                own: true,
                names: false,
            };
            let start = b.clone();
            let mut mint = Mint::new(writer, clock);
            let resolved = b.resolve(&changes, &placing, &mut mint)?;
            if resolved == edits && read == base {
                return Ok((b, resolved));
            }
            let mut b = start;
            let mut mint = Mint::new(Writer::head(writer, counter), 0);
            let head = b.resolve(&changes, &placing, &mut mint)?;
            Ok((b, head))
        })();
        let (merged, placed_edits) = match compiled {
            Ok((_, resolved)) => (resolved == edits && read == base, resolved),
            Err(error) => {
                self.counts.fail(format!("compile of {counter}: {error}"));
                (true, edits)
            }
        };
        if names_dropped {
            if pinned {
                self.counts.named_pinned += 1;
                self.counts.named_pinned_merged += u64::from(merged);
            } else {
                self.counts.named_unpinned += 1;
                self.counts.named_unpinned_headed += u64::from(!merged);
            }
        }
        if !merged && pinned && !self.diverging {
            self.counts.differ += 1;
            self.counts.fail(format!(
                "record {counter} of {:02x?} at {base} resolved apart",
                &writer.0[1..4]
            ));
        }
        let placing = Placing {
            writer,
            base: read,
            pin,
            seq,
            own: true,
            names: true,
        };
        let empty = intent.empty;
        let placed_edits = if empty { Vec::new() } else { placed_edits };
        let mut op = 0;
        let mut ops = Vec::new();
        for edit in &placed_edits {
            match self.head.place(edit, &placing, &mut op) {
                Ok(placed) => ops.extend(placed.into_iter().map(|placed| v2::Op {
                    path: Vec::new(),
                    form: placed.op,
                })),
                Err(error) => self.counts.fail(format!("place {counter}: {error}")),
            }
        }
        let root = self.root();
        let entry = if merged && !empty {
            self.counts.merged += 1;
            Entry {
                seq,
                writer,
                counter,
                head_of: None,
                root,
                ops: Vec::new(),
                resolved: ops,
            }
        } else {
            self.counts.heads += 1;
            self.counts.empties += u64::from(empty);
            let author = Writer::head(writer, counter);
            self.heads.insert(
                seq,
                Own {
                    counter,
                    base: read,
                    clock: 0,
                    writer: author,
                    edits: Vec::new(),
                    fixes: Vec::new(),
                    resolved: placed_edits
                        .iter()
                        .map(|edit| v2::Edit {
                            path: Vec::new(),
                            form: edit.clone(),
                        })
                        .collect(),
                },
            );
            Entry {
                seq,
                writer: author,
                counter: 0,
                head_of: Some((writer, counter)),
                root,
                ops: Vec::new(),
                resolved: ops,
            }
        };
        self.records.insert(
            (writer, counter),
            Folded {
                base: read,
                pin,
                seq,
                edits: placed_edits,
            },
        );
        self.commit(entry, read);
        if merged || empty {
            Answer::Merge { counter }
        } else {
            Answer::Head { counter }
        }
    }

    fn root(&mut self) -> [u8; 32] {
        self.head.root(&mut Hashes::default()).unwrap_or([0; 32])
    }

    fn commit(&mut self, entry: Entry, base: u64) {
        self.seq = entry.seq;
        self.bases.insert(entry.seq, base);
        self.log.push(entry);
        self.versions.insert(self.seq, self.head.clone());
        let mut per: HashMap<Writer, usize> = HashMap::new();
        for held in &self.head.overrides {
            *per.entry(held.writer).or_default() += 1;
        }
        self.counts.held_max = self
            .counts
            .held_max
            .max(per.values().copied().max().unwrap_or(0));
    }

    /// `writer`'s pin rose to `pin`: its overrides and marks at or below it expire.
    pub(crate) fn pin(&mut self, writer: Writer, pin: u64, counted: bool) {
        if counted {
            self.pins.insert(writer, pin);
        }
        if let Err(error) = self.head.expire(writer, pin) {
            self.counts.fail(format!("expiry: {error}"));
        }
    }

    /// The reclaim's answer: the fresh writer takes the old one's frame.
    pub(crate) fn reclaim(&mut self, from: Writer, to: Writer) {
        if let Err(error) = self.head.reattribute(from, to) {
            self.counts.fail(format!("reattribute: {error}"));
        }
        let mut earlier = self.aliases.remove(&from).unwrap_or_default();
        earlier.push(from);
        self.aliases.insert(to, earlier);
        if let Some(pin) = self.pins.remove(&from) {
            self.pins.insert(to, pin);
        }
    }

    /// A snapshot served to `writer`'s replica at the head: its pages (each its key and the
    /// page), the version's tops and root, and the records of the replica's writers it holds.
    pub(crate) fn snapshot(&mut self, writer: Writer) -> Snapshot {
        let mine = self.writers(writer);
        let mut text = self.head.clone();
        let others: BTreeSet<[u8; 17]> = text
            .overrides
            .iter()
            .map(|held| held.writer.0)
            .chain(text.marks.iter().map(|mark| mark.writer.0))
            .filter(|other| !mine.iter().any(|mine| mine.0 == *other))
            .collect();
        for other in others {
            if let Err(error) = text.expire(Writer(other), u64::MAX) {
                self.counts.fail(format!("snapshot expiry: {error}"));
            }
        }
        let memory = &mut self.memory;
        memory.stamp(self.seq);
        let mut hashes = Hashes::default();
        let roots = text.persist(memory, &mut hashes).unwrap_or_default();
        let root = text.root(&mut hashes).unwrap_or([0; 32]);
        let mut pages = Vec::new();
        let mut keys: Vec<v2::Key> = Vec::new();
        keys.extend(roots.order.iter().map(|top| top.key.clone()));
        if let Some(v2::Item {
            node: v2::Node::Page(key),
            ..
        }) = &roots.view
        {
            keys.push(key.clone());
        }
        if let Some(v2::Item {
            node: v2::Node::Page(key),
            ..
        }) = &roots.marks
        {
            keys.push(key.clone());
        }
        while let Some(key) = keys.pop() {
            let Ok(page) = self.memory.read(&key) else {
                self.counts.fail("a snapshot page".to_owned());
                continue;
            };
            // A group's pages share its key, which their parent names once a page.
            let mut push = |child: &v2::Key| {
                if keys.last() != Some(child) {
                    keys.push(child.clone());
                }
            };
            match &*page {
                v2::Page::Order(order) => {
                    if let v2::Body::Branch(children) = &order.body {
                        for child in children {
                            push(&child.key);
                        }
                    }
                }
                v2::Page::View(view) => {
                    for item in &view.items {
                        if let v2::Node::Page(key) = &item.node {
                            push(key);
                        }
                    }
                }
            }
            let mut out = value::Writer::new();
            key.write(&mut out);
            out.raw(&page.encode());
            pages.push(out.finish());
        }
        let held = self
            .records
            .range((writer, 0)..(writer, u64::MAX))
            .filter(|(_, folded)| folded.seq <= self.seq)
            .map(|((_, counter), _)| *counter)
            .collect();
        (self.seq, pages, Roots::encode(&roots), root, held)
    }

    /// Drop every tombstone the rule allows at the head, as an entry, then purge every dropped
    /// run the floor and its `named` watermark have passed, none an override carries or names.
    pub(crate) fn collect(&mut self) {
        let floor = self.floor();
        let low = self
            .bases
            .range(floor + 1..)
            .map(|(_, base)| *base)
            .min()
            .unwrap_or(u64::MAX);
        let Ok(runs) = self.head.order.runs() else {
            self.counts.fail("runs".to_owned());
            return;
        };
        let mut drops: Vec<(Id, u32)> = Vec::new();
        for run in &runs {
            if run.deleted.is_none() || run.dropped.is_some() || run.named > floor {
                continue;
            }
            let mut start: Option<u32> = None;
            for offset in 0..=run.len {
                let take = offset < run.len
                    && run
                        .deleted_at(offset)
                        .is_some_and(|deleted| deleted.seq <= floor && deleted.seq <= low);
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
        if !drops.is_empty() {
            let seq = self.seq + 1;
            for (first, len) in &drops {
                if let Err(error) = self.head.order.drop_run(first, *len, seq) {
                    self.counts.fail(format!("drop: {error}"));
                }
                self.counts.drops += u64::from(*len);
            }
            let root = self.root();
            let entry = Entry {
                seq,
                writer: DEPLOYMENT,
                counter: 0,
                head_of: None,
                root,
                ops: Vec::new(),
                resolved: vec![v2::Op {
                    path: Vec::new(),
                    form: OpForm::Drop(drops),
                }],
            };
            let base = self.seq;
            self.commit(entry, base);
        }
        let mut overridden: HashSet<Id> = HashSet::new();
        for held in &self.head.overrides {
            overridden.insert(held.first);
            if let v2::Under::After(id) = held.under {
                overridden.insert(id);
            }
        }
        let Ok(runs) = self.head.order.runs() else {
            return;
        };
        for run in runs {
            let Some(dropped) = run.dropped else { continue };
            if dropped > floor
                || run.named > floor
                || (0..run.len).any(|offset| overridden.contains(&run.first.add(offset)))
            {
                continue;
            }
            match self.head.order.purge(&run.first, run.len) {
                Ok(()) => self.counts.purges += 1,
                Err(error) => self.counts.fail(format!("purge: {error}")),
            }
        }
        self.versions.insert(self.seq, self.head.clone());
    }

    /// Unexpired overrides of `writer` above `pin`.
    pub(crate) fn live(&self, writer: Writer, pin: u64) -> usize {
        self.head
            .overrides
            .iter()
            .filter(|held| held.writer == writer && held.placed.seq > pin)
            .count()
    }

    pub(crate) fn tombstones(&self) -> u64 {
        self.head.order.total() - self.head.order.visible()
    }

    pub(crate) fn value(&self) -> Value {
        self.head.value().unwrap_or(Value::Null)
    }
}
