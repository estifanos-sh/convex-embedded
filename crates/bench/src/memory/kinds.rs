//! The resident and peak memory rows for every kind but a text: real stores driven through the
//! field store's receivers against an in-process deployment holding the field as the v2 engine's
//! `Field`. A record's handler is the kinds harness's application (`merge::apps::mutate`), run by
//! the device on its overlay and by the deployment on `B`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use sequence::v2::{self, Field as Engine, Hashes, Memory, Mint, Nodes, Placing, FOLD};
use sequence::{Answer, Diff, Edits, Entry, Kind, Own, Writer};
use storage::{EmbeddedStore, Fed, Field, FieldAt, MergeFieldDef, MergeFieldKind, StoreSchema};
use storage::{StorageError, TableDef, TablePlacement, Value};

use crate::fixture::{fresh, Random, Run};
use crate::merge::apps;
use crate::merge::kinds::named;
use crate::HEAP;

const TABLE: &str = "notes";
const ROW: &str = "notes|row";
const FIELD: &str = "data";
const NAME: &[u8] = b"notes-row-data";
/// The schema `name` names, as the kinds harness declares it.
fn kind(name: &str) -> Kind {
    named(name).unwrap_or(Kind::Cell)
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
                refused: None,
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
                refused: None,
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
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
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
        })],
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
        let inputs = crate::fixture::inputs::Inputs::open(path)?;
        let store = EmbeddedStore::open(path, "selector", "identity", inputs.entropy, inputs.now)?;
        store.migration().prepare(&schema())?;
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
            .batch(0, room)?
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
                reprinted: Vec::new(),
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
        let fed = self
            .store
            .fields()
            .answer(&self.field(), entries, &heads, None, None, None)?;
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
        let first = self.store.fields().stage(
            &field,
            answer,
            seq,
            &pages[..half],
            None,
            &[],
            None,
            None,
        )?;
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
            None,
            None,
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

/// A read refused for crossing Convex's nesting bound, on either side.
fn refused() -> Value {
    Value::String("refused: nested past the bound".to_owned())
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
        "ids" => (from..from + 100)
            .map(|at| Value::String(format!("item {at:08} of the list, held as a plain value")))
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
    use super::{held, mib};
    let live = || HEAP.process().live;
    for (name, items) in [
        ("list", 1_000),
        ("list", 8_000),
        ("tree", 1_000),
        ("doc", 1_000),
        ("ids", 8_000),
    ] {
        let label = format!("memory-{name}-{items}");
        let (_, device) = grown_to(dir, &format!("{label}-open"), name, items)?;
        let before = live();
        HEAP.peak_reset();
        let start = std::time::Instant::now();
        let device = reopened_from(device, name)?;
        device.value()?;
        let open = start.elapsed();
        let peak = i64::try_from(HEAP.process().peak).unwrap_or(i64::MAX) - before;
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
            let (usage, fed) = HEAP.measure(|| device.feed(&mut deployment, 64));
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
        let (again, again_peak) = super::reopen_cost(&mut || {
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
            HEAP.measure(|| Engine::open(&deployment.kind, &decoded, &tops));
        let opened_field =
            opened_field.map_err(|error| StorageError::Invariant(error.to_string()))?;
        let (rendered, value) = HEAP.measure(|| opened_field.value());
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
        HEAP.peak_reset();
        let start = std::time::Instant::now();
        let half = pages.len() / 2;
        let fields = fresh_device.store.fields();
        let first = fields.stage(
            &field,
            b"memory",
            seq,
            &pages[..half],
            None,
            &[],
            None,
            None,
        )?;
        let staged = fields.stage(
            &field,
            b"memory",
            seq,
            &pages[half..],
            Some((root, &tops)),
            &held_records,
            None,
            None,
        )?;
        let install = start.elapsed();
        let install_peak = i64::try_from(HEAP.process().peak).unwrap_or(i64::MAX) - before;

        let entries = entries.max(1);
        println!(
            "{name} items={items}: resident {:.2} MiB open, {:.2} MiB after 100 \
             writes, {:.2} / {:.2} MiB at 8 / 64 pending; open {:.1} ms, peak {:.2} MiB; open after the writes \
             {:.1} ms, peak {:.2} MiB; feed {} µs, {} blocks, {} bytes an entry; snapshot {} \
             pages, install {:.1} ms, peak {:.2} MiB ({})",
            mib(opened),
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
