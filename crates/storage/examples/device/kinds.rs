//! The device field store's gates for every kind but a text: real stores driven through the
//! field store's receivers against an in-process deployment holding the field as the v2 engine's
//! `Field`. A record's handler is the kinds harness's application (`apps::mutate`), run by the
//! device on its overlay and by the deployment on `B`; the deployment's compile of it is the
//! device's edits exactly when they read the same value, and the record then merges as written,
//! else settles as a Head.
//!
//! - `kinds` (G1, G2, G6): three devices write at in-flight depth `k`, each record's resolution on
//!   the device compared with the deployment's on its `B`; with events, a snapshot install, a
//!   reopen or a reclaim fires on a device at random (`ONLY=<event>` fires that one alone). The
//!   third device's pin never lands when `UNPINNED=1`, so collection drops what its records stand
//!   on (G6). `DIVERGE` and `EMPTY` as for the text.
//! - `kinds-crash` (G10): a crash image of the device's store after every store operation,
//!   reopened.
//! - `kinds-cost`: a write's heap in the store, on a field grown by 1,500 writes (`GROW=a,b`
//!   for others), at 0, 1 and 8 records pending. `SEED=n` first writes a list, tree or document
//!   `n` items long, a hundred items a write; `SIZE` prints the grown value's size.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use sequence::v2::{self, Field as Engine, Hashes, Memory, Mint, Nodes, Placing, Tag, FOLD};
use sequence::{Answer, Diff, Edits, Entry, Kind, Own, Writer};
use storage::{EmbeddedStore, Fed, Field, FieldAt, MergeFieldDef, MergeFieldKind, StoreSchema};
use storage::{StorageError, TableDef, TablePlacement, Value};

use super::{apps, fresh, image, Random};

const TABLE: &str = "notes";
const ROW: &str = "notes|row";
const FIELD: &str = "data";
const NAME: &[u8] = b"notes-row-data";
const DEPLOYMENT: Writer = Writer([2; 17]);

/// Every kind the harness drives, by the name its application goes by. A text with marks is a
/// text's field (`RICH=1` on the text gates).
pub(crate) const KINDS: [&str; 10] = [
    "list", "tree", "cycle", "map", "set", "count", "cell", "doc", "ids", "optional",
];

/// The schema `name` names, as the kinds harness declares it.
fn kind(name: &str) -> Kind {
    let block = || Kind::Map(vec![("content".to_owned(), Kind::Rich)]);
    match name {
        "list" => Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)]))),
        "tree" | "cycle" => Kind::Tree(Box::new(Kind::Map(Vec::new()))),
        "map" => Kind::Map(vec![
            ("tags".to_owned(), Kind::Set),
            ("score".to_owned(), Kind::Count),
        ]),
        "set" => Kind::Set,
        "count" => Kind::Count,
        "doc" => Kind::Map(vec![
            ("title".to_owned(), Kind::Rich),
            ("blocks".to_owned(), Kind::Tree(Box::new(block()))),
        ]),
        "ids" => Kind::List(Box::new(Kind::Value)),
        "optional" => Kind::Map(vec![("cell".to_owned(), Kind::Cell)]),
        _ => Kind::Cell,
    }
}

fn params(random: &mut Random) -> [u32; 4] {
    let mut draw = || u32::try_from(random.next() % 1_000_000).unwrap_or(0);
    [draw(), draw(), draw(), draw()]
}

struct Folded {
    base: u64,
    pin: u64,
    seq: u64,
    minter: Writer,
    clock: u64,
    edits: Vec<v2::Edit>,
}

#[derive(Default, Debug)]
pub(crate) struct Counts {
    records: u64,
    empties: u64,
    merged: u64,
    heads: u64,
    /// Records whose device resolution differed from the deployment's on its `B`.
    differ: u64,
    errors: u64,
    first: Option<String>,
    drops: u64,
    purges: u64,
    /// Records of a writer whose pin never landed read at the floor above their base, and
    /// those that settled Head.
    lifted: u64,
    lifted_headed: u64,
    held_max: usize,
    /// Samples where a writer held more overrides than `room` and the moves its records placed
    /// past its branch's floor: the overrides in flight.
    held_breaks: u64,
}

impl Counts {
    fn fail(&mut self, what: String) {
        self.errors += 1;
        if self.first.is_none() {
            self.first = Some(what);
        }
    }
}

/// The pages a field's open reads: every page a snapshot of it serves.
struct Reads<'a> {
    memory: &'a Memory,
    keys: RefCell<HashSet<v2::Key>>,
}

impl Nodes for Reads<'_> {
    fn read(&self, key: &v2::Key) -> Result<Arc<v2::Page>, sequence::Error> {
        self.keys.borrow_mut().insert(key.clone());
        self.memory.read(key)
    }

    fn write(&mut self, _: v2::Page) -> Result<v2::Key, sequence::Error> {
        Err(sequence::Error::mismatch(
            "a snapshot's read writes nothing",
        ))
    }

    fn retire(&mut self, _: &v2::Key) -> Result<(), sequence::Error> {
        Ok(())
    }
}

/// A snapshot as the deployment serves it: its seq, its pages, its tops, its root and the
/// records of the opener's writer it holds.
type Snapshot = (u64, Vec<Vec<u8>>, Vec<u8>, [u8; 32], Vec<u64>);

struct Deployment {
    name: &'static str,
    kind: Kind,
    head: Engine,
    seq: u64,
    versions: BTreeMap<u64, Engine>,
    log: Vec<Entry>,
    heads: BTreeMap<u64, Own>,
    records: BTreeMap<(Writer, u64), Folded>,
    aliases: HashMap<Writer, Vec<Writer>>,
    pins: HashMap<Writer, u64>,
    bases: BTreeMap<u64, u64>,
    counts: Counts,
    memory: Memory,
    diverging: bool,
    /// The overrides a writer may hold beside its moves in flight: 2k + 10.
    room: usize,
    /// The pin each writer's overrides last expired at.
    expired: HashMap<Writer, u64>,
}

impl Deployment {
    fn new(name: &'static str) -> Result<Self, sequence::Error> {
        let kind = kind(name);
        let head = Engine::new(&kind)?;
        let mut versions = BTreeMap::new();
        versions.insert(0, head.clone());
        Ok(Self {
            name,
            kind,
            head,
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
            room: usize::MAX,
            expired: HashMap::new(),
        })
    }

    fn writers(&self, writer: Writer) -> Vec<Writer> {
        let mut out = self.aliases.get(&writer).cloned().unwrap_or_default();
        out.push(writer);
        out
    }

    /// `B` for `writer`'s record at `base`: the version there, its earlier writers' frames read
    /// as its own, then its records placed past the base folded on. Answers it with the fold
    /// index the record itself takes.
    fn base(
        &self,
        writer: Writer,
        base: u64,
        counter: u64,
    ) -> Result<(Engine, u64), sequence::Error> {
        let (_, version) = self
            .versions
            .range(..=base)
            .next_back()
            .ok_or_else(|| sequence::Error::mismatch("no version"))?;
        let mut field = version.clone();
        let writers = self.writers(writer);
        for &from in &writers {
            if from != writer {
                field.reclaim(from, writer);
            }
        }
        let mut index = 0;
        for &from in &writers {
            let end = if from == writer { counter } else { u64::MAX };
            for folded in self
                .records
                .range((from, 0)..(from, end))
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
        }
        Ok((field, index + 1))
    }

    fn floor(&self) -> u64 {
        self.pins.values().copied().min().unwrap_or(self.seq)
    }

    /// The handler's write on `b`, compiled under `minter` from `clock`.
    fn compile(
        b: &mut Engine,
        written: &Value,
        placing: &Placing,
        (minter, clock): (Writer, u64),
    ) -> Result<Vec<v2::Edit>, sequence::Error> {
        let mut changes = Diff::edits(b, written, minter, clock)?;
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        Mint::renumber(&mut changes, minter, clock);
        b.resolve(changes.clone(), placing, &mut Mint::new(minter, clock))
    }

    /// One record of `writer` (its wire counter): its run on `B`, placed as the device wrote it
    /// when the run's compile is its edits, else as a Head.
    #[expect(clippy::too_many_arguments, reason = "one record's whole push")]
    #[expect(
        clippy::too_many_lines,
        reason = "a record's compile, verdict and placement, end to end"
    )]
    fn push(
        &mut self,
        writer: Writer,
        counter: u64,
        (base, pin): (u64, u64),
        clock: u64,
        edits: &[v2::Edit],
        (params, diverge, empty, seed): ([u32; 4], bool, bool, Option<&Value>),
        pinned: bool,
    ) -> Answer {
        self.counts.records += 1;
        let read = if pinned { base } else { base.max(self.floor()) };
        let author = Writer::head(writer, counter);
        let compiled = (|| -> Result<(bool, Vec<v2::Edit>), sequence::Error> {
            let (mut b, index) = self.base(writer, read, counter)?;
            let params = if diverge {
                apps::diverge(params)
            } else {
                params
            };
            let value = match b.value() {
                Ok(value) => value,
                // The handler's read is refused, so it writes nothing: an empty Head.
                Err(sequence::Error::Limit(_)) => return Ok((false, Vec::new())),
                Err(error) => return Err(error),
            };
            let written =
                seed.map_or_else(|| apps::mutate(self.name, &value, params), Clone::clone);
            let placing = Placing {
                writer,
                base: read,
                pin,
                seq: FOLD + index,
                own: true,
                names: false,
            };
            let resolved = Self::compile(&mut b.clone(), &written, &placing, (writer, clock))?;
            if resolved == edits && read == base {
                return Ok((true, resolved));
            }
            Ok((
                false,
                Self::compile(&mut b, &written, &placing, (author, 0))?,
            ))
        })();
        let (merged, placed) = match compiled {
            Ok(compiled) => compiled,
            Err(error) => {
                self.counts.fail(format!("compile of {counter}: {error}"));
                (true, edits.to_vec())
            }
        };
        if read != base {
            self.counts.lifted += 1;
            self.counts.lifted_headed += u64::from(!merged);
        }
        if !merged && pinned && !self.diverging {
            self.counts.differ += 1;
            let mine = self
                .base(writer, read, counter)
                .ok()
                .and_then(|(b, _)| b.value().ok());
            self.counts.fail(format!(
                "record {counter} of {:02x?} at {base} resolved apart: device {edits:?}, \
                 deployment {placed:?} on {mine:?}",
                &writer.0[1..4]
            ));
        }
        let placed = if empty { Vec::new() } else { placed };
        let seq = self.seq + 1;
        let placing = Placing {
            writer,
            base: read,
            pin,
            seq,
            own: true,
            names: true,
        };
        let (minter, from) = if merged && !empty {
            (writer, clock)
        } else {
            (author, 0)
        };
        let ops = match self
            .head
            .place(&placed, &placing, &mut Mint::new(minter, from))
        {
            Ok(ops) => ops
                .into_iter()
                .map(|(path, placed)| v2::Op {
                    path,
                    form: placed.op,
                })
                .collect(),
            Err(error) => {
                self.counts.fail(format!("place {counter}: {error}"));
                Vec::new()
            }
        };
        let root = self.root();
        let entry = if merged && !empty {
            self.counts.merged += 1;
            Entry {
                seq,
                writer,
                counter,
                head_of: None,
                root: Some(root),
                resolved: ops,
            }
        } else {
            self.counts.heads += 1;
            self.counts.empties += u64::from(empty);
            self.heads.insert(
                seq,
                Own {
                    counter,
                    base: read,
                    clock: 0,
                    writer: author,
                    edits: Vec::new(),
                    fixes: Vec::new(),
                    resolved: placed.clone(),
                },
            );
            Entry {
                seq,
                writer: author,
                counter: 0,
                head_of: Some((writer, counter)),
                root: Some(root),
                resolved: ops,
            }
        };
        self.records.insert(
            (writer, counter),
            Folded {
                base: read,
                pin,
                seq,
                minter,
                clock: from,
                edits: placed,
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
        // Each writer's overrides held, and the floor its branch stands on: its pin, lowered to the
        // floor every override it holds was placed on (`Override::floor`).
        let mut per: HashMap<Writer, (usize, u64)> = HashMap::new();
        for (writer, floor) in self.head.frames().0 {
            let pin = self.expired.get(&writer).copied().unwrap_or(0);
            let held = per.entry(writer).or_insert((0, pin));
            held.0 += 1;
            held.1 = held.1.min(floor);
        }
        for (writer, (held, pin)) in per {
            self.counts.held_max = self.counts.held_max.max(held);
            let moves: usize = self
                .writers(writer)
                .iter()
                .flat_map(|from| self.records.range((*from, 0)..(*from, u64::MAX)))
                .filter(|(_, folded)| folded.seq > pin)
                .flat_map(|(_, folded)| &folded.edits)
                .filter(|edit| matches!(edit.form, v2::EditForm::List(v2::ListEdit::Move { .. })))
                .count();
            if held > self.room.saturating_add(moves) {
                self.counts.held_breaks += 1;
            }
        }
    }

    /// `writer`'s pin rose to `pin`: its overrides and marks at or below it expire.
    fn pin(&mut self, writer: Writer, pin: u64, counted: bool) {
        if counted {
            self.pins.insert(writer, pin);
        }
        self.expired.insert(writer, pin);
        if let Err(error) = self.head.expire(writer, pin) {
            self.counts.fail(format!("expiry: {error}"));
        }
    }

    fn reclaim(&mut self, from: Writer, to: Writer) {
        self.head.reclaim(from, to);
        let mut earlier = self.aliases.remove(&from).unwrap_or_default();
        earlier.push(from);
        self.aliases.insert(to, earlier);
        if let Some(pin) = self.pins.remove(&from) {
            self.pins.insert(to, pin);
        }
    }

    /// A snapshot served to `writer`'s replica at the head: the head with every other writer's
    /// overrides expired, written as pages, and every page its open reads.
    fn snapshot(&mut self, writer: Writer) -> Result<Snapshot, sequence::Error> {
        let mine = self.writers(writer);
        // The head is written first, so the pages a snapshot shares with it name the page
        // containers the head holds: a clone's page records which version wrote it, and a page
        // container is fixed only once written. The snapshot is the head opened again from
        // them, never a clone of it: a clone shares its pages, and where each was written, so
        // its own write would leave the head naming rows its other writers' frames left.
        self.memory.stamp(2 * self.seq);
        let tops = self
            .head
            .persist(&mut self.memory, &mut Hashes::default())?;
        let mut field = Engine::open(&self.kind, &self.memory, &tops)?;
        let (overrides, marks) = field.frames();
        let others: BTreeSet<[u8; 17]> = overrides
            .into_iter()
            .map(|(writer, _)| writer)
            .chain(marks)
            .filter(|other| !mine.contains(other))
            .map(|other| other.0)
            .collect();
        for other in others {
            field.expire(Writer(other), u64::MAX)?;
        }
        self.memory.stamp(2 * self.seq + 1);
        let tops = field.persist(&mut self.memory, &mut Hashes::default())?;
        let root = field.root(&mut Hashes::default())?;
        let reads = Reads {
            memory: &self.memory,
            keys: RefCell::new(HashSet::new()),
        };
        Engine::open(&self.kind, &reads, &tops)?;
        let mut pages = Vec::new();
        for key in reads.keys.into_inner() {
            let page = self.memory.read(&key)?;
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
        Ok((self.seq, pages, tops, root, held))
    }

    /// Drop every tombstone collection allows at the head, as an entry, then purge every dropped
    /// run the floor and its `named` watermark have passed.
    fn collect(&mut self) {
        let floor = self.floor();
        let low = self
            .bases
            .range(floor + 1..)
            .map(|(_, base)| *base)
            .min()
            .unwrap_or(u64::MAX);
        let drops = match self.head.drops(floor, low) {
            Ok(drops) => drops,
            Err(error) => {
                self.counts.fail(format!("drops: {error}"));
                return;
            }
        };
        if !drops.is_empty() {
            let seq = self.seq + 1;
            for (index, op) in (0u32..).zip(&drops) {
                if let v2::OpForm::Drop(runs) = &op.form {
                    self.counts.drops += runs.iter().map(|(_, len)| u64::from(*len)).sum::<u64>();
                }
                if let Err(error) = self.head.apply(op, Tag::new(seq, index), None) {
                    self.counts.fail(format!("drop: {error}"));
                }
            }
            let root = self.root();
            let entry = Entry {
                seq,
                writer: DEPLOYMENT,
                counter: 0,
                head_of: None,
                root: Some(root),
                resolved: drops,
            };
            let base = self.seq;
            self.commit(entry, base);
        }
        let before = self.head.tombstones();
        if let Err(error) = self.head.purge(floor) {
            self.counts.fail(format!("purge: {error}"));
        }
        self.counts.purges += before - self.head.tombstones();
        self.versions.insert(self.seq, self.head.clone());
    }
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![TableDef {
            name: TABLE.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: FIELD.to_owned(),
                kind: MergeFieldKind::Doc,
                optional: false,
                projection: None,
                shape: None,
                member: None,
            }],
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        }],
    }
}

fn writer(store: &EmbeddedStore) -> Result<Writer, StorageError> {
    Ok(Writer::replica(&value::Hex::encode(&store.replica().id()?)))
}

struct Device {
    path: String,
    store: EmbeddedStore,
    writer: Writer,
    kind: Kind,
    /// Each record's handler arguments, by the device's counter.
    params: BTreeMap<u64, [u32; 4]>,
    /// The values written whole rather than by the application, by the device's counter.
    seeds: BTreeMap<u64, Value>,
    inflight: usize,
    pinned: bool,
    /// What the device showed once each pending record's write was authored.
    shown: BTreeMap<u64, Value>,
    diverge: u64,
    empty: u64,
    /// Writes whose handler's read was refused for nesting past Convex's bound.
    refusals: u64,
}

impl Device {
    fn open(path: &str, name: &str) -> Result<Self, StorageError> {
        let mut device = Self::reopened(path, name)?;
        // `SALT` names each device's writer by its place in the run, so a run with no reclaim
        // repeats exactly, its writers ordered the same way every time.
        if let Ok(salt) = std::env::var("SALT") {
            let place = path.rsplit('/').nth(1).unwrap_or(path);
            device.writer = Writer::replica(&format!("{salt}-{place}"));
        }
        device.store.fields().bind(device.writer)?;
        let field = device.field();
        device.store.fields().hold(&field, 0, Some([1; 16]))?;
        Ok(device)
    }

    fn reopened(path: &str, name: &str) -> Result<Self, StorageError> {
        let inputs = crate::inputs::Inputs::open()?;
        let store = EmbeddedStore::open(path, "selector", "identity", inputs.entropy, inputs.now)?;
        store.setup(&schema())?;
        let writer = match store.fields().replica()?.writer {
            Some(writer) => writer,
            None => writer(&store)?,
        };
        Ok(Self {
            path: path.to_owned(),
            store,
            writer,
            kind: kind(name),
            params: BTreeMap::new(),
            seeds: BTreeMap::new(),
            inflight: 0,
            pinned: true,
            shown: BTreeMap::new(),
            diverge: 0,
            empty: 0,
            refusals: 0,
        })
    }

    fn field(&self) -> Field<'_> {
        Field::new(FieldAt::new(TABLE, ROW, FIELD), NAME, &self.kind)
    }

    fn reopen(&mut self) -> Result<(), StorageError> {
        self.store.close()?;
        let inputs = crate::inputs::Inputs::open()?;
        self.store = EmbeddedStore::open(
            &self.path,
            "selector",
            "identity",
            inputs.entropy,
            inputs.now,
        )?;
        self.store.setup(&schema())?;
        Ok(())
    }

    /// What the field renders, or `REFUSED` where its render crosses Convex's nesting bound.
    fn value(&self) -> Result<Value, StorageError> {
        match self.store.fields().read(&self.field()) {
            Err(StorageError::Inadmissible(..)) => Ok(refused()),
            read => read,
        }
    }

    fn seq(&self) -> Result<u64, StorageError> {
        self.store.fields().seq(&self.field())
    }

    fn pending(&self) -> Result<Vec<u64>, StorageError> {
        self.store.fields().pending(&self.field())
    }

    /// The handler's write on the overlay, authored as the replica's next record.
    fn write(&mut self, name: &str, params: [u32; 4]) -> Result<bool, StorageError> {
        let shown = self.value()?;
        if shown == refused() {
            self.refusals += 1;
            return Ok(false);
        }
        let written = apps::mutate(name, &shown, params);
        if written == shown {
            return Ok(false);
        }
        let counter = self.store.fields().replica()?.next;
        let field = self.field();
        self.store
            .fields()
            .author(counter, &format!("m:{counter}"), &[(field, written)])?;
        self.params.insert(counter, params);

        let shown = self.value()?;
        self.shown.insert(counter, shown);
        Ok(true)
    }

    /// `value` written whole, as the deployment's run of the record writes it too.
    fn seed(&mut self, value: Value) -> Result<(), StorageError> {
        let counter = self.store.fields().replica()?.next;
        let field = self.field();
        self.store
            .fields()
            .author(counter, &format!("m:{counter}"), &[(field, value.clone())])?;
        self.seeds.insert(counter, value);
        Ok(())
    }

    fn images(&mut self) -> Result<(u64, Option<String>), StorageError> {
        let mut checked = 0;
        let mut differs = None;
        let mut gone = Vec::new();
        let counters: Vec<u64> = self.shown.keys().copied().collect();
        let images = self.store.fields().images(&self.field(), &counters)?;
        for ((counter, shown), image) in self.shown.iter().zip(images) {
            match image {
                // An image nested past what a value holds is kept in memory alone (it is no row
                // a revision can hold), so a reopen or a reclaim renders it again.
                Some(_) if shown.nesting() > value::Limits::VALUE_NESTING => {}
                Some(image) => {
                    checked += 1;
                    if image != *shown && differs.is_none() {
                        differs = Some(format!(
                            "record {counter}'s after-image {image:?}, shown {shown:?}"
                        ));
                    }
                }
                None => gone.push(*counter),
            }
        }
        for counter in gone {
            self.shown.remove(&counter);
        }
        Ok((checked, differs))
    }

    fn pin(&self) -> Result<u64, StorageError> {
        let seq = self.seq()?;
        Ok(self
            .store
            .fields()
            .records()?
            .iter()
            .filter_map(|held| held.floors.first().copied())
            .min()
            .unwrap_or(seq))
    }

    fn push(&mut self, deployment: &mut Deployment, room: usize) -> Result<usize, StorageError> {
        let replica = self.store.fields().replica()?;
        let batch: Vec<_> = self
            .store
            .fields()
            .batch(room)?
            .into_iter()
            .filter(|held| !held.answered)
            .collect();
        let floors: BTreeMap<u64, u64> = batch
            .iter()
            .filter_map(|held| Some((held.record.counter, *held.floors.first()?)))
            .collect();
        let mut sent = 0;
        for held in batch.into_iter().take(room) {
            let record = held.record;
            self.store.fields().send(&[&record])?;
            let Some(write) = record.fields.first() else {
                self.store.fields().settle(&Answer::Merge {
                    counter: record.counter,
                })?;
                continue;
            };
            let params = self
                .params
                .get(&record.counter)
                .copied()
                .unwrap_or_default();
            let diverge = self.diverge > 0 && record.counter % self.diverge == 0;
            let empty = self.empty > 0 && record.counter % self.empty == 0;
            let answer = deployment.push(
                self.writer,
                record.counter - replica.base,
                (
                    write.base,
                    floors.get(&record.counter).copied().unwrap_or(write.base),
                ),
                record.clock,
                match &write.edits {
                    Edits::Resolved(edits) => edits,
                    Edits::Positional { .. } => &[],
                },
                (params, diverge, empty, self.seeds.get(&record.counter)),
                self.pinned,
            );
            let local = match answer {
                Answer::Merge { .. } => Answer::Merge {
                    counter: record.counter,
                },
                _ => Answer::Head {
                    counter: record.counter,
                },
            };
            self.store.fields().settle(&local)?;
            sent += 1;
        }
        self.inflight += sent;
        let pin = self.pin()?;
        deployment.pin(self.writer, pin, self.pinned);
        Ok(sent)
    }

    fn feed(&mut self, deployment: &mut Deployment, page: usize) -> Result<Fed, StorageError> {
        let seq = usize::try_from(self.seq()?).unwrap_or(usize::MAX);
        let end = (seq + page).min(deployment.log.len());
        if seq >= end {
            return Ok(Fed::Applied {
                seq: seq as u64,
                own: Vec::new(),
                archived: storage::AuthoritativeApplyResult::default(),
                moved: false,
            });
        }
        let entries = &deployment.log[seq..end];
        let heads: BTreeMap<u64, Own> = entries
            .iter()
            .filter_map(|entry| {
                deployment
                    .heads
                    .get(&entry.seq)
                    .map(|own| (entry.seq, own.clone()))
            })
            .collect();
        let fed = self.store.fields().answer(&self.field(), entries, &heads)?;
        if let Fed::Applied { own, .. } = &fed {
            self.inflight = self.inflight.saturating_sub(own.len());
            let pin = self.pin()?;
            deployment.pin(self.writer, pin, self.pinned);
        }
        Ok(fed)
    }

    /// The deployment's snapshot, in two answer pages: whether it installed.
    fn snapshot(
        &mut self,
        deployment: &mut Deployment,
        answer: &[u8],
    ) -> Result<bool, StorageError> {
        let (seq, pages, tops, root, held) = match deployment.snapshot(self.writer) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                deployment.counts.fail(format!("snapshot: {error}"));
                return Ok(false);
            }
        };
        let half = pages.len() / 2;
        let field = self.field();
        let first = self
            .store
            .fields()
            .stage(&field, answer, seq, &pages[..half], None, &[])?;
        if first.is_err() {
            return Ok(false);
        }
        let staged = self.store.fields().stage(
            &field,
            answer,
            seq,
            &pages[half..],
            Some((root, &tops)),
            &held,
        )?;
        match staged {
            Ok(Some(placed)) => {
                self.inflight = self.inflight.saturating_sub(placed.len());
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(what) => {
                deployment
                    .counts
                    .fail(format!("a snapshot did not install: {what}"));
                Ok(false)
            }
        }
    }

    fn reclaim(&mut self, deployment: &mut Deployment) -> Result<(), StorageError> {
        let from = self.writer;
        let replica = self.store.replica().rotate()?;
        self.writer = Writer::replica(&value::Hex::encode(&replica));
        deployment.reclaim(from, self.writer);
        Ok(())
    }

    fn answered(&self) -> Result<bool, StorageError> {
        Ok(self
            .store
            .fields()
            .records()?
            .iter()
            .any(|held| held.answered))
    }
}

#[derive(Default)]
struct Run {
    mismatches: u64,
    waits: u64,
    events: [(u64, u64); 3],
    images: (u64, u64),
    /// The after-image checks' nanoseconds and heap blocks.
    cost: (u128, u64),
    tombstones: [[u64; 2]; 2],
    converged: bool,
    first: Option<String>,
}

impl Run {
    fn fail(&mut self, what: String) {
        self.mismatches += 1;
        self.first.get_or_insert(what);
    }
}

fn catch_up(
    device: &mut Device,
    deployment: &mut Deployment,
    run: &mut Run,
    page: usize,
) -> Result<(), StorageError> {
    for _ in 0..10_000 {
        if device.seq()? >= deployment.seq {
            return Ok(());
        }
        match device.feed(deployment, page)? {
            Fed::Applied { .. } => {}
            Fed::Wait(counter) => {
                run.waits += 1;
                run.first
                    .get_or_insert_with(|| format!("a feed waits on {counter}"));
                return Ok(());
            }
            fed @ (Fed::Gap { .. } | Fed::Mismatch(_)) => {
                run.fail(format!("{fed:?}"));
                device.snapshot(deployment, b"repair")?;
            }
        }
    }
    Ok(())
}

fn drain(
    devices: &mut [Device],
    deployment: &mut Deployment,
    run: &mut Run,
) -> Result<(), StorageError> {
    for _ in 0..8 {
        for device in devices.iter_mut() {
            device.push(deployment, usize::MAX)?;
        }
        for device in devices.iter_mut() {
            catch_up(device, deployment, run, 64)?;
        }
    }
    let head = match deployment.head.value() {
        Err(sequence::Error::Limit(_)) => refused(),
        rendered => rendered.unwrap_or(Value::Null),
    };
    run.converged = true;
    for device in devices.iter() {
        let shown = device.value()?;
        let pending = device.pending()?;
        if shown != head || !pending.is_empty() {
            run.converged = false;
            run.first.get_or_insert_with(|| {
                format!(
                    "a device parted: {shown:?} against {head:?}, {} pending",
                    pending.len()
                )
            });
        }
    }
    Ok(())
}

fn every(name: &str) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|every| every.parse().ok())
        .unwrap_or(0)
}

/// A value with every `_id` it renders left out: a reclaim renames the ids its pending records
/// minted.
fn idless(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(idless).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter(|(key, _)| *key != "_id")
                .map(|(key, held)| (key, idless(held)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// A read refused for crossing Convex's nesting bound, on either side.
fn refused() -> Value {
    Value::String("refused: nested past the bound".to_owned())
}

const EVENTS: [&str; 3] = ["snapshot", "reopen", "reclaim"];

/// One device's event: whether it fired.
fn event(
    kind: usize,
    device: &mut Device,
    deployment: &mut Deployment,
    run: &mut Run,
    step: usize,
) -> Result<bool, StorageError> {
    match kind {
        0 => device.snapshot(deployment, format!("e{step}").as_bytes()),
        1 => {
            let before = device.value()?;
            device.reopen()?;
            if device.value()? != before {
                run.fail(format!("a reopen at {step} changed the overlay"));
            }
            Ok(true)
        }
        _ => {
            catch_up(device, deployment, run, 64)?;
            if device.answered()? {
                return Ok(false);
            }
            let before = idless(&device.value()?);
            device.reclaim(deployment)?;
            if idless(&device.value()?) != before {
                run.fail(format!(
                    "a reclaim at {step} changed the overlay: {before:?} became {:?}",
                    device.value().ok()
                ));
            }
            Ok(true)
        }
    }
}

#[expect(clippy::too_many_lines, reason = "the driver's steps and its report")]
fn frame(
    dir: &Path,
    name: &'static str,
    k: usize,
    ops: usize,
    seed: u64,
    events: bool,
) -> Result<bool, StorageError> {
    let mut random = Random(seed);
    let mut deployment =
        Deployment::new(name).map_err(|error| StorageError::Invariant(error.to_string()))?;
    let mut devices = (0..3)
        .map(|at| Device::open(&fresh(dir, &format!("{name}-{k}-{seed}-{at}")), name))
        .collect::<Result<Vec<_>, _>>()?;
    let (diverge, empty) = (every("DIVERGE"), every("EMPTY"));
    for device in &mut devices {
        device.diverge = diverge;
        device.empty = empty;
    }
    deployment.room = 2 * k + 10;
    let unpinned = every("UNPINNED") > 0;
    if let Some(device) = devices.last_mut() {
        device.pinned = !unpinned;
    }
    deployment.diverging = diverge > 0 || empty > 0;
    let mut run = Run::default();
    for step in 0..ops {
        for device in &mut devices {
            let start = std::time::Instant::now();
            let (usage, checked) = super::HEAP.measure(|| device.images());
            let (checked, differs) = checked?;
            run.cost.0 += start.elapsed().as_nanos();
            run.cost.1 += usage.blocks;
            run.images.0 += checked;
            if let Some(differs) = differs {
                run.images.1 += 1;
                run.first.get_or_insert(differs);
            }
        }
        let at = random.below(devices.len());
        let device = &mut devices[at];
        match random.below(100) {
            0..60 => {
                if device.store.fields().records()?.len() < k {
                    let params = params(&mut random);
                    device.write(name, params)?;
                }
            }
            60..75 => {
                let room = k.saturating_sub(device.inflight);
                device.push(&mut deployment, room)?;
            }
            75..97 => {
                let page = 1 + random.below(8);
                match device.feed(&mut deployment, page)? {
                    Fed::Applied { .. } => {}
                    Fed::Wait(_) => run.waits += 1,
                    fed @ (Fed::Gap { .. } | Fed::Mismatch(_)) => {
                        run.fail(format!("{fed:?}"));
                        device.snapshot(&mut deployment, format!("s{step}").as_bytes())?;
                    }
                }
            }
            _ if events => {
                let kind = random.below(EVENTS.len());
                if std::env::var("ONLY").is_ok_and(|only| only != EVENTS[kind]) {
                    continue;
                }
                let risk = deployment
                    .head
                    .frames()
                    .0
                    .iter()
                    .any(|(writer, _)| *writer == device.writer);
                if event(kind, device, &mut deployment, &mut run, step)? {
                    run.events[kind].0 += 1;
                    run.events[kind].1 += u64::from(risk);
                }
            }
            _ => {}
        }
        if step % 40 == 39 {
            deployment.collect();
        }
        if step % 100 == 99 {
            let half = usize::from(step >= ops / 2);
            for device in &devices {
                let held = device.store.fields().tombstones(&device.field())?;
                run.tombstones[half][0] = run.tombstones[half][0].max(held);
            }
            run.tombstones[half][1] = run.tombstones[half][1].max(deployment.head.tombstones());
        }
    }
    drain(&mut devices, &mut deployment, &mut run)?;
    for _ in 0..2 {
        deployment.collect();
        drain(&mut devices, &mut deployment, &mut run)?;
    }
    let counts = &deployment.counts;
    let green = counts.errors == 0
        && run.mismatches == 0
        && run.images.1 == 0
        && run.converged
        && counts.held_breaks == 0;
    println!(
        "{name:<8} k={k:<2} seed={seed} events={events:<5} unpinned={unpinned}: records={} \
         merged={} heads={} (empty {}) differ={} errors={} mismatches={} waits={} drops={} \
         purges={} lifted={}/{} (headed) held-max={} (over 2k+10 and the moves in flight: {}) \
         converged={} refused={} images={}/{} ({} µs, {} blocks an image) \
         snapshot={}/{} reopen={}/{} reclaim={}/{} (events/at risk) tombstones device {}/{} \
         deployment {}/{}{}",
        counts.records,
        counts.merged,
        counts.heads,
        counts.empties,
        counts.differ,
        counts.errors,
        run.mismatches,
        run.waits,
        counts.drops,
        counts.purges,
        counts.lifted,
        counts.lifted_headed,
        counts.held_max,
        counts.held_breaks,
        run.converged,
        devices.iter().map(|device| device.refusals).sum::<u64>(),
        run.images.0,
        run.images.1,
        run.cost.0 / 1000 / u128::from(run.images.0.max(1)),
        run.cost.1 / run.images.0.max(1),
        run.events[0].0,
        run.events[0].1,
        run.events[1].0,
        run.events[1].1,
        run.events[2].0,
        run.events[2].1,
        run.tombstones[0][0],
        run.tombstones[1][0],
        run.tombstones[0][1],
        run.tombstones[1][1],
        counts
            .first
            .as_ref()
            .or(run.first.as_ref())
            .map_or_else(String::new, |first| format!(" first: {first}")),
    );
    Ok(green)
}

/// G1, G2 and G6 over every kind (or `KIND`), at k = 1, 8 and 64 (or `KS`).
pub(crate) fn kinds(dir: &Path) -> Result<(), StorageError> {
    let ops = usize::try_from(every("OPS"))
        .ok()
        .filter(|ops| *ops > 0)
        .unwrap_or(1500);
    let ks: Vec<usize> = std::env::var("KS").ok().map_or_else(
        || vec![1, 8, 64],
        |ks| ks.split(',').filter_map(|k| k.parse().ok()).collect(),
    );
    let only = std::env::var("KIND").ok();
    let mut red = 0;
    for name in KINDS {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        for &k in &ks {
            for seed in [3u64, 11] {
                if every("SEED") > 0 && every("SEED") != seed {
                    continue;
                }
                red += u32::from(!frame(dir, name, k, ops, seed, false)?);
                red += u32::from(!frame(dir, name, k, ops, seed, true)?);
            }
        }
    }
    println!("kinds: {red} red runs");
    Ok(())
}

struct Cuts {
    path: String,
    images: u64,
    inconsistent: u64,
    first: Option<String>,
}

impl Cuts {
    /// A crash image of the device's store now, opened: its field reads as the device's does.
    fn cut(&mut self, device: &Device, name: &str, what: &str) -> Result<(), StorageError> {
        image(&device.path, &self.path).map_err(StorageError::Owner)?;
        self.images += 1;
        let expected = (device.value()?, device.seq()?, device.pending()?);
        let opened = (|| -> Result<(Value, u64, Vec<u64>), StorageError> {
            let store = Device::reopened(&self.path, name)?;
            let read = (store.value()?, store.seq()?, store.pending()?);
            store.store.close()?;
            Ok(read)
        })();
        match opened {
            Ok(read) if read == expected => {}
            Ok(read) => {
                self.inconsistent += 1;
                self.first.get_or_insert_with(|| {
                    format!(
                        "after {what}: {:?} seq {} pending {:?} against {:?} seq {} pending {:?}",
                        read.0, read.1, read.2, expected.0, expected.1, expected.2
                    )
                });
            }
            Err(error) => {
                self.inconsistent += 1;
                self.first
                    .get_or_insert_with(|| format!("after {what}: {error}"));
            }
        }
        Ok(())
    }
}

#[expect(clippy::too_many_lines, reason = "the driver's steps and its report")]
fn crash(dir: &Path, name: &'static str, seed: u64) -> Result<bool, StorageError> {
    let mut random = Random(seed);
    let mut deployment =
        Deployment::new(name).map_err(|error| StorageError::Invariant(error.to_string()))?;
    let mut device = Device::open(&fresh(dir, &format!("crash-{name}-{seed}-d")), name)?;
    let mut other = Device::open(&fresh(dir, &format!("crash-{name}-{seed}-o")), name)?;
    let mut cuts = Cuts {
        path: fresh(dir, &format!("crash-{name}-{seed}-image")),
        images: 0,
        inconsistent: 0,
        first: None,
    };
    let mut run = Run::default();
    let mut kinds = [0u64; 6];
    for step in 0..240 {
        let params = self::params(&mut random);
        other.write(name, params)?;
        other.push(&mut deployment, usize::MAX)?;
        catch_up(&mut other, &mut deployment, &mut run, 64)?;
        match random.below(10) {
            0..4 => {
                let params = self::params(&mut random);
                if device.write(name, params)? {
                    kinds[0] += 1;
                    cuts.cut(&device, name, "an edit")?;
                }
            }
            4..6 => {
                if device.push(&mut deployment, 4)? > 0 {
                    kinds[1] += 1;
                    cuts.cut(&device, name, "a push's answers")?;
                }
            }
            6..9 => {
                if device.seq()? < deployment.seq {
                    if let Fed::Applied { .. } =
                        device.feed(&mut deployment, 1 + random.below(6))?
                    {
                        kinds[2] += 1;
                        cuts.cut(&device, name, "a feed page")?;
                    } else {
                        run.mismatches += 1;
                    }
                }
            }
            _ if step % 2 == 0 => {
                let Ok((seq, pages, tops, root, held)) = deployment.snapshot(device.writer) else {
                    run.mismatches += 1;
                    continue;
                };
                let half = pages.len() / 2;
                let answer = format!("c{step}");
                let field = device.field();
                let first = device.store.fields().stage(
                    &field,
                    answer.as_bytes(),
                    seq,
                    &pages[..half],
                    None,
                    &[],
                )?;
                run.mismatches += u64::from(first.is_err());
                cuts.cut(&device, name, "a snapshot page")?;
                let field = device.field();
                let last = device.store.fields().stage(
                    &field,
                    answer.as_bytes(),
                    seq,
                    &pages[half..],
                    Some((root, &tops)),
                    &held,
                )?;
                run.mismatches += u64::from(last.is_err());
                kinds[3] += 1;
                cuts.cut(&device, name, "a snapshot's swap")?;
            }
            _ => {
                catch_up(&mut device, &mut deployment, &mut run, 64)?;
                if !device.answered()? {
                    device.reclaim(&mut deployment)?;
                    kinds[4] += 1;
                    cuts.cut(&device, name, "a reclaim")?;
                }
            }
        }
        if step % 30 == 29 {
            deployment.collect();
            kinds[5] += 1;
        }
    }
    println!(
        "crash {name:<8} seed={seed}: images={} inconsistent={} (edits {}, pushes {}, feed pages \
         {}, snapshots {}, reclaims {}, collections {}; drops {}, purges {}) mismatches={} \
         errors={}{}",
        cuts.images,
        cuts.inconsistent,
        kinds[0],
        kinds[1],
        kinds[2],
        kinds[3],
        kinds[4],
        kinds[5],
        deployment.counts.drops,
        deployment.counts.purges,
        run.mismatches,
        deployment.counts.errors,
        cuts.first
            .as_ref()
            .or(deployment.counts.first.as_ref())
            .map_or_else(String::new, |first| format!(" first: {first}")),
    );
    Ok(cuts.inconsistent == 0 && run.mismatches == 0 && deployment.counts.errors == 0)
}

/// G10 over every kind (or `KIND`).
pub(crate) fn crashes(dir: &Path) -> Result<(), StorageError> {
    let only = std::env::var("KIND").ok();
    let mut red = 0;
    for name in KINDS {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        for seed in [2u64, 4] {
            red += u32::from(!crash(dir, name, seed)?);
        }
    }
    println!("kinds-crash: {red} red runs");
    Ok(())
}

/// One kind's writes on a field grown by `grow` writes, with `keep` records pending at each: the
/// store's write alone is measured, each write's value computed before it.
fn cost(dir: &Path, name: &'static str, grow: usize, keep: usize) -> Result<(), StorageError> {
    let mut random = Random(17);
    let mut deployment =
        Deployment::new(name).map_err(|error| StorageError::Invariant(error.to_string()))?;
    let mut device = Device::open(&fresh(dir, &format!("cost-{name}-{keep}")), name)?;
    let mut run = Run::default();
    for from in (0..every("SEED")).step_by(100) {
        let Some(value) = grown(name, &device.value()?, from) else {
            break;
        };
        device.seed(value)?;
        device.push(&mut deployment, usize::MAX)?;
        catch_up(&mut device, &mut deployment, &mut run, 64)?;
    }
    for _ in 0..grow {
        device.write(name, params(&mut random))?;
        device.push(&mut deployment, usize::MAX)?;
        catch_up(&mut device, &mut deployment, &mut run, 64)?;
    }
    if std::env::var("SIZE").is_ok() {
        eprintln!("{name} grown {grow}: {} bytes", device.value()?.size());
    }
    let (mut blocks, mut bytes, mut writes) = (0, 0, 0u64);
    for at in 0..400 + keep {
        let shown = device.value()?;
        let written = apps::mutate(name, &shown, params(&mut random));
        if written == shown || shown == refused() {
            continue;
        }
        let counter = device.store.fields().replica()?.next;
        let field = device.field();
        let (usage, wrote) = super::HEAP.measure(|| {
            device
                .store
                .fields()
                .author(counter, "m", &[(field, written)])
        });
        wrote?;
        if at >= keep {
            blocks += usage.blocks;
            bytes += usage.allocated;
            writes += 1;
        }
        while device.store.fields().records()?.len() > keep {
            device.push(&mut deployment, 1)?;
            catch_up(&mut device, &mut deployment, &mut run, 64)?;
        }
    }
    let writes = writes.max(1);
    println!(
        "cost {name:<8} grown {grow} pending={keep}: {} blocks, {} bytes a write",
        blocks / writes,
        bytes / writes
    );
    Ok(())
}

/// `current` with a hundred items more, numbered from `from`: a list's items, a tree's roots
/// each with nine children, a document's blocks each holding a sentence. None for another kind.
fn grown(name: &str, current: &Value, from: u64) -> Option<Value> {
    let float = |at: u64| Value::Float64(f64::from(u32::try_from(at % 100).unwrap_or(0)));
    let object = |fields: Vec<(&str, Value)>| Value::Object(fields.into_iter().collect());
    let rich = |text: String| {
        object(vec![
            ("marks", Value::Array(Vec::new())),
            ("text", Value::String(text)),
        ])
    };
    let items = |value: &Value| match value {
        Value::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let fresh: Vec<Value> = match name {
        "list" => (from..from + 100)
            .map(|at| object(vec![("n", Value::Float64(0.0)), ("v", float(at))]))
            .collect(),
        "tree" => (from..from + 100)
            .step_by(10)
            .map(|root| {
                let children = (root + 1..root + 10)
                    .map(|at| {
                        object(vec![
                            ("children", Value::Array(Vec::new())),
                            ("v", float(at)),
                        ])
                    })
                    .collect();
                object(vec![
                    ("children", Value::Array(children)),
                    ("v", float(root)),
                ])
            })
            .collect(),
        "doc" => (from..from + 100)
            .map(|at| {
                object(vec![
                    ("children", Value::Array(Vec::new())),
                    ("content", rich(format!("block {at} holds a sentence"))),
                    ("type", Value::String("p".to_owned())),
                ])
            })
            .collect(),
        _ => return None,
    };
    Some(if name == "doc" {
        let mut out = current.clone();
        if let Value::Object(fields) = &mut out {
            let mut blocks = fields.get("blocks").map_or_else(Vec::new, items);
            blocks.extend(fresh);
            fields.insert("blocks", Value::Array(blocks));
        }
        out
    } else {
        let mut all = items(current);
        all.extend(fresh);
        Value::Array(all)
    })
}

/// A write's heap in the store, for every kind (or `KIND`) at 0, 1 and 8 records pending.
pub(crate) fn costs(dir: &Path) -> Result<(), StorageError> {
    let only = std::env::var("KIND").ok();
    for name in KINDS {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        let grows: Vec<usize> = std::env::var("GROW").ok().map_or_else(
            || vec![1500],
            |grows| {
                grows
                    .split(',')
                    .filter_map(|grow| grow.parse().ok())
                    .collect()
            },
        );
        for grow in grows {
            for keep in [0, 1, 8] {
                cost(dir, name, grow, keep)?;
            }
        }
    }
    Ok(())
}

/// A fresh store holding `name`'s field seeded to `items` items, pushed and caught up.
fn grown_to(
    dir: &Path,
    label: &str,
    name: &'static str,
    items: u64,
) -> Result<(Deployment, Device), StorageError> {
    let mut deployment =
        Deployment::new(name).map_err(|error| StorageError::Invariant(error.to_string()))?;
    let mut device = Device::open(&fresh(dir, label), name)?;
    let mut run = Run::default();
    for from in (0..items).step_by(100) {
        let Some(value) = grown(name, &device.value()?, from) else {
            break;
        };
        device.seed(value)?;
        device.push(&mut deployment, usize::MAX)?;
        catch_up(&mut device, &mut deployment, &mut run, 64)?;
    }
    Ok((deployment, device))
}

/// `device`'s store closed and opened again, its writer bound.
fn reopened_from(device: Device, name: &str) -> Result<Device, StorageError> {
    let path = device.path.clone();
    device.store.close()?;
    drop(device);
    let device = Device::reopened(&path, name)?;
    device.store.fields().bind(device.writer)?;
    Ok(device)
}

/// A store's pages as a device reads them: decoded from their bytes, so a field opened from them
/// holds its own copy of every leaf, as one opened from the device's store does.
struct Decoded<'a>(&'a Memory);

impl Nodes for Decoded<'_> {
    fn read(&self, key: &v2::Key) -> Result<Arc<v2::Page>, sequence::Error> {
        let page = self.0.read(key)?;
        let bytes = page.encode();
        Ok(Arc::new(match &*page {
            v2::Page::Order(_) => v2::Page::Order(v2::OrderPage::decode(&bytes)?),
            v2::Page::View(_) => v2::Page::View(v2::ViewPage::decode(&bytes)?),
        }))
    }

    fn write(&mut self, _: v2::Page) -> Result<v2::Key, sequence::Error> {
        Err(sequence::Error::mismatch("a read-only store"))
    }

    fn retire(&mut self, _: &v2::Key) -> Result<(), sequence::Error> {
        Err(sequence::Error::mismatch("a read-only store"))
    }
}

/// `memory` for a list, a tree or a document: resident after open, after 100 writes pushed and
/// caught up, and at 8 and 64 pending; open time and peak; a feed entry's apply; and the peak of
/// a snapshot's install on a store that holds the field empty.
#[expect(
    clippy::too_many_lines,
    reason = "one row's measures in order, then its report"
)]
pub(crate) fn memory(dir: &Path) -> Result<(), StorageError> {
    use super::memory::{held, mib};
    let live = || super::HEAP.process().live;
    for (name, items) in [
        ("list", 1_000),
        ("list", 8_000),
        ("tree", 1_000),
        ("doc", 1_000),
    ] {
        let label = format!("memory-{name}-{items}");
        let (_, device) = grown_to(dir, &format!("{label}-open"), name, items)?;
        let before = live();
        super::HEAP.peak_reset();
        let start = std::time::Instant::now();
        let device = reopened_from(device, name)?;
        device.value()?;
        let open = start.elapsed();
        let peak = i64::try_from(super::HEAP.process().peak).unwrap_or(i64::MAX) - before;
        let charged = device.store.fields().charged(&device.field()).unwrap_or(0);
        let opened = held(device.store);

        let (mut deployment, device) = grown_to(dir, &format!("{label}-typed"), name, items)?;
        let mut device = reopened_from(device, name)?;
        let mut random = Random(23);
        let mut run = Run::default();
        let (mut entries, mut nanos, mut blocks, mut bytes) = (0u64, 0u128, 0, 0);
        for _ in 0..100 {
            device.write(name, params(&mut random))?;
            device.push(&mut deployment, usize::MAX)?;
            let seq = device.seq()?;
            let start = std::time::Instant::now();
            let (usage, fed) = super::HEAP.measure(|| device.feed(&mut deployment, 64));
            nanos += start.elapsed().as_nanos();
            blocks += usage.blocks;
            bytes += usage.allocated;
            if let Fed::Applied { seq: now, .. } = fed? {
                entries += now - seq;
            }
            catch_up(&mut device, &mut deployment, &mut run, 64)?;
        }
        let path = device.path.clone();
        let typed = held(device.store);
        let (again, again_peak) = super::memory::reopen_cost(&mut || {
            let device = Device::reopened(&path, name)?;
            device.store.fields().bind(device.writer)?;
            device.value()?;
            Ok(device.store)
        })?;

        let mut pending = Vec::new();
        for keep in [8, 64] {
            let (_, device) = grown_to(dir, &format!("{label}-pending-{keep}"), name, items)?;
            let mut device = reopened_from(device, name)?;
            let mut random = Random(29);
            for _ in 0..keep {
                device.write(name, params(&mut random))?;
            }
            pending.push(held(device.store));
        }

        let (mut deployment, device) = grown_to(dir, &format!("{label}-snapshot"), name, items)?;
        drop(device);
        let fresh_device = Device::open(&fresh(dir, &format!("{label}-snapshot-fresh")), name)?;
        let (seq, pages, tops, root, held_records) = deployment
            .snapshot(fresh_device.writer)
            .map_err(|error| StorageError::Invariant(error.to_string()))?;
        let field = fresh_device.field();
        let decoded = Decoded(&deployment.memory);
        let (engine, opened_field) =
            super::HEAP.measure(|| Engine::open(&deployment.kind, &decoded, &tops));
        let opened_field =
            opened_field.map_err(|error| StorageError::Invariant(error.to_string()))?;
        let (rendered, value) = super::HEAP.measure(|| opened_field.value());
        let value_bytes = value.map_or(0, |value| value.size());
        println!(
            "  {name} items={items}: a v2 Field opened holds {:.2} MiB ({:.2} MiB counted) in {} \
             blocks; its value renders {} bytes ({:.2} MiB allocated)",
            mib(engine.live),
            mib(size_of::<Engine>() + opened_field.heap()),
            engine.blocks,
            value_bytes,
            mib(i64::try_from(rendered.allocated).unwrap_or(0)),
        );
        drop(opened_field);
        let before = live();
        super::HEAP.peak_reset();
        let start = std::time::Instant::now();
        let half = pages.len() / 2;
        let fields = fresh_device.store.fields();
        let first = fields.stage(&field, b"memory", seq, &pages[..half], None, &[])?;
        let staged = fields.stage(
            &field,
            b"memory",
            seq,
            &pages[half..],
            Some((root, &tops)),
            &held_records,
        )?;
        let install = start.elapsed();
        let install_peak = i64::try_from(super::HEAP.process().peak).unwrap_or(i64::MAX) - before;

        let entries = entries.max(1);
        println!(
            "{name} items={items}: resident {:.2} MiB open (charged {:.2} MiB), {:.2} MiB after 100 \
             writes, {:.2} / {:.2} MiB at 8 / 64 pending; open {:.1} ms, peak {:.2} MiB; open after the writes \
             {:.1} ms, peak {:.2} MiB; feed {} µs, {} blocks, {} bytes an entry; snapshot {} \
             pages, install {:.1} ms, peak {:.2} MiB ({})",
            mib(opened),
            mib(charged),
            mib(typed),
            mib(pending[0]),
            mib(pending[1]),
            open.as_secs_f64() * 1e3,
            mib(peak),
            again.as_secs_f64() * 1e3,
            mib(again_peak),
            nanos / u128::from(entries) / 1000,
            blocks / entries,
            bytes / entries,
            pages.len(),
            install.as_secs_f64() * 1e3,
            mib(install_peak),
            if first.is_ok() && matches!(staged, Ok(Some(_))) {
                "installed"
            } else {
                "refused"
            },
        );
    }
    Ok(())
}
