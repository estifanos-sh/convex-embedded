//! `bench-store twin growth [kind] [axis]` and `twin tails [kind] [rounds]`: the growth sweep's and
//! the tail gate's device side (`twin/growth.rs`); `twin copies`, two copies of one store
//! (`copies`). A history (`twin/history.rs`) the sweep builds
//! runs against the device's real held state: each device a held field of `crates/storage`
//! (`storage::held::Field`: seeded from the row, written whole, keyed, landed, re-keyed) stored in
//! its own store under `$TMPDIR/device-harness/twin/` after every step, and the replication
//! driver's held state (`remote::held::Held`: the wait on a chunk answer, the mint, the call, its
//! answer, every transition), driven sans-I/O with every timestamp the twin's own count. The
//! deployment is the stand-in `twin/deployment.rs` names. After every step the reads are held to
//! the Lean token model (`twin/model.rs`): a device's view after each of its steps is the model at
//! its last landing with its own unsettled writes applied (docs/spec/fields/log.yaml, Unlanded),
//! and the row after a settle is the model.

mod deployment;
mod growth;
mod history;
mod model;
mod pending;
mod values;
mod vectors;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;

use remote::held::{
    Answer, Chunks, Code, Delivery, Fields, Held, Marker, Page, Resumed, Settled, Transition,
    Verdict, Version,
};
use sequence::Writer;
use sequence::chunk::op::Landed;
use storage::held::{Answered, Doc, Field, Mutation, Phase, Remnant, Tip};
use storage::{EmbeddedStore, FieldAt, StoreSchema};
use value::Value;

use deployment::{Called, Deployment, Judge, Ran as Wrote, held};
use history::{Handler, History, Step, Writers};
use model::Model;
use values::{By, Intent, Tokens, hosted, observe, shown};

type Out<T> = Result<T, String>;

/// The status each retired writer answers.
type Statuses = Vec<(Writer, remote::held::Admission)>;

const NAME: &str = "body";

/// The mutations every device ran before its first record of the field, none touching it: a
/// record's push, which a status admits through and the driver's front names, is its counter past
/// them, as held counter 1 is mutation 9, until a push that carries no record of the field
/// (`unrelated`) counts past it (docs/spec/sync/reclaim.yaml, Wait).
pub(super) const SKEW: i64 = 8;

/// The dictionary index of a device's first fresh writer, past every device's and outside
/// writer's (`lean/Embedded/Cut.lean`, `fresh`).
const FRESH: u32 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    List,
    Tree,
    Map,
    Object,
    /// A rich text, `{ text, marks }` (docs/spec/fields/kinds.yaml, Rich): the Lean model's text,
    /// each character's mark its `v`.
    Rich,
    /// A paper as the `minted` check writes one: a rich title, a list of blocks each naming its
    /// row by `ref`, the id a device minted until the deployment's handler renames it to the id
    /// the row is filed under, and plain keys; the Lean model's object, its title, `items` and
    /// `top` parts.
    Paper,
    /// A tree of objects, each node declaring a text `t` beside its plain keys, as the product's
    /// notes tree does (`bench/merge/src/merge/chunk/kinds.rs`, `Notes`): the Lean model's tree,
    /// each node's text its own token, so a text held apart from its node reads as a token the
    /// model never minted. Each node's text is a container of its own
    /// (docs/spec/fields/kinds.yaml, Composed), held on the device beside its tree.
    Outline,
}

impl Kind {
    const fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::List => "list",
            Self::Tree => "tree",
            Self::Map => "map",
            Self::Object => "object",
            Self::Rich => "rich",
            Self::Paper => "paper",
            Self::Outline => "outline",
        }
    }

    /// The Lean model's kind it is held to.
    const fn model(self) -> &'static str {
        match self {
            Self::Rich => "text",
            Self::Paper => "object",
            Self::Outline => "tree",
            _ => self.name(),
        }
    }

    /// The field's schema kind (`system.ts`, `SHAPES`): a text, a list or tree of plain objects,
    /// a map of plain values, and an object of each beside its plain keys.
    fn schema(self) -> sequence::Kind {
        use sequence::Kind as Schema;
        let item = || Box::new(Schema::Map(Vec::new()));
        match self {
            Self::Text => Schema::Text,
            Self::List => Schema::List(item()),
            Self::Tree => Schema::Tree(item()),
            Self::Map => Schema::Map(Vec::new()),
            Self::Object => Schema::Map(vec![
                ("title".to_owned(), Schema::Text),
                ("items".to_owned(), Schema::List(item())),
                ("nodes".to_owned(), Schema::Tree(item())),
                (
                    "meta".to_owned(),
                    Schema::Map(vec![("note".to_owned(), Schema::Text)]),
                ),
            ]),
            Self::Rich => Schema::Rich,
            Self::Paper => Schema::Map(vec![
                ("title".to_owned(), Schema::Rich),
                ("blocks".to_owned(), Schema::List(item())),
            ]),
            Self::Outline => {
                Schema::Tree(Box::new(Schema::Map(vec![("t".to_owned(), Schema::Text)])))
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Failure {
    step: usize,
    check: &'static str,
    message: String,
}

impl Failure {
    fn of(step: usize, error: String) -> Self {
        Self {
            step,
            check: if error.contains("INVARIANT") {
                "invariant"
            } else {
                "threw"
            },
            message: error,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    Unsent,
    /// Answered applied, not yet settled by a landing.
    Sent,
    Folded,
    /// Answered retracted: its handler kept what it read, so it left the view unfolded.
    Retracted,
    Refused(Code),
}

#[derive(Clone)]
struct Kept {
    counter: i64,
    /// The push that carries it, its writer's pushes counted past those that carry no record of
    /// the field.
    push: i64,
    /// Drawn fresh at its write, as a record's seed is at its mint: no cut takes it back.
    seed: u64,
    intent: Intent,
    judge: Judge,
    handler: Handler,
    /// The deployment's version whose commit folded it.
    folded: Option<u32>,
    fate: Fate,
    /// A refusal the model does not apply it past, none where it applies.
    excused: Option<Excused>,
    /// docs/spec/sync/peers.yaml, Ranked
    rank: Option<sequence::chunk::rank::Rank>,
}

/// A record's refusal the model does not apply (docs/spec/fields/log.yaml, Unlanded).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Excused {
    /// By its device's re-key, its tree parent gone.
    Orphaned,
    /// By its device's re-key of a seed of another value than the field was born from: it writes
    /// onto an item the two values do not hold alike.
    Unpaired,
}

struct Device {
    index: u32,
    writer: Writer,
    /// Every writer it wrote under and the index the twin's dictionary gives it.
    indexes: Vec<(Writer, u32)>,
    /// The store's replica, which a fresh one succeeds where the store opens with its marker set,
    /// and the opens so far, each drawing its entropy from its own seed.
    replica: [u8; 16],
    opens: u8,
    /// The landing spans its store kept at its last open, which the open placed again.
    kept: u64,
    /// The records the deployment's folds took by its last landing.
    landed: u64,
    db: String,
    store: Option<EmbeddedStore>,
    fields: Fields,
    held: Held,
    online: bool,
    /// The unsent records in commit order: the outbox's pushes of the field, which the push
    /// lane walks.
    queue: Vec<i64>,
    records: Vec<Kept>,
    /// The records answered replaced that kept the view they showed as a revision
    /// (docs/spec/mutations/revisions.yaml, Archive).
    archived: BTreeSet<i64>,
    /// The deployment's version its view last landed.
    at: u32,
    /// Its call the deployment committed whose answer has not landed.
    flight: Option<Flight>,
    /// The version the last started answer it landed names `seeded`, none since its store opened,
    /// as the driver's held state keeps it (docs/spec/fields/log.yaml, Reseeded).
    seeded: Option<Version>,
    /// docs/spec/sync/reclaim.yaml, Wait: the answer its driver holds back, the deployment's
    /// version and page it read and the re-seed it names, the model's state then in slot `df`.
    held_back: Option<(u32, Page, Told)>,
    /// Its writer's next push.
    pushes: i64,
    /// docs/spec/sync/reclaim.yaml, Ahead: the newest record of its writer a chunk answer it
    /// landed as any writer's names folded, which its next record mints past.
    copied: i64,
}

/// A call the deployment committed, its answer held on the wire: what the device lands, and what
/// the deployment's state was at the commit, which the device's view stands on once it does.
/// A call on the wire: committed, or rolled back whole, a record of it keyed against a state a
/// re-seed replaced (docs/spec/fields/log.yaml, Flipped).
enum Flight {
    Committed(Box<Committed>),
    Rekeyed,
}

struct Committed {
    version: u32,
    page: Page,
    /// The digest of the value the field was born from at the commit, and the row then.
    first: Option<u128>,
    row: Value,
    verdicts: Vec<Verdict>,
    /// The field's chunks at the commit.
    chunks: Chunks,
    /// The born call's answer, where the call resent a record of it answered from its receipt
    /// (docs/spec/sync/reclaim.yaml, Resent): landed before the chunks.
    receipt: Option<Chunks>,
    /// Each record's fate as its verdict sets it, and the counters answered replaced.
    fates: Vec<(i64, Fate, Option<u32>)>,
    replaced: Vec<i64>,
    said: Vec<String>,
    ops: usize,
    /// The call held the field bare (docs/spec/fields/log.yaml, Born).
    bare: bool,
    /// docs/spec/sync/reclaim.yaml, Taken
    taken: Option<i64>,
}

/// The counters of `records` answered replaced.
fn replaced<T>(records: &[(String, i64, T)], verdicts: &[Verdict]) -> Vec<i64> {
    records
        .iter()
        .zip(verdicts)
        .filter_map(|((_, counter, _), verdict)| {
            (*verdict == Verdict::Replaced).then_some(*counter)
        })
        .collect()
}

/// What a landing says of the field's re-seed (docs/spec/fields/log.yaml, Reseeded): nothing,
/// for it carries no started answer, or the `seeded` its last started answer names.
#[derive(Clone, Copy)]
enum Told {
    Unsaid,
    Said(Option<Version>),
}

/// The `seeded` the last started answer among `chunks` names.
fn seeded<'c>(chunks: impl Iterator<Item = &'c Chunks>) -> Told {
    chunks.fold(Told::Unsaid, |said, chunks| match chunks {
        Chunks::Started { seeded, .. } => Told::Said(*seeded),
        Chunks::Unstarted { .. } => said,
    })
}

impl Told {
    /// The `seeded` a device holds after landing it over `held`.
    const fn over(self, held: Option<Version>) -> Option<Version> {
        match self {
            Self::Unsaid => held,
            Self::Said(seeded) => seeded,
        }
    }
}

fn at() -> FieldAt<'static> {
    FieldAt::new("notes", "notes|row", NAME)
}

/// The store at `db`, device `index`'s `opens`th open seeding its entropy apart, so a fresh
/// replica it draws is not the one an earlier open or another device drew.
fn opened(db: &str, index: u32, opens: u8) -> Out<EmbeddedStore> {
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let mut entropy = [opens; 32];
    entropy[..4].copy_from_slice(&index.to_le_bytes());
    let store =
        EmbeddedStore::open(db, "", "identity", entropy, bench_trace::KEY, now).map_err(held)?;
    store
        .migration()
        .prepare(&StoreSchema {
            hash: "f".repeat(64),
            tables: Vec::new(),
        })
        .map_err(held)?;
    Ok(store)
}

impl Device {
    /// The steps its commits handed out, each taken behind them as its own unit, as the kernel's
    /// host loop takes them (`crates/kernel/src/instance.rs`, `maintain`), so a merge the tier
    /// rule calls is paid at its commits' pace (docs/spec/storage/maintenance.md, Debt) and not by
    /// the close at the file bound. No idle step runs: the twin's turns never stand idle.
    fn maintain(&self) -> Out<()> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        let maintenance = store.maintenance();
        loop {
            let due = maintenance.due();
            if due == 0 {
                break;
            }
            let probe = growth::Probe::apart(Some(store));
            maintenance.step(due).map_err(held)?;
            probe.stepped(Some(store), growth::MAINTAIN);
        }
        Ok(())
    }

    /// Its host with no other work, as the kernel's loop runs `maintain` while it answers busy
    /// (`crates/kernel/src/instance.rs`): the steps idle wakes hand out, each its own unit, until
    /// the machine asks for none.
    fn idle(&self) -> Out<()> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        let maintenance = store.maintenance();
        loop {
            let probe = growth::Probe::apart(Some(store));
            let owes = maintenance.idle().map_err(held)?;
            probe.stepped(Some(store), growth::IDLE);
            if !owes {
                return Ok(());
            }
        }
    }

    fn new(
        kind: &sequence::Kind,
        row: &Value,
        (d, index): (usize, u32),
        dir: &std::path::Path,
    ) -> Out<Self> {
        let writer = Writer::replica(&format!("twin device {index}"));
        let mut field = Field::seed(kind, Some(row)).map_err(held)?;
        field.write_as(writer).map_err(held)?;
        let mut held = Held::new(writer);
        held.hold(NAME);
        let mut fields = Fields::new();
        fields.insert(NAME.to_owned(), field);
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let db = dir
            .join(format!("device{d}.db"))
            .to_string_lossy()
            .into_owned();
        let store = opened(&db, index, 0)?;
        let replica = store.replica().id().map_err(|error| error.to_string())?;
        let mut device = Self {
            index,
            writer,
            indexes: vec![(writer, index)],
            replica,
            opens: 0,
            kept: 0,
            landed: 0,
            store: Some(store),
            db,
            fields,
            held,
            online: true,
            queue: Vec::new(),
            records: Vec::new(),
            archived: BTreeSet::new(),
            at: 0,
            flight: None,
            seeded: None,
            held_back: None,
            pushes: SKEW + 1,
            copied: 0,
        };
        device.persist()?;
        Ok(device)
    }

    /// docs/spec/sync/reclaim.yaml, Wait: its writer and the first of its records it holds no
    /// answer for, as the driver states them before each transition and answer
    /// (`store.fields().heard()`): a cut that took an answer back holds a chunk answer admitting
    /// that record until its push is answered again.
    fn front(&self) -> (Writer, u64) {
        let next = self
            .records
            .iter()
            .map(|kept| kept.counter + 1)
            .max()
            .unwrap_or(1);
        let (front, push) = self
            .records
            .iter()
            .filter(|kept| kept.fate == Fate::Unsent)
            .map(|kept| (kept.counter, kept.push))
            .min()
            .unwrap_or((next, self.pushes));
        let writer = self
            .fields
            .get(NAME)
            .and_then(|field| field.writer_of(front))
            .unwrap_or(self.writer);
        (writer, u64::try_from(push).unwrap_or_default())
    }

    /// The index the twin's dictionary gives `writer`, one of this device's.
    fn index_of(&self, writer: Writer) -> u32 {
        self.indexes
            .iter()
            .find(|(held, _)| *held == writer)
            .map_or(self.index, |(_, index)| *index)
    }

    /// The records not yet settled: unsent, or answered and not yet landed folded.
    fn unsettled(&self) -> u64 {
        self.records
            .iter()
            .filter(|kept| matches!(kept.fate, Fate::Unsent | Fate::Sent))
            .count() as u64
    }

    /// The records a call carried leave the queue.
    fn sent<T>(&mut self, records: &[(String, i64, T)]) {
        let sent: BTreeSet<i64> = records.iter().map(|(_, counter, _)| *counter).collect();
        self.queue.retain(|counter| !sent.contains(counter));
    }

    /// Each of `replaced`, answered replaced, kept what it showed as a revision
    /// (docs/spec/mutations/revisions.yaml, Archive).
    fn archives(&self, replaced: &[i64]) -> Out<()> {
        match replaced
            .iter()
            .find(|counter| !self.archived.contains(counter))
        {
            Some(lost) => Err(format!(
                "d{}'s #{lost} answered replaced kept no revision of what it showed",
                self.index
            )),
            None => Ok(()),
        }
    }

    /// The containers its field's seeded re-keys mapped so far, which a landing that re-keys
    /// moves.
    fn rekeyed(&mut self) -> u64 {
        match self.field() {
            Ok(Field::Kinds(held)) => held.folds.aligned,
            _ => 0,
        }
    }

    /// Whether the field's seed is of another value than the one of digest `first` the field was
    /// born from, once it started, or a started answer of `chunks` names another `seeded` than the
    /// last one it landed (docs/spec/fields/log.yaml, Reseeded).
    fn foreign(&mut self, first: Option<u128>, landing: Told) -> Out<bool> {
        Ok(landing.over(self.seeded) != self.seeded
            || match first {
                Some(first) => self.field()?.foreign(first),
                None => false,
            })
    }

    fn field(&mut self) -> Out<&mut Field> {
        self.fields
            .get_mut(NAME)
            .ok_or_else(|| "no held field".to_owned())
    }

    /// The field as its store's commit writes it.
    fn persist(&mut self) -> Out<()> {
        let flush = self.field()?.flush().map_err(held)?;
        let store = self.store.as_ref().ok_or("no store")?;
        store.held().write(at(), &flush).map_err(held)
    }

    fn read(&mut self) -> Out<Value> {
        self.field()?.read().map_err(held)
    }

    /// The records that left pending: the refused ones named, and how many of them the re-key of
    /// a seed `foreign`, of another value than the field was born from, refused as writing onto
    /// an item the two values do not hold alike (docs/spec/fields/log.yaml, Unlanded). A refusal
    /// already excused keeps that excuse.
    fn take(
        &mut self,
        settled: Vec<Settled>,
        kind: Kind,
        row: &Value,
        foreign: bool,
    ) -> (Vec<String>, u64) {
        let standing = shown(kind, row);
        let mut refused = Vec::new();
        let mut unpaired = 0;
        for each in settled {
            let (counter, fate) = match each {
                Settled::Folded { counter, .. } => (counter, Fate::Folded),
                Settled::Refused { counter, code, .. } => (counter, Fate::Refused(code)),
                Settled::Replaced { counter, .. } => {
                    self.archived.insert(counter);
                    continue;
                }
            };
            if let Some(kept) = self.records.iter_mut().find(|kept| kept.counter == counter) {
                if let Fate::Refused(code) = fate {
                    refused.push(format!("#{counter} {code:?}"));
                    let orphaned = kept
                        .intent
                        .parent
                        .as_ref()
                        .is_some_and(|parent| !standing.contains(parent));
                    if kept.excused.is_none() {
                        kept.excused = if foreign && code == Code::Rejected {
                            unpaired += 1;
                            Some(Excused::Unpaired)
                        } else {
                            orphaned.then_some(Excused::Orphaned)
                        };
                    }
                    self.queue.retain(|queued| *queued != counter);
                }
                kept.fate = fate;
            }
        }
        (refused, unpaired)
    }

    /// docs/spec/fields/log.yaml, Born: a bare call's hold folds and logs nothing, so no fold can
    /// refuse its records after their answer: each drawn to flip runs as its handler says. The
    /// judge is the deployment's.
    fn unflipped(&mut self, records: &[(String, i64, Vec<sequence::chunk::fold::Edited>)]) {
        for kept in &mut self.records {
            if kept.judge == Judge::Flipped
                && records
                    .iter()
                    .any(|(_, counter, _)| *counter == kept.counter)
            {
                kept.judge = Judge::Runs;
            }
        }
    }

    /// docs/spec/storage/durability.md, Marker: the store arms before a send, whether it fenced.
    fn arm(&mut self) -> Out<bool> {
        let store = self.store.as_ref().ok_or("no store")?;
        store
            .replica()
            .arm()
            .map(|armed| armed.is_some())
            .map_err(held)
    }

    /// A fence: the store's files as a power cut keeps them.
    fn fence(&mut self) -> Out<()> {
        if let Some(store) = &self.store {
            store.replica().fence().map_err(held)?;
        }
        Ok(())
    }

    /// The process ends (`close` false: without closing its store) and the store opens again:
    /// the field from what it stored, under the writer `fresh` names where the store opened with
    /// its marker set and drew a fresh replica (`lean/Embedded/Cut.lean`, `fresh`), the driver's
    /// held state resumed as the reopened core resumes it (`remote/src/driver/dispatch.rs`,
    /// `resumed`).
    fn reopen(
        &mut self,
        kind: &sequence::Kind,
        close: bool,
        fresh: &mut dyn FnMut(u32) -> (Writer, u32),
    ) -> Out<Option<String>> {
        if let Some(store) = self.store.take() {
            if close {
                let [unfolded, owed] = store.maintenance().closing().map_err(held)?;
                let cold = growth::Probe::cold();
                let probe = growth::Probe::now(None);
                store.close().map_err(held)?;
                probe.closed(unfolded + owed, cold);
            }
            drop(store);
        }
        self.fields.clear();
        self.opens = self.opens.wrapping_add(1);
        let store = opened(&self.db, self.index, self.opens)?;
        let replica = store.replica().id().map_err(held)?;
        if replica != self.replica {
            self.replica = replica;
            let (writer, index) = fresh(self.index);
            self.writer = writer;
            self.index = index;
            self.indexes.push((writer, index));
        }
        let stored = store
            .held()
            .read(at())
            .map_err(held)?
            .ok_or("no held field stored")?;
        self.kept = 0;
        let text = !Tip::decode(&stored.head).map_err(held)?.containers;
        for (_, doc, _, bytes) in &stored.docs {
            if text && *doc == Doc::Landed {
                let landing = Remnant::decode(bytes).map_err(|refusal| refusal.to_string())?;
                self.kept += (landing.placed.len() + landing.removed.len()) as u64;
            }
        }
        let mut field = Field::open(kind, &stored).map_err(held)?;
        field.write_as(self.writer).map_err(held)?;
        let mut resumed = Vec::new();
        let mut queue = Vec::new();
        for record in field.recorded() {
            if record.stage.phase() != Phase::Sent {
                queue.push(record.counter);
            }
            if record.stage.phase() != Phase::Local {
                resumed.push(Resumed {
                    name: NAME.to_owned(),
                    counter: record.counter,
                    writer: record.writer,
                    answered: record.stage.answered(),
                    retracted: record.stage.retracted(),
                });
            }
        }
        let mut lost = None;
        for kept in &self.records {
            let held = field.record(kept.counter).is_some();
            match kept.fate {
                Fate::Unsent if !queue.contains(&kept.counter) => {
                    lost = Some(format!("#{} unsent, not held as unsent", kept.counter));
                }
                Fate::Sent if !held => lost = Some(format!("#{} sent, not held", kept.counter)),
                _ => {}
            }
        }
        queue.sort_unstable();
        let placed = field
            .placed()
            .into_iter()
            .map(|(dot, writer)| storage::PlacedHeld {
                field: NAME.to_owned(),
                dot,
                writer,
            })
            .collect();
        let left = field
            .decided()
            .into_iter()
            .map(|dot| storage::LeftHeld {
                field: NAME.to_owned(),
                dot,
                landed: true,
            })
            .collect();
        let mut driver = Held::resume(self.writer, &resumed, placed, (left, u64::from(self.at)));
        driver.hold(NAME);
        self.held = driver;
        self.seeded = None;
        self.held_back = None;
        self.queue = queue;
        self.fields.insert(NAME.to_owned(), field);
        self.store = Some(store);
        Ok(lost)
    }
}

struct System<'a> {
    history: &'a History,
    kind: sequence::Kind,
    model: &'a mut Model,
    tokens: Tokens,
    deployment: Deployment,
    devices: Vec<Device>,
    dir: PathBuf,
    step: usize,
    log: Option<Vec<String>>,
    aligned: Aligned,
    phased: Phased,
    /// Block refs a device minted that a replayed handler renamed to the hosted id.
    renamed: u64,
    /// A growth sweep's meter (`twin/growth.rs`), and the records the step carried.
    growth: Option<growth::Meter>,
    carried: u64,
    /// Device 1's first call is to insert the row, holding the field bare: until any write.
    born: bool,
    /// The version each retired writer a call named sealed was sealed at
    /// (docs/spec/sync/reclaim.yaml, Sealed).
    sealed: BTreeMap<Writer, u32>,
    /// The next write's seed, and the seeds of the records the model's row applied.
    seeds: u64,
    applied: BTreeSet<u64>,
    /// The fresh writers the devices opened under, and the fences that set a marker.
    rotations: u32,
    marks: u64,
    /// docs/spec/sync/reclaim.yaml, Copies, Taken
    takens: u64,
    /// docs/spec/fields/log.yaml, Flipped: the calls answered rekeyed.
    rekeys: u64,
    /// docs/spec/fields/log.yaml, Flipped: the markers the deployment holds, each until a call
    /// forgets it, delivered with every landing and ahead of every answer; the next marker's id.
    markers: Vec<Marker>,
    marker: u64,
}

/// What the devices' seeded re-keys of a text did (`Folds`: `aligned`, `keyed`, `span`,
/// `edits`, `steps`), summed.
#[derive(Clone, Copy, Default)]
struct Aligned {
    texts: u64,
    keyed: u64,
    span: u64,
    edits: u64,
    steps: u64,
    /// The landings that re-keyed, and what they allocated: blocks and bytes.
    landings: u64,
    /// The records those landings refused as naming an item the two values do not hold alike.
    unpaired: u64,
    /// Those landings of a field started from another value than the device's seed.
    foreign: u64,
    blocks: u64,
    bytes: u64,
    /// The bytes of those landings' answers: their documents and shelves, which the landing
    /// decodes.
    answers: u64,
    /// The landings of a started answer that re-keyed nothing, and their allocations, bytes and
    /// answers' bytes: what the same answer costs landed as a clean jump.
    plain: [u64; 4],
    /// The kept folds answers carried, which the devices folded as the deployment did
    /// (docs/spec/fields/log.yaml, Follow).
    followed: u64,
}

impl Aligned {
    fn add(&mut self, other: Self) {
        self.texts += other.texts;
        self.keyed += other.keyed;
        self.span += other.span;
        self.edits += other.edits;
        self.steps += other.steps;
        self.landings += other.landings;
        self.unpaired += other.unpaired;
        self.foreign += other.foreign;
        self.blocks += other.blocks;
        self.bytes += other.bytes;
        self.answers += other.answers;
        self.followed += other.followed;
        for (held, other) in self.plain.iter_mut().zip(other.plain) {
            *held += other;
        }
    }

    fn jumped(&mut self, usage: heap::Usage, answer: u64) {
        if answer > 0 {
            for (held, count) in
                self.plain
                    .iter_mut()
                    .zip([1, usage.blocks, usage.allocated, answer])
            {
                *held += count;
            }
        }
    }

    /// A landing of an `answer` B answer that allocated `usage`: one that re-keyed counted with
    /// its phases into `phased`, one that did not as a clean jump.
    fn landed(
        &mut self,
        phased: &mut Phased,
        rekeyed: bool,
        (usage, answer): (heap::Usage, u64),
        foreign: bool,
    ) {
        if !rekeyed {
            self.jumped(usage, answer);
            return;
        }
        phased.add(&bench_trace::phases::peek());
        self.landings += 1;
        self.blocks += usage.blocks;
        self.bytes += usage.allocated;
        self.answers += answer;
        self.foreign += u64::from(foreign);
    }

    /// The kept folds `chunks` carries.
    fn folds(chunks: &Chunks) -> u64 {
        match chunks {
            Chunks::Started {
                landing: Delivery::Folds(folds),
                ..
            } => folds.len() as u64,
            Chunks::Started { .. } | Chunks::Unstarted { .. } => 0,
        }
    }

    /// The bytes of `chunks`' documents and shelves.
    fn answer(chunks: &Chunks) -> u64 {
        match chunks {
            Chunks::Unstarted { .. }
            | Chunks::Started {
                landing: Delivery::Folds(_),
                ..
            } => 0,
            Chunks::Started {
                landing:
                    Delivery::Chunks {
                        containers, docs, ..
                    },
                ..
            } => {
                let shelves: usize = containers
                    .iter()
                    .map(|shape| {
                        shape.shelves.as_ref().map_or(0, Vec::len)
                            + shape
                                .docs
                                .iter()
                                .map(|(_, bytes)| bytes.len())
                                .sum::<usize>()
                    })
                    .sum();
                let docs: usize = docs.iter().map(|(_, bytes)| bytes.len()).sum();
                (shelves + docs) as u64
            }
        }
    }
}

/// The work each named phase of the re-keying landings did (`reseed: map`, `rewrite`, `jump`,
/// `lay`, `unkeyed`; within the map, `rekey: chars`, `items`, `minted`),
/// `[entries, allocations, bytes]` a label: what [`Aligned`]'s allocations and bytes split into,
/// the rest unphased, which is the answer's documents decoded into the heads the field jumps to.
#[derive(Clone, Default)]
struct Phased(BTreeMap<&'static str, [u64; 3]>);

impl Phased {
    fn add(&mut self, totals: &[(&'static str, [u64; 3])]) {
        for (label, counts) in totals {
            let held = self.0.entry(label).or_default();
            for (held, count) in held.iter_mut().zip(counts) {
                *held += count;
            }
        }
    }
}

struct Ran {
    failure: Option<Failure>,
}

impl<'a> System<'a> {
    fn new(history: &'a History, kind: sequence::Kind, model: &'a mut Model, log: bool) -> Self {
        let dir = std::env::temp_dir()
            .join("device-harness")
            .join(format!("twin-{}", std::process::id()));
        Self {
            history,
            kind,
            model,
            tokens: Tokens::new(history.keys),
            deployment: Deployment::new(sequence::Kind::Map(Vec::new()), Value::Null),
            devices: Vec::new(),
            dir,
            step: 0,
            log: log.then(Vec::new),
            aligned: Aligned::default(),
            phased: Phased::default(),
            renamed: 0,
            growth: None,
            carried: 0,
            born: history.born,
            sealed: BTreeMap::new(),
            seeds: 0,
            applied: BTreeSet::new(),
            rotations: 0,
            marks: 0,
            takens: 0,
            rekeys: 0,
            markers: Vec::new(),
            marker: 0,
        }
    }

    fn say(&mut self, line: impl Into<String>) {
        let step = self.step;
        if let Some(log) = &mut self.log {
            log.push(format!("  [{step}] {}", line.into()));
        }
    }

    fn fail(&self, check: &'static str, message: String) -> Failure {
        Failure {
            step: self.step,
            check,
            message,
        }
    }

    fn run(&mut self) -> Ran {
        std::fs::remove_dir_all(&self.dir).ok();
        let failure = self.body().err();
        std::fs::remove_dir_all(&self.dir).ok();
        Ran { failure }
    }

    fn body(&mut self) -> Result<(), Failure> {
        self.start().map_err(|error| Failure::of(0, error))?;
        for (at, step) in self.history.steps.iter().enumerate() {
            self.step = at;
            self.say(step.line());
            self.carried = 0;
            let before = growth::Meter::begin();
            let took = self.take(step).and_then(|()| {
                self.devices
                    .iter()
                    .try_for_each(Device::maintain)
                    .map_err(|error| Failure::of(at, error))
            });
            self.count();
            if let Some(meter) = &mut self.growth {
                meter.end(
                    at,
                    before,
                    self.deployment.value.size() as u64,
                    self.carried,
                );
            }
            took?;
        }
        self.step = self.history.steps.len();
        let ended = self.end();
        self.count();
        ended
    }

    /// Each device's re-key work since the last step, taken from its field.
    fn count(&mut self) {
        for device in &mut self.devices {
            if let Ok(Field::Kinds(held)) = device.field() {
                let folds = &mut held.folds;
                self.aligned.add(Aligned {
                    texts: std::mem::take(&mut folds.aligned),
                    keyed: std::mem::take(&mut folds.keyed),
                    span: std::mem::take(&mut folds.span),
                    edits: std::mem::take(&mut folds.edits),
                    steps: std::mem::take(&mut folds.steps),
                    ..Aligned::default()
                });
            }
        }
    }

    fn guard<T>(&self, done: Out<T>) -> Result<T, Failure> {
        done.map_err(|error| Failure::of(self.step, error))
    }

    fn start(&mut self) -> Out<()> {
        let kind = self.history.kind;
        let seed = self
            .tokens
            .seed(kind, self.history.size, self.history.named);
        self.deployment = Deployment::new(self.kind.clone(), seed.clone());
        self.model.send(&format!("new main {}", kind.model()))?;
        self.model
            .send(&format!("seed main {}", observe(kind, &seed)))?;
        if !self.history.unstarted {
            self.deployment.start()?;
        }
        let row = self.deployment.value.clone();
        // The dictionary indexes the devices past the seed's adoption, as a start gives them; a
        // born row's past the index its first call is judged at and the two its start reserves
        // past it (docs/spec/fields/log.yaml, Born).
        let first = sequence::chunk::fold::reserve(&self.kind, &seed);
        let past = if self.history.born { 4 } else { 1 };
        for d in 0..self.history.devices {
            let nth = if self.history.writers == Writers::Copied {
                0
            } else {
                d
            };
            let index = first.saturating_add(u32::try_from(nth + past).unwrap_or(u32::MAX));
            let mut device = Device::new(&self.kind, &row, (d, index), &self.dir)?;
            device.at = self.deployment.version;
            self.deployment.name(index, device.writer);
            device.fence()?;
            self.devices.push(device);
            self.model.send(&format!("copy main at{d}"))?;
            self.model.send(&format!("copy at{d} fence{d}"))?;
            self.model.send(&format!("copy at{d} copy{d}"))?;
        }
        Ok(())
    }

    fn take(&mut self, step: &Step) -> Result<(), Failure> {
        match *step {
            Step::Write { d, pick, at, run } => {
                self.write(d, (pick, at), Judge::Runs, Handler::decode(run))
            }
            Step::Refuse { d, pick, at } => {
                if !self.devices.get(d).is_some_and(|device| device.online) {
                    return Ok(());
                }
                self.write(d, (pick, at), Judge::Refused, Handler::As)?;
                self.push(d, false)
            }
            Step::Push { d, .. } => self.push(d, false),
            Step::Hosted { pick, at, .. } => self.outside(pick, at, false),
            Step::Settle => self.settle("the row after a settle"),
            Step::Sync { d } => self.sync(d),
            Step::Reopen { d } => self.reopen(d, true),
            Step::Idle { d } => self.guard(self.devices.get(d).map_or(Ok(()), Device::idle)),
            Step::Unrelated { d } => self.unrelated(d),
            Step::Copied { from, to } => self.copied(from, to),
            Step::Ranked { d } => self.ranked(d),
            Step::Switched { d } => self.switched(d),
            Step::Ahead { split } => {
                let pair = self.deployment.ahead("ahead", split);
                self.guard(pair.map_err(|error| format!("an ahead pair: {error}")))
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: the device's newest record framed and ranked by its room
    /// frame, one turn and one depth past its last, as a send burst's `held_framed` and
    /// `held_room_ranked` frame and rank its records.
    fn ranked(&mut self, d: usize) -> Result<(), Failure> {
        let step = self.step;
        let device = self.device(d)?;
        let Some(counter) = device.records.last().map(|kept| kept.counter) else {
            return Ok(());
        };
        let probe = growth::Probe::now(device.store.as_ref());
        let account = device.index;
        let ranked: Out<()> = (|| {
            let turn = u32::try_from(counter).map_err(|_| "a counter past a turn".to_owned())?;
            let rank = sequence::room::Rank {
                era: sequence::room::Era {
                    successions: 0,
                    removals: 0,
                },
                depth: u64::from(turn),
                author: sequence::room::Author { account, device: 1 },
                turn,
                op: 0,
            };
            let principal = sequence::chunk::rank::Rank::roomed(NAME);
            let field = device.field()?;
            field.framed(counter).map_err(held)?;
            field
                .room_ranked(&[counter], (principal, rank))
                .map_err(held)?;
            if let Some(kept) = device.records.last_mut() {
                kept.rank = Some(sequence::chunk::rank::Rank::room(principal, rank));
            }
            device.persist()
        })();
        probe.add(device.store.as_ref());
        ranked.map_err(|error| Failure::of(step, format!("d{account}'s rank: {error}")))?;
        self.hold(d, "own view after its rank")
    }

    /// docs/spec/sync/peers.yaml, Released: every other device's newest record placed at device
    /// `d` under its writer and room rank, then each dropped, as a switched row's held cell drops
    /// the foreign records standing there; the drops alone are measured.
    fn switched(&mut self, d: usize) -> Result<(), Failure> {
        let step = self.step;
        let mut framed = Vec::new();
        for (at, other) in self.devices.iter_mut().enumerate() {
            let Some(counter) = other.records.last().map(|kept| kept.counter) else {
                continue;
            };
            if at == d {
                continue;
            }
            let own = other.writer;
            let field = other.field().map_err(|error| Failure::of(step, error))?;
            let writer = field.writer_of(counter).unwrap_or(own);
            if let Some(rows) = field
                .framed(counter)
                .map_err(|error| Failure::of(step, held(error)))?
            {
                framed.push((writer, counter, rows, other.index));
            }
        }
        let device = self.device(d)?;
        let account = device.index;
        let principal = sequence::chunk::rank::Rank::roomed(NAME);
        let placed: Out<Vec<storage::held::Dot>> = (|| {
            let field = device.field()?;
            let mut dots = Vec::with_capacity(framed.len());
            for (writer, counter, rows, author) in &framed {
                let turn =
                    u32::try_from(*counter).map_err(|_| "a counter past a turn".to_owned())?;
                let rank = sequence::room::Rank {
                    era: sequence::room::Era {
                        successions: 0,
                        removals: 0,
                    },
                    depth: u64::from(turn),
                    author: sequence::room::Author {
                        account: *author,
                        device: 1,
                    },
                    turn,
                    op: 0,
                };
                if let Some(dot) = field
                    .place_room(*writer, *counter, (principal, rank), (rows, None))
                    .map_err(held)?
                {
                    dots.push(dot);
                }
            }
            Ok(dots)
        })();
        let dots =
            placed.map_err(|error| Failure::of(step, format!("d{account}'s placing: {error}")))?;
        let probe = growth::Probe::now(device.store.as_ref());
        let dropped: Out<()> = (|| {
            let field = device.field()?;
            for dot in &dots {
                field.forget(*dot).map_err(held)?;
            }
            device.persist()
        })();
        probe.add(device.store.as_ref());
        dropped.map_err(|error| Failure::of(step, format!("d{account}'s switch: {error}")))?;
        self.carried = dots.len() as u64;
        self.hold(d, "own view after a switch")
    }

    fn device(&mut self, d: usize) -> Result<&mut Device, Failure> {
        let step = self.step;
        self.devices.get_mut(d).ok_or_else(|| Failure {
            step,
            check: "threw",
            message: format!("no device {d}"),
        })
    }

    /// The device's view against the model at its last landing with its unsettled writes
    /// applied.
    fn hold(&mut self, d: usize, place: &str) -> Result<(), Failure> {
        let kind = self.history.kind;
        let device = self.device(d)?;
        let at = device.at;
        let shown = device.read();
        let pending: Vec<String> = device
            .records
            .iter()
            .filter(|kept| {
                // A record its device folded at a commit its view does not stand on yet (its head
                // the seed of another value than the row's, docs/spec/fields/log.yaml, Born) is
                // still its own write over that view.
                matches!(kept.fate, Fate::Unsent | Fate::Sent | Fate::Folded)
                    && kept.folded.is_none_or(|folded| folded > at)
            })
            .map(|kept| kept.intent.words.clone())
            .collect();
        let shown = self.guard(shown)?;
        let checked: Out<Option<String>> = (|| {
            self.model.send(&format!("copy at{d} view"))?;
            for words in &pending {
                self.model.apply("view", "-", words)?;
            }
            self.model.differs("view", &observe(kind, &shown))
        })();
        if let Some(how) = self.guard(checked)? {
            if std::env::var_os("TWIN_DEBUG").is_some() {
                let row = observe(kind, &self.deployment.value);
                self.say(format!("debug d{}: {}", d + 1, observe(kind, &shown)));
                self.say(format!("debug row: {row}"));
            }
            return Err(self.fail("read", format!("d{}'s {place}: {how}", d + 1)));
        }
        Ok(())
    }

    fn write(
        &mut self,
        d: usize,
        (pick, at): (f64, f64),
        judge: Judge,
        handler: Handler,
    ) -> Result<(), Failure> {
        let kind = self.history.kind;
        let device = self.device(d)?;
        let view = device.read();
        let view = self.guard(view)?;
        let (next, intent) = self.tokens.write(kind, &view, (pick, at), By::Device);
        let device = self.device(d)?;
        let probe = growth::Probe::now(device.store.as_ref());
        let (push, copied) = (device.pushes, device.copied);
        let wrote: Out<Option<i64>> = (|| {
            let field = device.field()?;
            let version = field.sequence();
            let mutation = Mutation {
                push: u64::try_from(push).ok(),
                ..Mutation::default()
            };
            let counter = field
                .write(&next, version, (0, mutation), &mut || Ok(true))
                .map_err(|error| format!("its write: {error}"))?;
            // docs/spec/sync/reclaim.yaml, Ahead
            if let Some(counter) = counter
                && counter <= copied
            {
                return Err(format!(
                    "write minted #{counter}, at or below the copy's #{copied} it landed"
                ));
            }
            device.persist()?;
            Ok(counter)
        })();
        probe.add(device.store.as_ref());
        let index = device.index;
        let wrote = wrote.map_err(|error| Failure::of(self.step, format!("d{index}'s {error}")))?;
        let Some(counter) = wrote else {
            self.say(format!("d{} wrote nothing", d + 1));
            return Ok(());
        };
        let seed = self.seeds;
        self.seeds += 1;
        let device = self.device(d)?;
        device.queue.push(counter);
        device.pushes = push + 1;
        device.records.push(Kept {
            counter,
            push,
            seed,
            intent: intent.clone(),
            judge,
            handler,
            folded: None,
            fate: Fate::Unsent,
            excused: None,
            rank: None,
        });
        self.say(format!("d{} #{counter} {}", d + 1, intent.words));
        if judge == Judge::Refused {
            return Ok(());
        }
        self.hold(d, "own view after its write")
    }

    /// The device lands the deployment's answer to its chunk read, at the current version.
    fn land(&mut self, d: usize) -> Out<()> {
        let page = self.deployment.page();
        let version = self.deployment.version;
        let device = self.devices.get_mut(d).ok_or("no device")?;
        let since = device
            .held
            .wants(NAME)
            .chunks
            .flatten()
            .and_then(|control| u32::try_from(control.counter).ok());
        let chunks = self.deployment.chunks(device.writer, device.index, since)?;
        let copied = match &chunks {
            Chunks::Started {
                writer,
                folded: Some(folded),
                ..
            } if *writer == device.writer
                && device.flight.is_none()
                && device.records.iter().all(|kept| kept.fate != Fate::Unsent) =>
            {
                Some(*folded)
            }
            _ => None,
        };
        let taken = self.deployment.folded;
        let rows = if page.row.is_none() {
            vec![(NAME.to_owned(), page.digest, self.deployment.value.clone())]
        } else {
            Vec::new()
        };
        let status = self.statuses(d);
        let device = self.devices.get_mut(d).ok_or("no device")?;
        let transition = Transition {
            ts: u64::from(version),
            pages: vec![(NAME.to_owned(), page)],
            rows,
            chunks: vec![(NAME.to_owned(), chunks)],
            status: status
                .into_iter()
                .map(|(writer, admission)| (writer, NAME.to_owned(), None, admission))
                .collect(),
            markers: self.markers.clone(),
            ..Transition::default()
        };
        let landing = seeded(transition.chunks.iter().map(|(_, chunks)| chunks));
        let foreign = device.foreign(self.deployment.first(), landing)?;
        let was = device.rekeyed();
        let answer = transition
            .chunks
            .iter()
            .map(|(_, chunks)| Aligned::answer(chunks))
            .sum();
        self.aligned.followed += transition
            .chunks
            .iter()
            .map(|(_, chunks)| Aligned::folds(chunks))
            .sum::<u64>();
        bench_trace::phases::clear();
        device.held.heard = Some(device.front());
        let probe = growth::Probe::now(device.store.as_ref());
        let (usage, settled) =
            bench_trace::HEAP.measure(|| device.held.land(&mut device.fields, transition));
        probe.add(device.store.as_ref());
        growth::wire(0, answer);
        self.carried = taken - std::mem::replace(&mut device.landed, taken) + device.unsettled();
        let settled = settled.map_err(|error| format!("its landing: {error}"))?;
        let rekeyed = device.rekeyed() > was;
        self.aligned
            .landed(&mut self.phased, rekeyed, (usage, answer), foreign);
        let (refused, unpaired) =
            device.take(settled, self.history.kind, &self.deployment.value, foreign);
        self.aligned.unpaired += unpaired;
        let probe = growth::Probe::now(device.store.as_ref());
        device.persist()?;
        probe.add(device.store.as_ref());
        if !refused.is_empty() {
            self.say(format!(
                "d{} landed, its re-key refusing {}",
                d + 1,
                refused.join(", ")
            ));
        }
        let page = self.deployment.page();
        if self.stand(d, (version, page, landing), "main", true)? {
            self.say(format!("d{} holds its chunk answer back", d + 1));
        } else if let Some(copied) = copied {
            let device = self.devices.get_mut(d).ok_or("no device")?;
            device.copied = device.copied.max(copied);
        }
        Ok(())
    }

    /// Device `d` stands at the deployment's state at `version` its answer `landing` read, the
    /// model's then in `slot`, taken where `take` asks, or its driver holds the answer back and
    /// the view stays at its last landing (docs/spec/sync/reclaim.yaml, Wait): whether it did.
    fn stand(
        &mut self,
        d: usize,
        (version, page, landing): (u32, Page, Told),
        slot: &str,
        take: bool,
    ) -> Out<bool> {
        let device = self.devices.get_mut(d).ok_or("no device")?;
        if device.held.deferring().iter().any(|name| name == NAME) {
            device.held_back = Some((version, page, landing));
            self.model.send(&format!("copy {slot} df{d}"))?;
            return Ok(true);
        }
        device.held_back = None;
        device.seeded = landing.over(device.seeded);
        if take {
            self.took(d, version, &page, slot)?;
        }
        Ok(false)
    }

    /// Device `d` stands at the deployment's state at `version` unless that is a field not
    /// started whose row its seed is not of, its records keyed on the seed until their push runs
    /// them at head (docs/spec/fields/log.yaml, Unlanded): its view is then still its last
    /// landing's.
    fn took(&mut self, d: usize, version: u32, page: &Page, slot: &str) -> Out<()> {
        let device = self.devices.get_mut(d).ok_or("no device")?;
        if page.row.is_none() && device.field()?.origin() != Some(page.digest) {
            self.say(format!("d{} holds its own seed of another value", d + 1));
            return Ok(());
        }
        device.at = version;
        self.model.send(&format!("copy {slot} at{d}"))
    }

    /// Device `to` opens a copy of device `from`'s store, closed clean: its files, and the writer,
    /// index and records `from` holds, its own view the model's of `from`.
    fn copied(&mut self, from: usize, to: usize) -> Result<(), Failure> {
        self.arrive(from)?;
        let kind = self.kind.clone();
        let source = self.device(from)?;
        if let Some(store) = source.store.take() {
            let closed = store.close().map_err(held);
            self.guard(closed)?;
        }
        let source = self.device(from)?;
        let (db, at) = (source.db.clone(), source.at);
        let reopened = self.reopened(from, &kind, false)?;
        self.guard(reopened)?;
        let target = self.device(to)?;
        drop(target.store.take());
        let into = target.db.clone();
        let copied = copy_store(&db, &into);
        self.guard(copied)?;
        let source = self.device(from)?;
        let copy = Device {
            index: source.index,
            writer: source.writer,
            indexes: source.indexes.clone(),
            replica: source.replica,
            opens: source.opens,
            kept: source.kept,
            landed: source.landed,
            db: into,
            store: None,
            fields: Fields::new(),
            held: Held::new(source.writer),
            online: source.online,
            queue: source.queue.clone(),
            records: source.records.clone(),
            archived: source.archived.clone(),
            at,
            flight: None,
            seeded: None,
            held_back: None,
            pushes: source.pushes,
            copied: source.copied,
        };
        let target = self.device(to)?;
        *target = copy;
        let reopened = self.reopened(to, &kind, false)?;
        if let Some(lost) = self.guard(reopened)? {
            return Err(self.fail("lost", format!("d{}'s copy: {lost}", to + 1)));
        }
        for slot in ["at", "fence", "copy"] {
            let sent = self.model.send(&format!("copy {slot}{from} {slot}{to}"));
            self.guard(sent)?;
        }
        self.hold(to, "view of its copy")
    }

    /// The device's push of a mutation that writes no record of the field, once its queue is sent:
    /// the deployment runs it at the writer's next push.
    fn unrelated(&mut self, d: usize) -> Result<(), Failure> {
        self.push(d, false)?;
        let seed = self.seeds;
        let device = self.device(d)?;
        if !device.online || !device.queue.is_empty() {
            return Ok(());
        }
        let (tie, push) = (device.writer.tie(), device.pushes);
        device.pushes += 1;
        self.seeds += 1;
        let unrelated = self.deployment.unrelated(tie, push, seed);
        self.guard(unrelated)?;
        self.say(format!("d{} pushed {push}, no record of the field", d + 1));
        Ok(())
    }

    fn sync(&mut self, d: usize) -> Result<(), Failure> {
        if !self.device(d)?.online {
            return Ok(());
        }
        self.arrive(d)?;
        let landed = self.land(d);
        self.guard(landed)?;
        self.hold(d, "view after a sync")
    }

    /// The device's unsent records in one call, as its push lane mints them; `lost` loses the
    /// answer with the socket, and the call goes again whole, answered from its receipts.
    fn push(&mut self, d: usize, lost: bool) -> Result<(), Failure> {
        if !self.device(d)?.online {
            return Ok(());
        }
        self.arrive(d)?;
        if !self.ready(d)? {
            return Ok(());
        }
        let pushed = self.call(d, lost);
        let verdicts = self.guard(pushed)?;
        self.say(format!(
            "d{} pushed{}: {verdicts}",
            d + 1,
            if lost {
                " (answer lost, sent again)"
            } else {
                ""
            }
        ));
        self.hold(d, "view after its push")
    }

    /// docs/spec/sync/reclaim.yaml, Sealed: the writers device `d`'s call names, each its store
    /// retired none of whose records is queued; a store with nothing to send names them in a call
    /// of no records.
    fn sealing(&mut self, d: usize) -> Out<Vec<Writer>> {
        let device = self.devices.get_mut(d).ok_or("no device")?;
        let mut queued = BTreeSet::new();
        for counter in device.queue.clone() {
            queued.insert(device.field()?.writer_of(counter).unwrap_or(device.writer));
        }
        let named: Vec<Writer> = device
            .indexes
            .iter()
            .map(|(writer, _)| *writer)
            .filter(|writer| {
                *writer != device.writer
                    && !queued.contains(writer)
                    && !self.sealed.contains_key(writer)
            })
            .collect();
        Ok(named)
    }

    /// The answer of the device's call on the wire lands, if one is.
    fn arrive(&mut self, d: usize) -> Result<(), Failure> {
        let Some(flight) = self.device(d)?.flight.take() else {
            return Ok(());
        };
        let landed = self.answer(d, flight);
        let said = self.guard(landed)?;
        self.say(format!("d{} landed its call's answer: {said}", d + 1));
        self.hold(d, "view after its call's answer")
    }

    /// Whether the device holds unsent records keyed to go, landing its chunk answer first where
    /// its keys wait on one, or, with none, retired writers to name sealed.
    fn ready(&mut self, d: usize) -> Result<bool, Failure> {
        let Some(first) = self.device(d)?.queue.first().copied() else {
            let sealing = self.sealing(d);
            return Ok(!self.guard(sealing)?.is_empty());
        };
        let device = self.device(d)?;
        let keyed = device.held.keys(&mut device.fields, NAME, first);
        if !self.guard(keyed.map_err(|error| error.to_string()))? {
            self.say(format!(
                "d{} waits on its chunk answer: lands it first",
                d + 1
            ));
            let landed = self.land(d);
            self.guard(landed)?;
            let device = self.device(d)?;
            let Some(first) = device.queue.first().copied() else {
                self.hold(d, "view after its landing")?;
                return Ok(false);
            };
            let keyed = device.held.keys(&mut device.fields, NAME, first);
            if !self.guard(keyed.map_err(|error| error.to_string()))? {
                self.say(format!("d{} still waits", d + 1));
                self.hold(d, "view while it waits")?;
                return Ok(false);
            }
        }
        let mut sendable = self.sendable(d);
        if matches!(sendable, Ok(0)) && self.device(d)?.held.naming(NAME) {
            // docs/spec/sync/reclaim.yaml, Owners: the status read a waiting record asks for is
            // answered at the deployment's version.
            self.say(format!(
                "d{} waits on a retired writer's index: reads its status",
                d + 1
            ));
            let landed = self.land(d);
            self.guard(landed)?;
            sendable = self.sendable(d);
        }
        if self.guard(sendable)? == 0 {
            self.say(format!(
                "d{} holds its push: its first record waits on a retired writer's index",
                d + 1
            ));
            return Ok(false);
        }
        Ok(true)
    }

    /// How many of the device's unsent records go: those of the writer the queue's front is,
    /// each only once no other retired writer's items wait on an index, whose status it then
    /// reads (docs/spec/sync/reclaim.yaml, Owners).
    fn sendable(&mut self, d: usize) -> Out<usize> {
        let device = self.devices.get_mut(d).ok_or("no device")?;
        let queue = device.queue.clone();
        let mut batch = None;
        for (at, counter) in queue.iter().enumerate() {
            let writer = device.field()?.writer_of(*counter).unwrap_or(device.writer);
            let goes = device
                .held
                .named(&mut device.fields, NAME, *counter)
                .map_err(|error| error.to_string())?;
            if batch.is_some_and(|batch| batch != writer) || !goes {
                return Ok(at);
            }
            batch = Some(writer);
        }
        Ok(queue.len())
    }

    /// The status of each writer device `d`'s store retired, at the deployment's version
    /// (docs/spec/sync/reclaim.yaml, Owners).
    fn statuses(&self, d: usize) -> Statuses {
        let Some(device) = self.devices.get(d) else {
            return Vec::new();
        };
        let mut status = Vec::new();
        if let Some(field) = device.fields.get(NAME) {
            for retired in field.owners().retired() {
                let index = device.index_of(retired.writer);
                let ready = self.deployment.written(retired.writer.tie());
                status.push((
                    retired.writer,
                    remote::held::Admission {
                        ready,
                        index: ready.map(|_| index),
                        next: None,
                        sealed: self.sealed.contains_key(&retired.writer),
                    },
                ));
            }
        }
        status
    }

    fn call(&mut self, d: usize, lost: bool) -> Out<String> {
        let flight = self.fly(d, lost)?;
        self.answer(d, flight)
    }

    /// The device's unsent records in one call, as its push lane mints them, committed by the
    /// deployment at once, and the model with it; `lost` loses the answer with the socket, and
    /// the call goes again whole, answered from its receipts. Device 1's first call of a born
    /// history inserts the row: the deployment's judge gives it the index past the first state's
    /// adoption and holds the field bare, answering it unstarted with that index
    /// (docs/spec/fields/log.yaml, Born).
    #[expect(
        clippy::too_many_lines,
        reason = "a call's mint and its stand-in's commit, each counted"
    )]
    fn fly(&mut self, d: usize, lost: bool) -> Out<Flight> {
        let bare = self.born && d == 0 && !self.deployment.started();
        self.born = false;
        let sealing = self.sealing(d)?;
        let device = self.devices.get_mut(d).ok_or("no device")?;
        let probe = growth::Probe::now(device.store.as_ref());
        let mut cursor = None;
        let mut fence = false;
        let mut entries = Vec::with_capacity(device.queue.len());
        let sendable = self.sendable(d)?;
        let device = self.devices.get_mut(d).ok_or("no device")?;
        for counter in device.queue.iter().take(sendable) {
            let minted = device
                .held
                .minted(&mut device.fields, NAME, *counter, &mut cursor)
                .map_err(|error| format!("its mint: {error}"))?;
            fence |= minted.2;
            entries.push((NAME.to_owned(), *counter));
        }
        let call = device
            .held
            .fly(&mut device.fields, &entries, fence)
            .map_err(|error| format!("its call: {error}"))?;
        probe.add(device.store.as_ref());
        let sealing = if call.writer == device.writer {
            sealing
        } else {
            Vec::new()
        };
        // `lean/Embedded/Cut.lean`, `arm`: the first send of an open's stretch follows
        // the fence that keeps the marker, its mint and its writer.
        device.persist()?;
        let armed = device.arm()?;
        // docs/spec/sync/reclaim.yaml, Sealed: a call naming a writer sealed follows a fence of
        // the answers that drained it; a call that fences (one forgetting markers whose revisions
        // it holds, docs/spec/fields/log.yaml, Flipped) follows one too.
        if armed || call.fence || !sealing.is_empty() {
            device.fence()?;
            self.marks += u64::from(armed);
            self.model.send(&format!("copy at{d} fence{d}"))?;
        }
        let device = self.devices.get_mut(d).ok_or("no device")?;
        self.carried += call.records.len() as u64;
        let ops: usize = call
            .records
            .iter()
            .flat_map(|(_, _, edits)| edits)
            .map(|edited| edited.ops.len())
            .sum();
        if bare {
            device.unflipped(&call.records);
        }
        // push.ts `log`: the answer lands the folds past the version the device's head stands at,
        // never the field whole (docs/spec/fields/log.yaml, Follow).
        let since = device
            .held
            .wants(NAME)
            .chunks
            .flatten()
            .and_then(|control| u32::try_from(control.counter).ok());
        let judges: BTreeMap<i64, Judge> = device
            .records
            .iter()
            .map(|kept| (kept.counter, kept.judge))
            .collect();
        let judge = |counter: i64| judges.get(&counter).copied().unwrap_or(Judge::Runs);
        if std::env::var_os("TWIN_DEBUG").is_some() {
            for (_, counter, edits) in &call.records {
                if let Some(log) = &mut self.log {
                    log.push(format!("  debug #{counter} rows {edits:?}"));
                }
            }
        }
        let kind = self.history.kind;
        let handlers: BTreeMap<i64, Handler> = device
            .records
            .iter()
            .map(|kept| (kept.counter, kept.handler))
            .collect();
        let handler = |counter: i64| match handlers.get(&counter) {
            Some(Handler::Kept) => Wrote::Kept,
            Some(Handler::More { .. }) => Wrote::More,
            _ if kind == Kind::Paper => Wrote::More,
            _ => Wrote::As,
        };
        let seeds: BTreeMap<i64, u64> = device
            .records
            .iter()
            .map(|kept| (kept.counter, kept.seed))
            .collect();
        let seed = |counter: i64| seeds.get(&counter).copied().unwrap_or(u64::MAX);
        let pushes: BTreeMap<i64, i64> = device
            .records
            .iter()
            .map(|kept| (kept.counter, kept.push))
            .collect();
        let push = |counter: i64| pushes.get(&counter).copied().unwrap_or(counter + SKEW);
        let records = &device.records;
        let ranked = |counter: i64| {
            records
                .binary_search_by_key(&counter, |kept| kept.counter)
                .ok()
                .and_then(|at| records.get(at)?.rank)
        };
        let (tokens, count) = (&mut self.tokens, &mut self.renamed);
        let mut more: BTreeMap<i64, Intent> = BTreeMap::new();
        let mut draw = |counter: i64, expected: &Value| {
            let (next, intent) = handled(kind, handlers.get(&counter), (tokens, count), expected);
            if let Some(intent) = intent {
                more.insert(counter, intent);
            }
            next
        };
        if self.sealed.contains_key(&call.writer) {
            return Err(format!(
                "a push of sealed writer {}",
                value::Hex::encode(&call.writer.0)
            ));
        }
        let tie = call.writer.tie();
        let whom = if bare {
            let unnamed = self.deployment.unnamed();
            self.deployment.name(unnamed, call.writer);
            (unnamed, tie)
        } else {
            (device.index_of(call.writer), tie)
        };
        let sent = (call.records.as_slice(), call.pairs.as_slice());
        self.markers
            .retain(|marker| !call.forget.contains(&marker.id));
        let Called::Ran(mut verdicts) = self.deployment.push(
            whom,
            sent,
            (&judge, &handler, &seed, &push, &ranked),
            &mut draw,
        )?
        else {
            return Ok(Flight::Rekeyed);
        };
        let flipped = std::mem::take(&mut self.deployment.flipped);
        if !flipped.is_empty() {
            self.marker += 1;
            self.markers.push(Marker {
                id: self.marker,
                writer: call.writer,
                field: NAME.to_owned(),
                flipped: flipped
                    .iter()
                    .map(|counter| (*counter, Code::Rejected))
                    .collect(),
            });
        }
        if lost {
            verdicts = self
                .deployment
                .push(
                    whom,
                    sent,
                    (&judge, &handler, &seed, &push, &ranked),
                    &mut draw,
                )?
                .ran()?;
        }
        let taken = self.deployment.taken.take();
        let version = self.deployment.version;
        for writer in &sealing {
            self.sealed.insert(*writer, version);
        }
        let (mut said, fates) = judged(
            (d, device, &mut *self.model, &mut self.applied),
            &call.records,
            &verdicts,
            (&more, &self.deployment.unkeyed, whom.0, version),
        )?;
        if !sealing.is_empty() {
            said.push(format!("named {} retired writer(s) sealed", sealing.len()));
        }
        for kept in &mut self.devices.get_mut(d).ok_or("no device")?.records {
            if self.deployment.unkeyed.contains(&(whom.0, kept.counter)) {
                kept.judge = Judge::Runs;
            }
        }
        if !flipped.is_empty() {
            said.push(format!("its fold refused {flipped:?}, marked"));
        }
        let receipt = self
            .deployment
            .born
            .as_ref()
            .filter(|(born, counters, _)| {
                !bare
                    && *born == tie
                    && call
                        .records
                        .iter()
                        .any(|(_, counter, _)| counters.contains(counter))
            })
            .map(|(_, _, answer)| answer.clone());
        let chunks = if bare {
            self.deployment.bare()?;
            let answer = Chunks::Unstarted {
                page: self.deployment.page(),
                own: Some(whom.0),
                value: None,
            };
            let counters = call.records.iter().map(|(_, counter, _)| *counter);
            self.deployment.born = Some((tie, counters.collect(), answer.clone()));
            answer
        } else {
            self.deployment.chunks(call.writer, whom.0, since)?
        };
        let mut chunks = chunks;
        if let Chunks::Started { folded, .. } = &mut chunks {
            *folded = None;
        }
        let status = self.statuses(d);
        if let Chunks::Started { members, .. } = &mut chunks {
            members.extend(
                status
                    .into_iter()
                    .map(|(writer, admission)| remote::held::Named {
                        writer: value::Hex::encode(&writer.0),
                        status: None,
                        admission,
                        folded: None,
                    }),
            );
        }
        let device = self.devices.get_mut(d).ok_or("no device")?;
        device.sent(&call.records);
        // docs/spec/sync/reclaim.yaml, Taken
        for ((_, counter, _), verdict) in call.records.iter().zip(&verdicts) {
            if *verdict == Verdict::NotRun {
                device.queue.push(*counter);
            }
        }
        device.queue.sort_unstable();
        if let Some(counter) = taken {
            said.push(format!("#{counter} answered taken"));
        }
        self.model.send(&format!("copy main fl{d}"))?;
        Ok(Flight::Committed(Box::new(Committed {
            version,
            page: self.deployment.page(),
            first: self.deployment.first(),
            row: self.deployment.value.clone(),
            replaced: replaced(&call.records, &verdicts),
            verdicts,
            chunks,
            receipt,
            fates,
            said,
            ops,
            bare,
            taken,
        })))
    }

    /// The device lands its call's answer.
    fn answer(&mut self, d: usize, flight: Flight) -> Out<String> {
        match flight {
            Flight::Committed(committed) => self.committed(d, *committed),
            Flight::Rekeyed => self.rekeyed(d),
        }
    }

    /// docs/spec/fields/log.yaml, Flipped: the call committed nothing, and each of its records
    /// stays queued, keyed again on the field's next answer; an answer its driver held back lands
    /// with it (docs/spec/sync/reclaim.yaml, Wait).
    fn rekeyed(&mut self, d: usize) -> Out<String> {
        self.rekeys += 1;
        let kind = self.history.kind;
        let device = self.devices.get_mut(d).ok_or("no device")?;
        let (settled, delta) = device
            .held
            .answer(&mut device.fields, Answer::Rekeyed, device.held.heard)
            .map_err(|error| format!("its rekey: {error}"))?;
        device.held.apply(delta);
        let released = device
            .held_back
            .filter(|_| !device.held.deferring().iter().any(|name| name == NAME));
        let foreign =
            released.is_some_and(|(_, _, landing)| landing.over(device.seeded) != device.seeded);
        let (refused, _) = device.take(settled, kind, &self.deployment.value, foreign);
        device.persist()?;
        let mut said = vec!["rekeyed, nothing committed".to_owned()];
        if !refused.is_empty() {
            said.push(format!("settled refused {}", refused.join(", ")));
        }
        if let Some((version, page, landing)) = released {
            device.held_back = None;
            device.seeded = landing.over(device.seeded);
            said.push("its held answer landed".to_owned());
            self.took(d, version, &page, &format!("df{d}"))?;
        }
        Ok(said.join(", "))
    }

    /// The device lands its committed call's answer: its records' fates, the chunks the answer
    /// carries, and its view the deployment's state at the commit.
    fn committed(&mut self, d: usize, flight: Committed) -> Out<String> {
        let kind = self.history.kind;
        let device = self.devices.get_mut(d).ok_or("no device")?;
        for (counter, fate, folded) in &flight.fates {
            if let Some(kept) = device
                .records
                .iter_mut()
                .find(|kept| kept.counter == *counter)
            {
                kept.fate = *fate;
                kept.folded = *folded;
            }
        }
        let landing = seeded(
            flight
                .receipt
                .iter()
                .chain(flight.taken.is_none().then_some(&flight.chunks)),
        );
        let foreign = device.foreign(flight.first, landing)?;
        let was = device.rekeyed();
        let answer = Aligned::answer(&flight.chunks);
        self.aligned.followed += Aligned::folds(&flight.chunks);
        let verdicts = flight.verdicts.clone();
        bench_trace::phases::clear();
        growth::wire(flight.ops as u64, answer);
        device.held.heard = Some(device.front());
        // docs/spec/fields/log.yaml, Flipped: a fold's marker can land before its push's answer;
        // the twin's answer carries the field's chunks, which the marker's commit refuses past, so
        // every marker standing lands first.
        let marked = device
            .held
            .land(
                &mut device.fields,
                Transition {
                    ts: u64::from(flight.version),
                    markers: self.markers.clone(),
                    ..Transition::default()
                },
            )
            .map_err(|error| format!("its markers: {error}"))?;
        let probe = growth::Probe::now(device.store.as_ref());
        let (usage, settled) = bench_trace::HEAP.measure(|| {
            let (settled, delta) = device.held.answer(
                &mut device.fields,
                Answer::Ran {
                    ts: u64::from(flight.version),
                    verdicts: flight.verdicts,
                    // docs/spec/fields/merge.yaml, Holds; docs/spec/sync/reclaim.yaml, Wait
                    chunks: flight
                        .receipt
                        .into_iter()
                        .chain(flight.taken.is_none().then_some(flight.chunks))
                        .map(|chunks| (NAME.to_owned(), chunks))
                        .collect(),
                },
                device.held.heard,
            )?;
            device.held.apply(delta);
            Ok::<_, remote::RemoteError>(settled)
        });
        probe.add(device.store.as_ref());
        let settled = settled.map_err(|error| format!("its answer: {error}"))?;
        // The twin holds no rows, so the release a record answered retracted waits on is its
        // answer (docs/spec/fields/log.yaml, Prepared).
        let retracted = device
            .held
            .retract(&mut device.fields, u64::MAX)
            .map_err(|error| format!("its retraction: {error}"))?;
        device.held.unpend(retracted);
        let rekeyed = device.rekeyed() > was;
        self.aligned
            .landed(&mut self.phased, rekeyed, (usage, answer), foreign);
        // docs/spec/fields/log.yaml, Unlanded: a bare answer every record of the call applied
        // names the digest of the view as the last of them left it, so the head becomes that
        // value's seed and the records written since go keyed on the row, never run at head.
        if flight.bare
            && verdicts.iter().all(|verdict| *verdict == Verdict::Applied)
            && device.field()?.origin() != Some(flight.page.digest)
        {
            return Err(format!(
                "its bare answer named the view its call left, its head kept its own seed: {} record(s) written since would run at head",
                device.queue.len()
            ));
        }
        let (refused, unpaired) = device.take(
            marked.into_iter().chain(settled).collect(),
            kind,
            &flight.row,
            foreign,
        );
        self.aligned.unpaired += unpaired;
        device.archives(&flight.replaced)?;
        let mut said = flight.said;
        if !refused.is_empty() {
            said.push(format!("settled refused {}", refused.join(", ")));
        }
        let probe = growth::Probe::now(device.store.as_ref());
        device.persist()?;
        probe.add(device.store.as_ref());
        let at = (flight.version, flight.page, landing);
        if self.stand(d, at, &format!("fl{d}"), flight.taken.is_none())? {
            said.push("holds its chunks back".to_owned());
        }
        if let Some(counter) = flight.taken {
            said.push(self.rotate(d, counter)?);
        }
        Ok(said.join(", "))
    }

    /// docs/spec/sync/reclaim.yaml, Taken, Rotate: as the driver's `reclaim` rotates, the store
    /// taking a fresh replica with its held take-over (`storage/src/held/field.rs`, `retaken`, its
    /// queued records the twin's queue), fenced, then the held state.
    fn rotate(&mut self, d: usize, answered: i64) -> Out<String> {
        self.takens += 1;
        self.rotations += 1;
        let index = FRESH + self.rotations;
        let device = self.devices.get_mut(d).ok_or("no device")?;
        let retired = device.writer;
        storage::UNTAKEN.store(true, std::sync::atomic::Ordering::Relaxed);
        let rotated = device
            .store
            .as_ref()
            .ok_or("no store")?
            .replica()
            .rotate(None)
            .map_err(held)?;
        let fresh = rotated.replica.writer();
        let mut sealed: Vec<Writer> = device
            .indexes
            .iter()
            .map(|(writer, _)| *writer)
            .filter(|writer| *writer == retired || self.sealed.contains_key(writer))
            .collect();
        sealed.sort_unstable();
        sealed.dedup();
        let queue = device.queue.clone();
        let field = device.field()?;
        let (released, refused) = field
            .retaken(fresh, &sealed, &|counter| queue.contains(&counter))
            .map_err(held)?;
        if !released.contains(&answered)
            && !refused.iter().any(|unkeyed| unkeyed.counter == answered)
        {
            let under = field
                .writer_of(answered)
                .map(|writer| value::Hex::encode(&writer.0));
            return Err(format!(
                "#{answered} answered taken stays under {under:?}: its rotation moved no record of it"
            ));
        }
        device.held.rotate(
            fresh,
            released
                .iter()
                .map(|counter| (NAME.to_owned(), *counter))
                .collect(),
        );
        device.writer = fresh;
        device.index = index;
        device.indexes.push((fresh, index));
        device.replica = rotated.replica.id;
        let unkeyed: Vec<i64> = refused.iter().map(|unkeyed| unkeyed.counter).collect();
        for kept in &mut device.records {
            if unkeyed.contains(&kept.counter) {
                kept.fate = Fate::Refused(Code::Rejected);
            }
        }
        device.queue.retain(|counter| !unkeyed.contains(counter));
        // The fresh writer's pushes count from its records, as its first carries the first moved.
        for kept in &mut device.records {
            if released.contains(&kept.counter) {
                kept.push = kept.counter + SKEW;
            }
        }
        device.pushes = device
            .records
            .iter()
            .map(|kept| kept.push + 1)
            .fold(SKEW + 1, i64::max);
        device.copied = 0;
        device.persist()?;
        device.fence()?;
        self.deployment.name(index, fresh);
        self.sealed.insert(retired, self.deployment.version);
        self.model.send(&format!("copy at{d} fence{d}"))?;
        Ok(format!(
            "rotated to a fresh writer, {} record(s) released, {} refused",
            released.len(),
            unkeyed.len()
        ))
    }

    /// Device `d`'s store opens again; where it drew a fresh replica the device writes under a
    /// fresh writer, the dictionary giving it an index of its own (`lean/Embedded/Cut.lean`,
    /// `fresh`).
    fn reopened(
        &mut self,
        d: usize,
        kind: &sequence::Kind,
        close: bool,
    ) -> Result<Out<Option<String>>, Failure> {
        let Some(device) = self.devices.get_mut(d) else {
            return Err(self.fail("threw", "no device".to_owned()));
        };
        let (rotations, deployment) = (&mut self.rotations, &mut self.deployment);
        let mut fresh = |device: u32| {
            *rotations += 1;
            let index = FRESH + *rotations;
            let writer = Writer::replica(&format!("twin device {device} fresh {index}"));
            deployment.name(index, writer);
            (writer, index)
        };
        Ok(device.reopen(kind, close, &mut fresh))
    }

    /// A write from outside the replicated functions: a server mutation's, or with `plain` a
    /// plain mutation's, which starts no field.
    fn outside(&mut self, pick: f64, at: f64, plain: bool) -> Result<(), Failure> {
        self.born = false;
        let kind = self.history.kind;
        let tokens = &mut self.tokens;
        let mut intent = None;
        let mut write = |read: &Value| {
            let (next, drawn) = tokens.write(kind, read, (pick, at), By::Deployment);
            intent = Some(drawn);
            next
        };
        let done = if plain {
            self.deployment.plain(&mut write)
        } else {
            self.deployment.outside(&mut write)
        };
        self.guard(done.map_err(|error| format!("an outside write: {error}")))?;
        if let Some(intent) = intent {
            let applied = self.model.apply("main", "-", &intent.words);
            self.guard(applied)?;
            self.say(format!("outside {}", intent.words));
        }
        Ok(())
    }

    fn settle(&mut self, place: &str) -> Result<(), Failure> {
        let row = observe(self.history.kind, &self.deployment.value);
        let checked = self.model.differs("main", &row);
        if let Some(how) = self.guard(checked)? {
            return Err(self.fail("read", format!("{place}: {how}")));
        }
        Ok(())
    }

    fn reopen(&mut self, d: usize, close: bool) -> Result<(), Failure> {
        self.arrive(d)?;
        let kind = self.kind.clone();
        let probe = growth::Probe::now(None);
        let reopened = self.reopened(d, &kind, close)?;
        probe.add(None);
        let device = self.device(d)?;
        self.carried = device.unsettled() + device.kept;
        if let Some(lost) = self.guard(reopened)? {
            return Err(self.fail(
                "lost",
                format!(
                    "d{}'s store after a {}: {lost}",
                    d + 1,
                    if close { "reopen" } else { "crash" }
                ),
            ));
        }
        if close {
            let device = self.device(d)?;
            let fenced = device.fence();
            self.guard(fenced)?;
            let copied = self
                .model
                .send(&format!("copy at{d} fence{d}"))
                .and_then(|()| self.model.send(&format!("copy at{d} copy{d}")));
            self.guard(copied)?;
        }
        self.hold(d, "view after its store opened again")
    }

    fn end(&mut self) -> Result<(), Failure> {
        self.say("end: every device online, pushed, settled, landed".to_owned());
        for d in 0..self.devices.len() {
            self.device(d)?.online = true;
            // A call carries one writer's records (docs/spec/sync/reclaim.yaml, Owners).
            loop {
                let (queued, takens, reminted, rekeys) = (
                    self.device(d)?.queue.len(),
                    self.takens,
                    self.deployment.reminted,
                    self.rekeys,
                );
                self.push(d, false)?;
                let left = self.device(d)?.queue.len();
                if left == 0
                    || (left == queued
                        && self.takens == takens
                        && self.deployment.reminted == reminted
                        && self.rekeys == rekeys)
                {
                    break;
                }
            }
        }
        self.settle("the row after the last settle")?;
        for d in 0..self.devices.len() {
            self.sync(d)?;
        }
        for (d, device) in self.devices.iter().enumerate() {
            for kept in &device.records {
                let name = format!("record d{}#{}", d + 1, kept.counter);
                match kept.fate {
                    Fate::Refused(Code::Invariant) => {
                        return Err(
                            self.fail("invariant", format!("{name} refused EMBEDDED_INVARIANT"))
                        );
                    }
                    Fate::Refused(code) if kept.judge == Judge::Runs && kept.excused.is_none() => {
                        return Err(self.fail(
                            "refused",
                            format!("{name} refused {code:?}, which the model applies"),
                        ));
                    }
                    Fate::Unsent => {
                        return Err(self.fail("lost", format!("{name}: never sent")));
                    }
                    fate if kept.judge == Judge::Flipped && !matches!(fate, Fate::Refused(_)) => {
                        return Err(self.fail(
                            "flipped",
                            format!("a record its fold refused, marked: ended {fate:?} ({name})"),
                        ));
                    }
                    _ => {}
                }
            }
        }
        let row = observe(self.history.kind, &self.deployment.value);
        let checked = self.model.differs("main", &row);
        if let Some(how) = self.guard(checked)? {
            return Err(self.fail("lost", format!("final row: {how}")));
        }
        Ok(())
    }
}

/// What a replayed handler writes over `expected`, its record's ops rendered at head: a paper's
/// minted refs hosted, then more where it writes more; and the model's words for what it changed.
fn handled(
    kind: Kind,
    handler: Option<&Handler>,
    (tokens, count): (&mut Tokens, &mut u64),
    expected: &Value,
) -> (Value, Option<Intent>) {
    let (renamed, mut words) = hosted(kind, expected);
    *count += words.len() as u64;
    let next = match handler {
        Some(Handler::More { pick, at }) => {
            let (next, intent) = tokens.write(kind, &renamed, (*pick, *at), By::Deployment);
            words.push(intent.words);
            next
        }
        _ => renamed,
    };
    let intent = (!words.is_empty()).then(|| Intent {
        words: words.join(" | "),
        parent: None,
    });
    (next, intent)
}

/// Each record's verdict as device `d` takes it once its answer lands, and the model with it at
/// the commit: applied or replaced, its intent committed, unless it ran at head (`unkeyed` under
/// the pusher's `index`: its ops dropped), and a replaced one's handler write after it;
/// retracted, nothing.
#[expect(
    clippy::type_complexity,
    reason = "the said lines and each record's fate, folded at `version`"
)]
fn judged(
    (d, device, model, applied): (usize, &Device, &mut Model, &mut BTreeSet<u64>),
    records: &[(String, i64, Vec<sequence::chunk::fold::Edited>)],
    verdicts: &[Verdict],
    (more, unkeyed, index, version): (&BTreeMap<i64, Intent>, &BTreeSet<(u32, i64)>, u32, u32),
) -> Out<(Vec<String>, Vec<(i64, Fate, Option<u32>)>)> {
    let mut said = Vec::with_capacity(verdicts.len());
    let mut fates = Vec::with_capacity(verdicts.len());
    for ((_, counter, _), verdict) in records.iter().zip(verdicts) {
        let Some(kept) = device.records.iter().find(|kept| kept.counter == *counter) else {
            continue;
        };
        said.push(format!("#{counter} {verdict:?}"));
        if kept.folded.is_some() || kept.fate == Fate::Retracted {
            continue;
        }
        match verdict {
            Verdict::Applied | Verdict::Replaced | Verdict::Reminted(_) => {
                fates.push((*counter, Fate::Sent, Some(version)));
                if kept.judge == Judge::Flipped {
                    continue;
                }
                // A record a cut took back and sent again was applied at its first answer.
                if !applied.insert(kept.seed) {
                    continue;
                }
                let owner = format!("d{}.{}", d + 1, kept.seed);
                if unkeyed.contains(&(index, *counter)) {
                    said.push("ran at head, its ops dropped".to_owned());
                } else {
                    let words = &kept.intent.words;
                    if !words.is_empty() {
                        model.apply("main", &owner, words)?;
                    }
                }
                if *verdict == Verdict::Replaced
                    && let Some(intent) = more.get(counter)
                {
                    said.push(format!("its handler wrote {}", intent.words));
                    model.apply("main", &owner, &intent.words)?;
                }
            }
            Verdict::Retracted => fates.push((*counter, Fate::Retracted, kept.folded)),
            _ => {}
        }
    }
    Ok((said, fates))
}

/// The files of the store at `from`, every one its path names, copied under `into`.
fn copy_store(from: &str, into: &str) -> Out<()> {
    let from = std::path::Path::new(from);
    let dir = from.parent().ok_or("a store path with no directory")?;
    let name = from
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("a store path with no name")?;
    let into = std::path::Path::new(into)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("a store path with no name")?;
    for entry in std::fs::read_dir(dir).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        let Some(file) = path.file_name().and_then(|file| file.to_str()) else {
            continue;
        };
        let Some(rest) = file.strip_prefix(name) else {
            continue;
        };
        let target = dir.join(format!("{into}{rest}"));
        copy_path(&path, &target)?;
    }
    Ok(())
}

fn copy_path(from: &std::path::Path, into: &std::path::Path) -> Out<()> {
    if from.is_dir() {
        std::fs::remove_dir_all(into).ok();
        std::fs::create_dir_all(into).map_err(|error| error.to_string())?;
        for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
            let path = entry.map_err(|error| error.to_string())?.path();
            let name = path.file_name().ok_or("a file with no name")?;
            copy_path(&path, &into.join(name))?;
        }
        return Ok(());
    }
    std::fs::copy(from, into)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// `bench-store twin copies`: two copies of one store closed clean, so one writer
/// (docs/spec/sync/reclaim.yaml, Copies), in a field of each kind, in two orders.
///
/// `unsent`: each writes its record 1 apart, with its own seed; the first pushes and the
/// deployment folds it, then the second syncs while its own record 1 stands unsent. The chunk
/// answer names that folded record (Ahead), so it waits on the second's record until its push is
/// answered `taken` and the store rotates, and both writes stand once all settle (Wait, Taken).
/// Landed at once as the second's own, the copy's record takes the ids of its record 1, and a list
/// loses its item; waiting on every unanswered record, keys included, each device's first push
/// waits on an answer that waits on it.
///
/// `synced`: the first writes, pushes a mutation that writes no field, and writes again, so its
/// pushes run past its records; the second syncs twice before it writes, landing the copy's
/// records as any writer's at one folded record, then writes and pushes, pushes no field and writes again. Its next record mints
/// past the copy's (Ahead), its push meets the copy's receipt and is answered `taken`, and every
/// write stands.
///
/// `indexed`: the first writes, pushes and lands it, so the field indexes the writer, and the
/// second opens a copy of its store; the first appends and pushes, the second syncs, landing it as
/// any writer's, appends, reopens, syncs and appends again before it pushes. Each item it mints
/// stands beside the copy's, under no index the copy's items hold (Ahead), until its push is
/// answered `taken` and it rotates.
fn copies(model: &mut Model) -> bool {
    let write = |d: usize, at: f64| Step::Write {
        d,
        pick: 0.1,
        at,
        run: 0.1,
    };
    let push = |d: usize| Step::Push { d, stale: 0 };
    let tapes = [
        (
            "unsent",
            vec![
                write(0, 0.1),
                write(1, 0.9),
                push(0),
                Step::Settle,
                Step::Sync { d: 1 },
                push(1),
                Step::Settle,
            ],
        ),
        (
            "synced",
            vec![
                write(0, 0.1),
                Step::Unrelated { d: 0 },
                write(0, 0.3),
                push(0),
                Step::Settle,
                Step::Sync { d: 1 },
                Step::Sync { d: 1 },
                write(1, 0.9),
                push(1),
                Step::Unrelated { d: 1 },
                write(1, 0.7),
                push(1),
                Step::Settle,
            ],
        ),
        (
            "indexed",
            vec![
                write(0, 0.5),
                push(0),
                Step::Settle,
                Step::Sync { d: 0 },
                Step::Copied { from: 0, to: 1 },
                write(0, 0.99),
                push(0),
                Step::Settle,
                Step::Sync { d: 1 },
                write(1, 0.99),
                Step::Reopen { d: 1 },
                Step::Sync { d: 1 },
                write(1, 0.98),
                push(1),
                Step::Settle,
            ],
        ),
    ];
    let mut held = true;
    for kind in growth::KINDS {
        for (order, steps) in &tapes {
            let history = History {
                kind,
                size: 20,
                devices: 2,
                steps: steps.clone(),
                unstarted: false,
                named: false,
                keys: values::KEYS.len(),
                born: false,
                writers: Writers::Copied,
            };
            let mut system = System::new(&history, kind.schema(), model, true);
            let Some(failure) = system.run().failure else {
                println!(
                    "copies: {} {order}: two copies of one store wrote under one writer, and every write stands",
                    kind.name()
                );
                continue;
            };
            held = false;
            println!(
                "copies: RED {} {order}: {} at step {}: {}",
                kind.name(),
                failure.check,
                failure.step,
                failure.message
            );
            for line in system.log.iter().flatten() {
                println!("{line}");
            }
        }
    }
    held
}

/// `bench-store twin ahead`: a held text's follow over a fold where one member deletes what
/// another places, ahead of it (docs/spec/sync/peers.yaml, Ahead; docs/spec/fields/log.yaml,
/// Follow). The device writes, pushes and lands its write, so it holds a version a kept fold
/// starts from; the deployment then folds the delete before the insert it names, `one` in one fold
/// and `split` in two, so the insert meets the kept span in its fold or a later one and places
/// nothing. The device has written and pushed again just before, so its sync waits on that write
/// and follows the folds (Wait): its text is the deployment's, which neither changed.
fn ahead(model: &mut Model) -> bool {
    let mut held = true;
    for split in [false, true] {
        let history = History {
            kind: Kind::Text,
            size: 20,
            devices: 2,
            steps: vec![
                Step::Write {
                    d: 0,
                    pick: 0.1,
                    at: 0.5,
                    run: 0.1,
                },
                Step::Push { d: 0, stale: 0 },
                Step::Settle,
                Step::Sync { d: 0 },
                Step::Write {
                    d: 0,
                    pick: 0.2,
                    at: 0.1,
                    run: 0.1,
                },
                Step::Push { d: 0, stale: 0 },
                Step::Ahead { split },
                Step::Sync { d: 0 },
                Step::Settle,
                Step::Sync { d: 0 },
            ],
            unstarted: false,
            named: false,
            keys: values::KEYS.len(),
            born: false,
            writers: Writers::Each,
        };
        let order = if split { "split" } else { "one" };
        let mut system = System::new(&history, Kind::Text.schema(), model, true);
        let Some(failure) = system.run().failure else {
            println!("ahead: {order}: the device follows the fold to the deployment's text");
            continue;
        };
        held = false;
        println!(
            "ahead: RED {order}: {} at step {}: {}",
            failure.check, failure.step, failure.message
        );
        for line in system.log.iter().flatten() {
            println!("{line}");
        }
    }
    held
}

/// `bench-store twin retired`: a held text's follow of `2n` records, one from each of the `n`
/// retired writers the device has not named, each of whom wrote one character it holds, and one
/// from each of `n` other writers, at `n` 100 and 1000: the retired writers, pieces and records the
/// naming reads a record stay within 2x, for a delivery reads each retired writer once and renames
/// every piece and record in one pass (docs/spec/fields/log.yaml, Follow; docs/spec/sync/peers.yaml,
/// Indexed; principles.Cost).
fn retired() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match followed_retired(n, (n, true)) {
            Ok(count) => {
                println!(
                    "retired: n {n}: {count} retired writers, pieces and records read over {} records",
                    2 * n
                );
                read.push((n, count));
            }
            Err(error) => {
                println!("retired: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [(s, small), (l, large)] = read.as_slice() else {
        return false;
    };
    let held = large * s <= 2 * small.max(s) * l;
    if !held {
        println!(
            "retired: RED the retired writers a record reads grew more than 2x from n {s} to {l}"
        );
    }
    held && history()
        && queue()
        && deferred()
        && readmitted()
        && left()
        && readmissions()
        && reversed()
        && text()
        && texts()
        && ties()
        && cursor()
        && flushes()
        && spents()
        && itemed()
        && spends()
}

/// `bench-store twin lent`: a map field's `n` keystrokes, each setting `stamp`, committed alone, at
/// `n` 100 and 1000 (docs/spec/fields/merge.yaml, Last; docs/spec/principles.yaml, Cost):
///
/// - one more keystroke framed: the field reads its stamp, as its device made them, the frame lends
///   its rank to the `n` alone records and no other, and the records folded for it and the read
///   after it stay within 2x a keystroke;
/// - all `n + 1` framed in one burst: nothing is lent, and the comparisons the lending makes stay
///   within 2x a keystroke;
/// - the last framed, then framed again at another rank: the `n` alone records follow it, and the
///   field reopened from its store lends them the rank it lent them live;
/// - a list's own #1, alone, inserts an item at its front, naming none, and #2, framed, sets a key
///   of an item: a re-key over another value keeps #1 and refuses #2, whose item no seed item pairs
///   (docs/spec/fields/held.yaml, Paired), and #1 then folds after every ranked record, live as on
///   reopen.
fn lent() -> bool {
    let mut work = Vec::new();
    for n in [100_u64, 1000] {
        match lent_folds(n).and_then(|(lent, folded, committed)| {
            let walked = burst_walks(n)?;
            reframed_reopened(n)?;
            refused_lender()?;
            rebuilt_split()?;
            let reseeded = reseed_walks(n)?;
            Ok((lent, folded, walked, reseeded, committed))
        }) {
            Ok((lent, folded, walked, reseeded, committed)) => {
                println!(
                    "lent: n {n}: {committed} comparisons lending as {} keystrokes commit; {lent} records lent a rank, {folded} records folded for one framed keystroke after {n} alone; {walked} comparisons lending as they are framed in one burst; {reseeded} comparisons lending as they are re-keyed; reopened as lent live; a split version rebuilt",
                    n + 1
                );
                work.push((folded / n, walked / n, reseeded / n, committed / n));
            }
            Err(error) => {
                println!("lent: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [
        (folded_small, walked_small, reseeded_small, committed_small),
        (folded_large, walked_large, reseeded_large, committed_large),
    ] = work.as_slice()
    else {
        return false;
    };
    let folds = *folded_large <= 2 * folded_small.max(&1);
    let walks = *walked_large <= 2 * walked_small.max(&1);
    if !folds {
        println!(
            "lent: RED the records folded a keystroke grew more than 2x as the alone keystrokes grew from 100 to 1000"
        );
    }
    if !walks {
        println!(
            "lent: RED the comparisons a burst's lending makes a keystroke grew more than 2x as the burst grew from 100 to 1000"
        );
    }
    let reseeds = *reseeded_large <= 2 * reseeded_small.max(&1);
    if !reseeds {
        println!(
            "lent: RED the comparisons a re-key's lending makes a record grew more than 2x as the records grew from 100 to 1000"
        );
    }
    let commits = *committed_large <= 2 * committed_small.max(&1);
    if !commits {
        println!(
            "lent: RED the comparisons a commit's lending makes grew more than 2x as the keystrokes grew from 100 to 1000"
        );
    }
    folds && walks && reseeds && commits
}

/// A map field holding `stamp` 0, its `n + 1` keystrokes committed alone as writer `twin lent`.
fn stamps(n: u64) -> Out<Field> {
    let kind = sequence::Kind::Map(vec![("stamp".to_owned(), sequence::Kind::Cell)]);
    let mut field = Field::seed(&kind, Some(&stamped(0))).map_err(held)?;
    field.write_as(Writer::replica("twin lent")).map_err(held)?;
    for at in 1..=n + 1 {
        let version = field.sequence();
        field
            .write(&stamped(at), version, (0, Mutation::default()), &mut || {
                Ok(true)
            })
            .map_err(held)?;
    }
    field.read().map_err(held)?;
    Ok(field)
}

fn stamped(at: u64) -> Value {
    Value::Object(value::Object::from([(
        "stamp".to_owned(),
        Value::Int64(i64::try_from(at).unwrap_or(i64::MAX)),
    )]))
}

/// The field's containers.
fn kinds(field: &Field) -> Out<&storage::held::Containers> {
    match field {
        Field::Kinds(containers) => Ok(containers),
        Field::Text(_) => Err("the field holds no containers".to_owned()),
    }
}

/// The room of this harness's room frames, at depth and turn `turn`.
fn roomed(turn: u32) -> storage::held::Roomed {
    (
        sequence::chunk::rank::Rank::roomed(NAME),
        sequence::room::Rank {
            era: sequence::room::Era {
                successions: 0,
                removals: 0,
            },
            depth: u64::from(turn),
            author: sequence::room::Author {
                account: 0,
                device: 1,
            },
            turn,
            op: 0,
        },
    )
}

/// An own record's rank: era, depth, author and turn, or past every frame.
type Rank = (u64, u32, u64, i64);

/// `field` written to a fresh store and read back as `kind` (docs/spec/fields/base.yaml, Restart).
fn reopened(field: &mut Field, kind: &sequence::Kind, name: &str) -> Out<Field> {
    let parent = std::env::temp_dir().join("device-harness");
    std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    let dir = parent.join(format!("{name}-{}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let db = dir.join("store").to_string_lossy().into_owned();
    let store = opened(&db, 1, 0)?;
    store
        .held()
        .write(at(), &field.flush().map_err(held)?)
        .map_err(held)?;
    store.close().map_err(held)?;
    let store = opened(&db, 1, 1)?;
    let stored = store
        .held()
        .read(at())
        .map_err(held)?
        .ok_or("no held field stored")?;
    let reopened = Field::open(kind, &stored).map_err(held)?;
    store.close().map_err(held)?;
    std::fs::remove_dir_all(&dir).ok();
    Ok(reopened)
}

/// The heads `other` holds, as a reseed takes them (docs/spec/fields/log.yaml, Reseeded).
fn heads(other: &Field) -> Out<Vec<(Vec<String>, storage::held::Head)>> {
    Ok(kinds(other)?
        .containers
        .values()
        .map(|held| {
            let docs = &held.head;
            (
                held.address.clone(),
                storage::held::Head {
                    router: docs.router.clone(),
                    chunks: docs.chunks.values().cloned().collect(),
                    ids: docs.ids.values().cloned().collect(),
                    slots: docs.slots.values().cloned().collect(),
                    index: docs.index.clone(),
                    directory: docs.directory.clone(),
                    maps: Vec::new(),
                    valued: docs.valued.clone(),
                    values: docs.values.values().cloned().collect(),
                },
            )
        })
        .collect())
}

/// The comparisons lending makes as `n + 1` keystrokes, the newest framed, are re-keyed over
/// another value: the records are taken out and resolved once, not once a record laid
/// (docs/spec/fields/log.yaml, Reseeded; docs/spec/fields/merge.yaml, Last).
fn reseed_walks(n: u64) -> Out<u64> {
    let mut field = stamps(n)?;
    let counter = *counters(&field)?
        .last()
        .ok_or("the field holds no record")?;
    let turn = u32::try_from(counter).map_err(|_| "a counter past a turn".to_owned())?;
    field.framed(counter).map_err(held)?;
    field.room_ranked(&[counter], roomed(turn)).map_err(held)?;
    let kind = sequence::Kind::Map(vec![("stamp".to_owned(), sequence::Kind::Cell)]);
    let other = Field::seed(&kind, Some(&stamped(7))).map_err(held)?;
    let heads = heads(&other)?;
    let walked = kinds(&field)?.folds.lending;
    let Field::Kinds(containers) = &mut field else {
        return Err("the field holds no containers".to_owned());
    };
    let unkeyed = containers
        .reseed(heads, None, (true, None, false))
        .map_err(held)?;
    if !unkeyed.is_empty() {
        return Err(format!("the re-key refused {} records", unkeyed.len()));
    }
    let lender = containers.own_rank(counter);
    let kept = counters(&field)?;
    let ranks = kinds(&field)?;
    if kept.len() as u64 != n + 1
        || lender.is_none_or(|rank| rank.0 == u64::MAX)
        || kept.iter().any(|kept| ranks.own_rank(*kept) != lender)
    {
        return Err(
            "the re-keyed alone records do not all hold their framed lender's rank".to_owned(),
        );
    }
    Ok(ranks.folds.lending - walked)
}

/// The field's own records' counters, the newest last.
fn counters(field: &Field) -> Out<Vec<i64>> {
    Ok(kinds(field)?.records.keys().copied().collect())
}

/// The re-key over another value of a list's #1, alone, inserting at its front, and #2, framed,
/// setting a key of an item no seed item pairs: #2 is refused, and #1 takes no rank from it, live
/// and on reopen.
fn refused_lender() -> Out<()> {
    let item = |k: &str| {
        Value::Object(value::Object::from([(
            "k".to_owned(),
            Value::String(k.to_owned()),
        )]))
    };
    let listed = |items: &[&str]| Value::Array(items.iter().map(|k| item(k)).collect());
    let kind = sequence::Kind::List(Box::new(sequence::Kind::Map(vec![(
        "k".to_owned(),
        sequence::Kind::Cell,
    )])));
    let mut field = Field::seed(&kind, Some(&listed(&["a", "b"]))).map_err(held)?;
    field
        .write_as(Writer::replica("twin lender"))
        .map_err(held)?;
    let shown = field.read().map_err(held)?;
    let Value::Array(mut items) = shown else {
        return Err("the list reads no array".to_owned());
    };
    items.insert(0, item("x"));
    let inserted = Value::Array(items.clone());
    if let Some(Value::Object(last)) = items.last_mut() {
        last.insert("k", Value::String("b2".to_owned()));
    }
    for value in [inserted, Value::Array(items)] {
        let version = field.sequence();
        field
            .write(&value, version, (0, Mutation::default()), &mut || Ok(true))
            .map_err(held)?;
    }
    let [first, second] = counters(&field)?[..] else {
        return Err("the list holds not two records".to_owned());
    };
    let turn = u32::try_from(second).map_err(|_| "a counter past a turn".to_owned())?;
    field.framed(second).map_err(held)?;
    field.room_ranked(&[second], roomed(turn)).map_err(held)?;
    let rank = |field: &Field, counter| kinds(field).map(|held| held.own_rank(counter));
    if rank(&field, first)? != rank(&field, second)? {
        return Err("the alone record takes no rank from the frame above it".to_owned());
    }
    let other = Field::seed(&kind, Some(&listed(&["q"]))).map_err(held)?;
    let heads = heads(&other)?;
    let Field::Kinds(containers) = &mut field else {
        return Err("the field holds no containers".to_owned());
    };
    let unkeyed = containers
        .reseed(heads, None, (true, None, false))
        .map_err(held)?;
    if unkeyed.iter().map(|refused| refused.counter).ne([second]) {
        return Err(format!("the re-key refused not #{second} alone"));
    }
    let survivors = counters(&field)?;
    if survivors != [first] {
        return Err(format!("the re-key kept {survivors:?}, not #{first} alone"));
    }
    let live = rank(&field, first)?.ok_or("the kept record holds no rank")?;
    if live.0 != u64::MAX {
        return Err(format!(
            "#{first} folds at {live:?} live, a rank from its refused lender #{second}"
        ));
    }
    let reopened = reopened(&mut field, &kind, "twin-lender")?;
    let after = rank(&reopened, first)?.ok_or("the reopened record holds no rank")?;
    if after != live {
        return Err(format!(
            "#{first} folds at {live:?} live and {after:?} reopened"
        ));
    }
    Ok(())
}

/// The records lent a rank and the records folded as one keystroke is framed after `n` alone, and
/// the field read.
fn lent_folds(n: u64) -> Out<(u64, u64, u64)> {
    let mut field = stamps(n)?;
    let committed = kinds(&field)?.folds.lending;
    let (lent, folded) = (kinds(&field)?.folds.lent, kinds(&field)?.folds.records);
    let counter = *counters(&field)?
        .last()
        .ok_or("the field holds no record")?;
    let turn = u32::try_from(counter).map_err(|_| "a counter past a turn".to_owned())?;
    field.framed(counter).map_err(held)?;
    field.room_ranked(&[counter], roomed(turn)).map_err(held)?;
    let read = field.read().map_err(held)?;
    if read != stamped(n + 1) {
        return Err(format!(
            "the field reads {read:?}, not the framed keystroke's stamp {}",
            n + 1
        ));
    }
    let lent = kinds(&field)?.folds.lent - lent;
    if lent != n {
        return Err(format!(
            "the frame lent {lent} records a rank, not the {n} alone"
        ));
    }
    Ok((lent, kinds(&field)?.folds.records - folded, committed))
}

/// A version that saw an alone keystroke and the framed one after it, both pending, rebuilt before
/// and after the first lands while the second stays pending: it shows the second's stamp both times
/// (docs/spec/fields/base.yaml, Device; `lean/Embedded/CounterOrder.lean`, `rebuilt_split`).
fn rebuilt_split() -> Out<()> {
    for (landed, refused) in [(0, false), (1, false), (1, true)] {
        split(landed, refused)?;
    }
    Ok(())
}

/// One split: keystroke `landed` (0 the first, 1 the second) released, or refused, while the other
/// stays pending.
fn split(landed: usize, refused: bool) -> Out<()> {
    let mut field = stamps(1)?;
    let [first, second] = counters(&field)?[..] else {
        return Err("the field holds not two records".to_owned());
    };
    let turn = u32::try_from(second).map_err(|_| "a counter past a turn".to_owned())?;
    field.framed(second).map_err(held)?;
    field.room_ranked(&[second], roomed(turn)).map_err(held)?;
    let version = field.sequence();
    let want = stamped(2);
    let based = |field: &mut Field| match field {
        Field::Kinds(containers) => containers.based(version, 0).map_err(held),
        Field::Text(_) => Err("the field holds no containers".to_owned()),
    };
    let counter = if landed == 0 { first } else { second };
    let step = format!(
        "#{counter} {}",
        if refused { "refused" } else { "released" }
    );
    for landing in [false, true] {
        if landing {
            match &mut field {
                Field::Kinds(containers) if refused => containers.refuse(counter),
                _ => field
                    .forget(storage::held::Dot::own(counter))
                    .map_err(held)?,
            }
        }
        let shown = based(&mut field)?;
        if shown != want {
            return Err(format!(
                "the version that saw both keystrokes rebuilds {shown:?} {}, not {want:?}",
                if landing { step.as_str() } else { "pending" }
            ));
        }
    }
    let kind = sequence::Kind::Map(vec![("stamp".to_owned(), sequence::Kind::Cell)]);
    let mut reopened = reopened(
        &mut field,
        &kind,
        &format!("twin-rebuilt-{landed}-{refused}"),
    )?;
    let shown = based(&mut reopened)?;
    if shown != want {
        return Err(format!(
            "the version that saw both keystrokes rebuilds {shown:?} {step} reopened, not {want:?}"
        ));
    }
    Ok(())
}

/// The comparisons the lending makes as all `n + 1` keystrokes are framed in one burst.
fn burst_walks(n: u64) -> Out<u64> {
    let mut field = stamps(n)?;
    let framed = counters(&field)?;
    let (lent, walked) = (kinds(&field)?.folds.lent, kinds(&field)?.folds.lending);
    for counter in &framed {
        field.framed(*counter).map_err(held)?;
    }
    field.room_ranked(&framed, roomed(1)).map_err(held)?;
    if kinds(&field)?.folds.lent != lent {
        return Err("a burst framing every record lent one a rank".to_owned());
    }
    Ok(kinds(&field)?.folds.lending - walked)
}

/// The newest of `n + 1` keystrokes framed, then framed again at a rank past it: the `n` alone
/// records hold the second rank live and after the field is reopened from its store.
fn reframed_reopened(n: u64) -> Out<()> {
    let mut field = stamps(n)?;
    let counter = *counters(&field)?
        .last()
        .ok_or("the field holds no record")?;
    let turn = u32::try_from(counter).map_err(|_| "a counter past a turn".to_owned())?;
    field.framed(counter).map_err(held)?;
    field.room_ranked(&[counter], roomed(turn)).map_err(held)?;
    field
        .room_ranked(&[counter], roomed(turn + 7))
        .map_err(held)?;
    let seats = |field: &Field| -> Out<Vec<Option<Rank>>> {
        let containers = kinds(field)?;
        Ok(containers
            .records
            .keys()
            .map(|counter| containers.own_rank(*counter))
            .collect())
    };
    let live = seats(&field)?;
    let kind = sequence::Kind::Map(vec![("stamp".to_owned(), sequence::Kind::Cell)]);
    let reopened = reopened(&mut field, &kind, &format!("twin-lent-{n}"))?;
    let reseated = seats(&reopened)?;
    let lender = live.last().copied().flatten();
    let follow = lender.is_some_and(|rank| rank.0 != u64::MAX)
        && live.iter().rev().skip(1).all(|rank| *rank == lender);
    if !follow {
        return Err(
            "the alone records do not all hold one lent rank after their lender is framed again"
                .to_owned(),
        );
    }
    if reseated != live {
        return Err(format!(
            "the reopened field seats its records {:?}, not as they stood live {:?}",
            reseated.iter().rev().take(2).collect::<Vec<_>>(),
            live.iter().rev().take(2).collect::<Vec<_>>()
        ));
    }
    Ok(())
}

/// docs/spec/sync/reclaim.yaml, Owners; docs/spec/principles.yaml, Cost: spending a writer that
/// retired `n` ranges between another writer's, at `n` 100 and 1000, reads its own ranges once.
fn spends() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match spent(n) {
            Ok(owned) => {
                println!(
                    "retired spends: n {n}: {owned} owners read spending a writer of {n} ranges"
                );
                read.push(owned / n);
            }
            Err(error) => {
                println!("retired spends: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired spends: RED the owners read a range grew more than 2x as one writer's ranges grew from 100 to 1000"
        );
    }
    held
}

/// The owners read as a writer that retired `n` unnamed ranges, each between two of another
/// writer's, is spent.
fn spent(n: u64) -> Out<u64> {
    let (a, b) = (
        Writer::replica("twin spent a"),
        Writer::replica("twin spent b"),
    );
    let mut owners = storage::held::Owners::default();
    for at in 0..n {
        let at = i64::try_from(at).map_err(|error| error.to_string())?;
        for (writer, through) in [(a, 2 * at), (b, 2 * at + 1)] {
            owners.writer = Some(writer);
            owners.retire(None, through, i64::MIN).map_err(held)?;
        }
    }
    let before = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed);
    if !owners.spend(a) || owners.retires(a) {
        return Err("the writer stays retired".to_owned());
    }
    let owned = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed) - before;
    if owners.unnamed_writers().count() as u64 != n || owners.unnamed_tie(b.tie()) != Some(b) {
        return Err("the other writer's unnamed ranges changed".to_owned());
    }
    Ok(owned)
}

/// docs/spec/fields/held.yaml, Flushed: an edit's flush on a field `n` writers retired from
/// unnamed, at `n` 100 and 1000, writes what the edit touched, never every retired owner.
fn flushes() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match flushed(n) {
            Ok(bytes) => {
                println!(
                    "retired flushes: n {n}: {bytes} bytes an edit's flush writes over {n} unnamed retired writers"
                );
                read.push(bytes);
            }
            Err(error) => {
                println!("retired flushes: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired flushes: RED the bytes an edit's flush writes grew more than 2x as the unnamed retired writers grew from 100 to 1000"
        );
    }
    held
}

/// docs/spec/sync/peers.yaml, Indexed; docs/spec/fields/held.yaml, Flushed: an edit's flush on a
/// list `n` named, framed writers retired from and left, each keeping its index by its tie, writes
/// within 2x as `n` grows from 100 to 1000.
fn spents() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match spent_flushed(n) {
            Ok(bytes) => {
                println!(
                    "retired spent: n {n}: {bytes} bytes an edit's flush writes over {n} spent writers"
                );
                read.push(bytes);
            }
            Err(error) => {
                println!("retired spent: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired spent: RED the bytes an edit's flush writes grew more than 2x as the spent writers grew from 100 to 1000"
        );
    }
    held
}

/// docs/spec/sync/peers.yaml, Indexed; docs/spec/principles.yaml, Cost: a write of 10 items the
/// newest of `n` retired writers minted reads the retired owners within 2x as `n` grows from 100
/// to 1000.
fn itemed() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match items_written(n) {
            Ok(owned) => {
                println!(
                    "retired items: n {n}: {owned} owners read writing 10 items over {n} retired writers"
                );
                read.push(owned);
            }
            Err(error) => {
                println!("retired items: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired items: RED the owners a write of 10 items reads grew more than 2x as the retired writers grew from 100 to 1000"
        );
    }
    held
}

/// The retired owners a write of 10 items reads, each item minted by the newest of `n` retired
/// writers, each of whom holds a record.
fn items_written(n: u64) -> Out<u64> {
    const ITEMS: u64 = 10;
    let kind = Kind::List.schema();
    let mut field = Field::seed(&kind, Some(&listed(0))).map_err(held)?;
    let write = |field: &mut Field, value: &Value| -> Out<()> {
        let version = field.sequence();
        field
            .write(value, version, (0, Mutation::default()), &mut || Ok(true))
            .map_err(held)?;
        Ok(())
    };
    for at in 0..n {
        field
            .write_as(Writer::replica(&format!("twin items {at}")))
            .map_err(held)?;
        write(&mut field, &listed(at + 1))?;
    }
    let items = (0..ITEMS)
        .map(|at| {
            Value::Object(value::Object::from([(
                "k".to_owned(),
                Value::String(format!("item {at}")),
            )]))
        })
        .collect();
    write(&mut field, &Value::Array(items))?;
    field
        .write_as(Writer::replica("twin items current"))
        .map_err(held)?;
    if field.owners().retired().len() as u64 != n {
        return Err(format!(
            "{} writers retired, not {n}",
            field.owners().retired().len()
        ));
    }
    let Value::Array(mut items) = field.read().map_err(held)? else {
        return Err("the field reads no list".to_owned());
    };
    for item in &mut items {
        if let Value::Object(fields) = item {
            fields.insert("k", Value::String("edited".to_owned()));
        }
    }
    let before = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed);
    write(&mut field, &Value::Array(items))?;
    Ok(storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed) - before)
}

/// A list of one item, its key the `at`th write's.
fn listed(at: u64) -> Value {
    Value::Array(vec![Value::Object(value::Object::from([(
        "k".to_owned(),
        Value::String(format!("write {at}")),
    )]))])
}

/// The bytes each of 10 single edits' flushes writes, on average, on a list `n` writers retired
/// from, each framed and named before its one record left.
fn spent_flushed(n: u64) -> Out<u64> {
    const EDITS: u64 = 10;
    let kind = Kind::List.schema();
    let mut field = Field::seed(&kind, Some(&listed(0))).map_err(held)?;
    let mut written = Vec::new();
    for at in 0..=n {
        let writer = Writer::replica(&format!("twin spent {at}"));
        field.write_as(writer).map_err(held)?;
        let version = field.sequence();
        let counter = field
            .write(
                &listed(at + 1),
                version,
                (0, Mutation::default()),
                &mut || Ok(true),
            )
            .map_err(held)?
            .ok_or("a write made no record")?;
        field.framed(counter).map_err(held)?;
        written.push((writer, counter));
    }
    let (_, retired) = written.split_last().ok_or("no writer wrote")?;
    for (at, (writer, _)) in retired.iter().enumerate() {
        let index = u32::try_from(at + 1).map_err(|_| "an index past u32".to_owned())?;
        field.named_as(*writer, index).map_err(held)?;
    }
    for (_, counter) in retired {
        field
            .forget(storage::held::Dot::own(*counter))
            .map_err(held)?;
    }
    let parent = std::env::temp_dir().join("device-harness");
    std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    let dir = parent.join(format!("twin-spent-{}-{n}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let db = dir.join("store").to_string_lossy().into_owned();
    let store = opened(&db, 1, 0)?;
    let first = field.flush().map_err(held)?;
    store.held().write(at(), &first).map_err(held)?;
    if field.owners().spent.len() as u64 != n {
        return Err(format!(
            "{} writers spent, not {n}",
            field.owners().spent.len()
        ));
    }
    let mut bytes = 0;
    for edit in 0..EDITS {
        let version = field.sequence();
        field
            .write(
                &listed(n + 2 + edit),
                version,
                (0, Mutation::default()),
                &mut || Ok(true),
            )
            .map_err(held)?;
        let flush = field.flush().map_err(held)?;
        store.held().write(at(), &flush).map_err(held)?;
        bytes += flush.head.len()
            + flush
                .docs
                .iter()
                .filter_map(|doc| doc.3.as_ref())
                .map(Vec::len)
                .sum::<usize>()
            + flush
                .records
                .iter()
                .filter_map(|record| record.1.as_ref())
                .map(Vec::len)
                .sum::<usize>();
    }
    store.close().map_err(held)?;
    let store = opened(&db, 1, 1)?;
    let stored = store
        .held()
        .read(at())
        .map_err(held)?
        .ok_or("no held field stored")?;
    let reopened = Field::open(&kind, &stored).map_err(held)?;
    let same = reopened.owners().spent == field.owners().spent
        && reopened.owners().retired().eq(field.owners().retired());
    store.close().map_err(held)?;
    std::fs::remove_dir_all(&dir).ok();
    if !same {
        return Err("the reopened field holds other spent or retired writers".to_owned());
    }
    Ok(bytes as u64 / EDITS)
}

/// The bytes each of 10 single edits' flushes writes, on average, once a field `n` writers
/// retired from unnamed is flushed.
fn flushed(n: u64) -> Out<u64> {
    const EDITS: u64 = 10;
    let mut field = retired_field(n)?;
    if field.owners().unnamed_writers().count() as u64 != n {
        return Err("the retired writers are not all unnamed".to_owned());
    }
    field.flush().map_err(held)?;
    let mut bytes = 0;
    for _ in 0..EDITS {
        let Value::String(mut text) = field.read().map_err(held)? else {
            return Err("the field reads no text".to_owned());
        };
        text.push('y');
        let version = field.sequence();
        field
            .write(
                &Value::String(text),
                version,
                (0, Mutation::default()),
                &mut || Ok(true),
            )
            .map_err(held)?;
        let flush = field.flush().map_err(held)?;
        bytes += flush.head.len()
            + flush
                .docs
                .iter()
                .filter_map(|doc| doc.3.as_ref())
                .map(Vec::len)
                .sum::<usize>()
            + flush
                .records
                .iter()
                .filter_map(|record| record.1.as_ref())
                .map(Vec::len)
                .sum::<usize>();
    }
    Ok(bytes as u64 / EDITS)
}

/// docs/spec/sync/reclaim.yaml, Owners; docs/spec/principles.yaml, Explicit: a writer retired
/// after another left the retirements a naming began over, while one of them still waits on its
/// index, is asked for with it.
fn cursor() -> bool {
    match unasked() {
        Ok(0) => {
            println!(
                "retired cursor: 0 unnamed retired writers left out of the status a waiting record asks"
            );
            true
        }
        Ok(count) => {
            println!(
                "retired cursor: RED {count} unnamed retired writer(s) left out of the status a waiting record asks"
            );
            false
        }
        Err(error) => {
            println!("retired cursor: RED {error}");
            false
        }
    }
}

/// Retired writers A and B unnamed, the next writer W's record waiting on them; the deployment
/// unlists A, which wrote nothing it holds, and W retires as C writes: the unnamed retired
/// writers the waiting record's status leaves out while B still waits.
fn unasked() -> Out<usize> {
    let mut field = written([
        ("twin cursor a".to_owned(), 1),
        ("twin cursor b".to_owned(), 1),
        ("twin cursor w".to_owned(), 1),
    ])?;
    let counters: Vec<i64> = field.recorded().map(|record| record.counter).collect();
    let [first, _, waiting] = counters.as_slice() else {
        return Err("not three records".to_owned());
    };
    let waiting = *waiting;
    field
        .forget(storage::held::Dot::own(*first))
        .map_err(held)?;
    let a = Writer::replica("twin cursor a");
    if field.owners().unnamed_writers().collect::<Vec<_>>() != [a, Writer::replica("twin cursor b")]
    {
        return Err("A and B are not the unnamed retired writers".to_owned());
    }
    let mut driver = Held::new(Writer::replica("twin cursor w"));
    driver.hold(NAME);
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    if driver
        .named(&mut fields, NAME, waiting)
        .map_err(|error| error.to_string())?
    {
        return Err("W's record goes with A and B unnamed".to_owned());
    }
    let unlisted = remote::held::Admission {
        ready: None,
        index: None,
        next: None,
        sealed: false,
    };
    driver
        .land(
            &mut fields,
            Transition {
                ts: 1,
                status: vec![(a, NAME.to_owned(), None, unlisted)],
                ..Transition::default()
            },
        )
        .map_err(|error| format!("the driver's landing: {error}"))?;
    let field = fields.get_mut(NAME).ok_or("no field")?;
    if field.owners().retires(a) {
        return Err("the unlisted writer stays retired".to_owned());
    }
    field
        .write_as(Writer::replica("twin cursor c"))
        .map_err(held)?;
    if driver
        .named(&mut fields, NAME, waiting)
        .map_err(|error| error.to_string())?
    {
        return Err("W's record goes with B unnamed".to_owned());
    }
    let asked = driver.wants(NAME).status;
    let field = fields.get(NAME).ok_or("no field")?;
    let unnamed: Vec<Writer> = field.owners().unnamed_writers().collect();
    if unnamed.len() != 2 {
        return Err(format!(
            "{} unnamed retired writers, not B and W",
            unnamed.len()
        ));
    }
    Ok(unnamed
        .iter()
        .filter(|writer| !asked.contains_key(writer))
        .count())
}

/// The retired writers one delivery of two records by writers that never retired reads as the
/// field's history of retired writers grows: an edit touches only the writers it names
/// (docs/spec/principles.yaml, Cost).
fn history() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match followed_retired(n, (1, false))
            .and_then(|followed| Ok(followed + delivered_retired(n)?))
        {
            Ok(count) => {
                println!(
                    "retired history: n {n}: {count} retired writers read by one delivery of 2 records and one driver landing naming 2 members and 2 statuses"
                );
                read.push(count);
            }
            Err(error) => {
                println!("retired history: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired history: RED one delivery's retired writers read grew more than 2x as the history grew from 100 to 1000"
        );
    }
    held
}

/// The retired writers one driver landing of a page reads on a field whose one retired writer
/// holds `n` queued records, at `n` 100 and 1000: a landing carries no admission the driver
/// already holds, so it reads none of the queue (docs/spec/sync/reclaim.yaml, Owners;
/// docs/spec/principles.yaml, Cost).
fn queue() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match queued_retired(n) {
            Ok(count) => {
                println!(
                    "retired queue: n {n}: {count} retired writers read by one driver landing over one retired writer's {n} queued records"
                );
                read.push(count);
            }
            Err(error) => {
                println!("retired queue: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired queue: RED one landing's retired writers read grew more than 2x as the queue grew from 100 to 1000"
        );
    }
    held
}

/// Reads of the retired writers as the driver lands one page on a field one writer wrote `n`
/// queued records under before it retired.
fn queued_retired(n: u64) -> Out<u64> {
    let field = written([
        ("twin queue 0".to_owned(), n),
        ("twin queue 1".to_owned(), 1),
    ])?;
    let queued = field.recorded().count() as u64;
    if queued != n + 1 || field.owners().retired().len() != 1 {
        return Err(format!(
            "{queued} records queued, not {}, or not one writer retired",
            n + 1
        ));
    }
    let mut held = Held::new(Writer::replica("twin queue 1"));
    held.hold(NAME);
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    let transition = Transition {
        ts: 1,
        pages: vec![(
            NAME.to_owned(),
            Page {
                row: None,
                digest: 1,
            },
        )],
        ..Transition::default()
    };
    let before = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed);
    held.land(&mut fields, transition)
        .map_err(|error| format!("the driver's landing: {error}"))?;
    Ok(storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed) - before)
}

/// The records the driver visits as a started answer waits on one admitted retired writer's `n`
/// queued records, answered one at a time, at `n` 100 and 1000: each answer resumes the wait at
/// the record that held it (docs/spec/sync/reclaim.yaml, Wait, Owners;
/// docs/spec/principles.yaml, Cost).
fn deferred() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match answered_retired(n) {
            Ok(count) => {
                println!(
                    "retired deferred: n {n}: {count} records visited answering one retired writer's {n} queued records under a waiting started answer"
                );
                read.push(count / n);
            }
            Err(error) => {
                println!("retired deferred: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired deferred: RED the records one answer visits grew more than 2x as the queue grew from 100 to 1000"
        );
    }
    held
}

/// Records the driver visits answering, one call each, the `n` queued records a retired writer
/// admitted through its last push holds while a started answer waits on them.
fn answered_retired(n: u64) -> Out<u64> {
    let retired = Writer::replica("twin deferred 0");
    let current = Writer::replica("twin deferred 1");
    let (mut driver, mut fields, counters) =
        waiting(&[(retired, n), (current, 1)], &[(retired, n)])?;
    let before = remote::HELD_VISITED.load(std::sync::atomic::Ordering::Relaxed);
    answer_each(&mut driver, &mut fields, &counters[&retired])?;
    let visited = remote::HELD_VISITED.load(std::sync::atomic::Ordering::Relaxed) - before;
    if !driver.deferring().is_empty() {
        return Err("the started answer still waits with every record answered".to_owned());
    }
    Ok(visited)
}

/// A started answer waiting on the second of two retired writers, the first admitted only after:
/// answering the second's records leaves it waiting on the first's (docs/spec/sync/reclaim.yaml,
/// Owners).
fn readmitted() -> bool {
    let first = Writer::replica("twin deferred 0");
    let second = Writer::replica("twin deferred 1");
    let current = Writer::replica("twin deferred 2");
    let held = waiting(&[(first, 1), (second, 2), (current, 1)], &[(second, 2)]).and_then(
        |(mut driver, mut fields, counters)| {
            driver
                .land(&mut fields, admitting(&[(first, NAME, 1)], Vec::new()))
                .map_err(|error| format!("the admission: {error}"))?;
            answer_each(&mut driver, &mut fields, &counters[&second])?;
            Ok(!driver.deferring().is_empty())
        },
    );
    match held {
        Ok(true) => {
            println!("retired readmitted: the started answer waits on the writer admitted after");
            true
        }
        Ok(false) => {
            println!(
                "retired readmitted: RED the started answer landed past a retired writer's admitted, unanswered record"
            );
            false
        }
        Err(error) => {
            println!("retired readmitted: RED {error}");
            false
        }
    }
}

/// How the chunks landing past a co-member's record reach the driver.
#[derive(Clone, Copy)]
enum Reached {
    /// By the answer of the device's own push.
    Answered,
    /// By a started answer the store's next writer releases.
    Heard,
    /// By that started answer, released as a push is answered.
    Both,
}

/// A list the store's writer and a co-member each added an item to, the co-member's record placed in
/// it and told landed at 2: the driver, its field, the writer's own record and the field's page.
fn beside(current: Writer) -> Out<(Held, Fields, i64, Page)> {
    let list = |items: &[&str]| {
        Value::Array(
            items
                .iter()
                .map(|item| Value::String((*item).to_owned()))
                .collect(),
        )
    };
    let writes = |writer: Writer, item: &str| -> Out<(Field, i64)> {
        let kind = sequence::Kind::List(Box::new(sequence::Kind::Value));
        let mut field = Field::seed(&kind, Some(&list(&["x"]))).map_err(held)?;
        field.write_as(writer).map_err(held)?;
        let mutation = Mutation {
            push: Some(1),
            ..Mutation::default()
        };
        let version = field.sequence();
        let written = field
            .write(&list(&["x", item]), version, (0, mutation), &mut || {
                Ok(true)
            })
            .map_err(held)?;
        Ok((field, written.ok_or("a write minted no record")?))
    };
    let member = Writer::replica("twin left member");
    let (mut field, own) = writes(current, "o")?;
    let (mut theirs, counter) = writes(member, "m")?;
    let framed = theirs
        .framed(counter)
        .map_err(held)?
        .ok_or("the co-member's record frames no rows")?;
    let rank = sequence::room::Rank {
        era: sequence::room::Era {
            successions: 0,
            removals: 0,
        },
        depth: 1,
        author: sequence::room::Author {
            account: 2,
            device: 1,
        },
        turn: 1,
        op: 0,
    };
    let principal = sequence::chunk::rank::Rank::roomed(NAME);
    let dot = field
        .place_room(member, counter, (principal, rank), (&framed, None))
        .map_err(held)?
        .ok_or("the co-member's record was not placed")?;
    let page = Page {
        row: None,
        digest: field.origin().ok_or("the seeded field names no origin")?,
    };
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    let mut driver = Held::new(current);
    driver.hold(NAME);
    driver.heard = Some((current, 1));
    driver.placed(vec![storage::PlacedHeld {
        field: NAME.to_owned(),
        dot,
        writer: member,
    }]);
    let told = storage::LeftHeld {
        field: NAME.to_owned(),
        dot,
        landed: true,
    };
    driver.left(vec![told], 2);
    Ok((driver, fields, own, page))
}

/// The co-member's records a field still shows over its chunks, its room having told the one placed
/// there landed, once chunks read past it land (docs/spec/sync/peers.yaml, Released).
fn over(reached: Reached) -> Out<usize> {
    let current = Writer::replica("twin left current");
    let next = Writer::replica("twin left next");
    let (mut driver, mut fields, own, page) = beside(current)?;
    let failed = |error: remote::RemoteError| error.to_string();
    if !matches!(reached, Reached::Heard) {
        driver
            .minted(&mut fields, NAME, own, &mut None)
            .map_err(failed)?;
        driver
            .fly(&mut fields, &[(NAME.to_owned(), own)], false)
            .map_err(failed)?;
    }
    if !matches!(reached, Reached::Answered) {
        let Chunks::Started {
            control, landing, ..
        } = started(page, Vec::new())
        else {
            return Err("no started answer".to_owned());
        };
        let chunks = Chunks::Started {
            control,
            seed: page.digest,
            seeded: None,
            page,
            writer: current,
            own: None,
            members: Vec::new(),
            status: None,
            folded: Some(own),
            landing,
        };
        let transition = Transition {
            ts: 3,
            chunks: vec![(NAME.to_owned(), chunks)],
            ..Transition::default()
        };
        driver.land(&mut fields, transition).map_err(failed)?;
        if driver.deferring() != [NAME.to_owned()] {
            return Err("the started answer does not wait on the push".to_owned());
        }
    }
    let shown = |fields: &Fields| fields.get(NAME).map_or(0, |field| field.placed().len());
    if shown(&fields) != 1 {
        return Err("the co-member's record left before its chunks landed".to_owned());
    }
    let (_, delta) = match reached {
        Reached::Answered => driver.answer(
            &mut fields,
            Answer::Ran {
                ts: 3,
                verdicts: vec![Verdict::Applied],
                chunks: vec![(
                    NAME.to_owned(),
                    Chunks::Unstarted {
                        page,
                        own: None,
                        value: None,
                    },
                )],
            },
            driver.heard,
        ),
        Reached::Heard => driver.hear(&mut fields, Some((next, 0))),
        Reached::Both => driver.answer(&mut fields, Answer::Kept, Some((next, 0))),
    }
    .map_err(failed)?;
    driver.apply(delta);
    if !driver.deferring().is_empty() {
        return Err("the started answer still waits".to_owned());
    }
    Ok(shown(&fields) + usize::from(driver.placing(NAME)))
}

/// [`over`] for each way the chunks reach the driver.
fn left() -> bool {
    let mut held = true;
    for (reached, by) in [
        (Reached::Answered, "a push's answer"),
        (Reached::Heard, "a hearing"),
        (Reached::Both, "a hearing as a push is answered"),
    ] {
        match over(reached) {
            Ok(over) => {
                let red = if over == 0 { "" } else { "RED " };
                println!(
                    "retired left: {red}{over} co-member's records over chunks landed by {by}"
                );
                held &= over == 0;
            }
            Err(error) => {
                println!("retired left: RED {by}: {error}");
                held = false;
            }
        }
    }
    held
}

type Deferred = (Held, Fields, BTreeMap<Writer, Vec<i64>>);

/// A text the writers wrote in turn, each record riding its own push, each writer but the last
/// retired, and a driver whose started answer waits on it with `admitted` admitted; with the
/// queued records of each retired writer.
fn waiting(writers: &[(Writer, u64)], admitted: &[(Writer, u64)]) -> Out<Deferred> {
    let field = pushed(writers)?;
    let owners = field.owners().clone();
    let mut counters: BTreeMap<Writer, Vec<i64>> = BTreeMap::new();
    for record in field.recorded() {
        if let Some(owner) = owners.of(record.counter) {
            counters
                .entry(owner.writer)
                .or_default()
                .push(record.counter);
        }
    }
    let (current, _) = writers
        .last()
        .copied()
        .ok_or_else(|| "no writer".to_owned())?;
    let mut driver = Held::new(current);
    driver.hold(NAME);
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    let admitted: Vec<(Writer, &str, u64)> = admitted
        .iter()
        .map(|(writer, ready)| (*writer, NAME, *ready))
        .collect();
    driver
        .land(
            &mut fields,
            admitting(
                &admitted,
                vec![(NAME.to_owned(), started(PAGE, Vec::new()))],
            ),
        )
        .map_err(|error| format!("the started answer: {error}"))?;
    if driver.deferring() != [NAME.to_owned()] {
        return Err("the started answer does not wait on a retired writer".to_owned());
    }
    Ok((driver, fields, counters))
}

const PAGE: Page = Page {
    row: None,
    digest: 1,
};

/// A text the writers wrote in turn, each record riding its own push, each writer but the last
/// retired.
fn pushed(writers: &[(Writer, u64)]) -> Out<Field> {
    let mut text = String::new();
    let mut field =
        Field::seed(&sequence::Kind::Text, Some(&Value::String(text.clone()))).map_err(held)?;
    for (writer, writes) in writers {
        field.write_as(*writer).map_err(held)?;
        for push in 1..=*writes {
            text.push('z');
            let version = field.sequence();
            let mutation = Mutation {
                push: Some(push),
                ..Mutation::default()
            };
            field
                .write(
                    &Value::String(text.clone()),
                    version,
                    (0, mutation),
                    &mut || Ok(true),
                )
                .map_err(held)?;
        }
    }
    Ok(field)
}

/// A transition admitting each writer through its push, with `chunks`.
fn admitting(admitted: &[(Writer, &str, u64)], chunks: Vec<(String, Chunks)>) -> Transition {
    Transition {
        ts: 1,
        chunks,
        status: admitted
            .iter()
            .map(|(writer, name, ready)| {
                let admission = remote::held::Admission {
                    ready: Some(*ready),
                    index: None,
                    next: None,
                    sealed: false,
                };
                (*writer, (*name).to_owned(), None, admission)
            })
            .collect(),
        ..Transition::default()
    }
}

/// Mints, calls and answers each record in its own call.
fn answer_each(driver: &mut Held, fields: &mut Fields, counters: &[i64]) -> Out<()> {
    let mut cursor = None;
    for counter in counters {
        driver
            .minted(fields, NAME, *counter, &mut cursor)
            .map_err(|error| format!("the mint: {error}"))?;
        driver
            .fly(fields, &[(NAME.to_owned(), *counter)], false)
            .map_err(|error| format!("the call: {error}"))?;
        let (_, delta) = driver
            .answer(
                fields,
                Answer::Ran {
                    ts: 2,
                    verdicts: vec![Verdict::Applied],
                    chunks: Vec::new(),
                },
                driver.heard,
            )
            .map_err(|error| format!("the answer: {error}"))?;
        driver.apply(delta);
    }
    Ok(())
}

/// The records and waits the driver visits as one transition admits `n` retired writers, one in
/// each of `n` fields whose started answer waits on another retired writer, at `n` 100 and 1000:
/// each wait resumes its scan from the start once a batch grows an admission, not once per
/// admission (docs/spec/sync/reclaim.yaml, Owners; docs/spec/principles.yaml, Cost).
fn readmissions() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match admitted_across(n) {
            Ok(count) => {
                println!(
                    "retired readmissions: n {n}: {count} records and waits visited admitting {n} retired writers over {n} waiting fields"
                );
                read.push(count / n);
            }
            Err(error) => {
                println!("retired readmissions: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired readmissions: RED the visits one admission costs grew more than 2x as writers and fields grew from 100 to 1000"
        );
    }
    held
}

/// Visits as one transition admits, in each of `n` fields waiting on a shared admitted retired
/// writer, the field's own earlier retired writer.
fn admitted_across(n: u64) -> Out<u64> {
    let shared = Writer::replica("twin across shared");
    let current = Writer::replica("twin across current");
    let mut driver = Held::new(current);
    let mut fields = Fields::new();
    let mut waits = Vec::new();
    let mut late = Vec::new();
    for at in 0..n {
        let name = format!("twin across {at}");
        let own = Writer::replica(&name);
        fields.insert(
            name.clone(),
            pushed(&[(own, 1), (shared, 1), (current, 1)])?,
        );
        driver.hold(&name);
        waits.push((name.clone(), started(PAGE, Vec::new())));
        late.push((own, name));
    }
    let names: Vec<(Writer, &str, u64)> = late
        .iter()
        .map(|(_, name)| (shared, name.as_str(), 1))
        .collect();
    driver
        .land(&mut fields, admitting(&names, waits))
        .map_err(|error| format!("the started answers: {error}"))?;
    if driver.deferring().len() as u64 != n {
        return Err("a started answer does not wait on the shared writer".to_owned());
    }
    let own: Vec<(Writer, &str, u64)> = late
        .iter()
        .map(|(writer, name)| (*writer, name.as_str(), 1))
        .collect();
    let before = remote::HELD_VISITED.load(std::sync::atomic::Ordering::Relaxed);
    driver
        .land(&mut fields, admitting(&own, Vec::new()))
        .map_err(|error| format!("the admissions: {error}"))?;
    let visited = remote::HELD_VISITED.load(std::sync::atomic::Ordering::Relaxed) - before;
    if driver.deferring().len() as u64 != n {
        return Err("a started answer stopped waiting".to_owned());
    }
    Ok(visited)
}

/// The records the driver visits as `n` retired writers, one queued record each, are admitted
/// one a transition from the last to the first while a started answer waits, at `n` 100 and
/// 1000: each admission resumes the wait at the admitted writer's records, never the field's
/// first (docs/spec/sync/reclaim.yaml, Owners; docs/spec/principles.yaml, Cost).
fn reversed() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match admitted_reversed(n) {
            Ok(count) => {
                println!(
                    "retired reversed: n {n}: {count} records visited admitting {n} retired writers one a transition, last first"
                );
                read.push(count / n);
            }
            Err(error) => {
                println!("retired reversed: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired reversed: RED the records one admission visits grew more than 2x as the retired writers grew from 100 to 1000"
        );
    }
    held
}

/// Visits as each of the first `n - 1` of `n` retired writers is admitted in its own transition,
/// from the last to the first, while a started answer waits on the last.
fn admitted_reversed(n: u64) -> Out<u64> {
    let mut writers: Vec<(Writer, u64)> = (0..n)
        .map(|at| (Writer::replica(&format!("twin reversed {at}")), 1))
        .collect();
    let last = writers.last().map(|(writer, _)| *writer);
    writers.push((Writer::replica("twin reversed current"), 1));
    let last = last.ok_or_else(|| "no retired writer".to_owned())?;
    let (mut driver, mut fields, _) = waiting(&writers, &[(last, 1)])?;
    let before = remote::HELD_VISITED.load(std::sync::atomic::Ordering::Relaxed);
    for (writer, _) in writers.iter().take(writers.len() - 2).rev() {
        driver
            .land(&mut fields, admitting(&[(*writer, NAME, 1)], Vec::new()))
            .map_err(|error| format!("the admission: {error}"))?;
    }
    let visited = remote::HELD_VISITED.load(std::sync::atomic::Ordering::Relaxed) - before;
    if driver.deferring() != [NAME.to_owned()] {
        return Err("the started answer stopped waiting".to_owned());
    }
    Ok(visited)
}

/// The pieces and records one retired writer's naming reads as the text it is named in grows from
/// 100 to 1000 characters a named writer typed, each before the last: a naming reads only the
/// cells keyed under an unnamed writer (docs/spec/sync/peers.yaml, Indexed;
/// docs/spec/principles.yaml, Cost).
fn text() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match named_in(n) {
            Ok(count) => {
                println!(
                    "retired text: n {n}: {count} pieces and records read naming one retired writer in a text of {n} characters"
                );
                read.push(count);
            }
            Err(error) => {
                println!("retired text: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired text: RED one naming's pieces and records read grew more than 2x as the text grew from 100 to 1000"
        );
    }
    held
}

/// Reads as one record naming the retired writer that typed one character lands on a text another
/// writer, named, then typed `n` characters into, each before the last, their records answered.
fn named_in(n: u64) -> Out<u64> {
    let mut field =
        Field::seed(&sequence::Kind::Text, Some(&Value::String(String::new()))).map_err(held)?;
    let mut text = String::new();
    for (writer, typed, index) in [("twin named 0", 1, None), ("twin named 1", n, Some(2))] {
        let writer = Writer::replica(writer);
        field.write_as(writer).map_err(held)?;
        if let Some(index) = index {
            field.named_as(writer, index).map_err(held)?;
        }
        for at in 0..typed {
            text.insert(0, if at % 2 == 0 { 'x' } else { 'y' });
            let version = field.sequence();
            field
                .write(
                    &Value::String(text.clone()),
                    version,
                    (0, Mutation::default()),
                    &mut || Ok(true),
                )
                .map_err(held)?;
        }
    }
    let counters: Vec<i64> = field.recorded().map(|record| record.counter).collect();
    for counter in counters {
        field
            .forget(storage::held::Dot::own(counter))
            .map_err(held)?;
    }
    if field.owners().unnamed_writers().count() != 1 {
        return Err("not one retired writer unnamed".to_owned());
    }
    let records = [Landed {
        writer: Writer::replica("twin named 0"),
        index: 1,
        counter: 1,
        edits: Vec::new(),
        rank: None,
    }];
    let Field::Text(chars) = &mut field else {
        return Err("a text seeded another kind".to_owned());
    };
    let before = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed);
    chars
        .followed(
            &[Answered {
                records: &records,
                entries: &[],
                version: 1,
            }],
            None,
        )
        .map_err(held)?;
    let read = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed) - before;
    if field.owners().unnamed_writers().count() != 0 {
        return Err("the retired writer stays unnamed".to_owned());
    }
    Ok(read)
}

/// The pieces and records `n` retired writers' namings read, one a delivery, as `n` grows from 100
/// to 1000 writers that each typed one character: a naming reads only its writer's cells
/// (docs/spec/sync/peers.yaml, Indexed; docs/spec/principles.yaml, Cost).
fn texts() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match named_each(n) {
            Ok(count) => {
                println!(
                    "retired texts: n {n}: {count} pieces and records read naming {n} retired writers one at a time, each of one character"
                );
                read.push(count / n);
            }
            Err(error) => {
                println!("retired texts: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired texts: RED one naming's pieces and records read grew more than 2x as the unnamed writers grew from 100 to 1000"
        );
    }
    held
}

/// The retired writers `n` laid chunks naming none of them read beside `n` unnamed retired writers:
/// a laying looks up only the ties its chunks name (docs/spec/sync/reclaim.yaml, Owners;
/// docs/spec/principles.yaml, Cost).
fn ties() -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match laid_beside(n) {
            Ok(count) => {
                println!(
                    "retired ties: n {n}: {count} retired writers read laying {n} chunks naming none of {n} unnamed retired writers"
                );
                read.push(count / n);
            }
            Err(error) => {
                println!("retired ties: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!(
            "retired ties: RED one laying's retired writers read grew more than 2x as the unnamed writers grew from 100 to 1000"
        );
    }
    held
}

fn laid_beside(n: u64) -> Out<u64> {
    let mut field = unnamed_field(n)?;
    let Field::Text(chars) = &mut field else {
        return Err("a text seeded another kind".to_owned());
    };
    let before = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed);
    for _ in 0..n {
        chars.name_ties(&[]).map_err(held)?;
    }
    let read = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed) - before;
    if field.owners().unnamed_writers().count() as u64 != n {
        return Err("a retired writer was named".to_owned());
    }
    Ok(read)
}

/// A text field `n` retired unnamed writers typed one character each into, before a named one.
fn unnamed_field(n: u64) -> Out<Field> {
    let mut field =
        Field::seed(&sequence::Kind::Text, Some(&Value::String(String::new()))).map_err(held)?;
    let mut text = String::new();
    let last = Writer::replica("twin named last");
    for at in 0..n {
        field
            .write_as(Writer::replica(&format!("twin unnamed {at}")))
            .map_err(held)?;
        text.insert(0, 'x');
        let version = field.sequence();
        field
            .write(
                &Value::String(text.clone()),
                version,
                (0, Mutation::default()),
                &mut || Ok(true),
            )
            .map_err(held)?;
    }
    field.write_as(last).map_err(held)?;
    field.named_as(last, 1).map_err(held)?;
    if field.owners().unnamed_writers().count() as u64 != n {
        return Err("not every retired writer unnamed".to_owned());
    }
    Ok(field)
}

/// Reads as `n` records, each naming one of the `n` retired writers that typed one character each,
/// land one a delivery, their records held.
fn named_each(n: u64) -> Out<u64> {
    let mut field = unnamed_field(n)?;
    let unnamed: Vec<Writer> = (0..n)
        .map(|at| Writer::replica(&format!("twin unnamed {at}")))
        .collect();
    let counters: Vec<i64> = field.recorded().map(|record| record.counter).collect();
    let Field::Text(chars) = &mut field else {
        return Err("a text seeded another kind".to_owned());
    };
    let before = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed);
    for (at, (writer, counter)) in unnamed.iter().zip(&counters).enumerate() {
        let records = [Landed {
            writer: *writer,
            index: u32::try_from(at).map_err(|error| error.to_string())? + 10,
            counter: *counter,
            edits: Vec::new(),
            rank: None,
        }];
        chars
            .followed(
                &[Answered {
                    records: &records,
                    entries: &[],
                    version: 1,
                }],
                None,
            )
            .map_err(held)?;
    }
    let read = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed) - before;
    if field.owners().unnamed_writers().count() != 0 {
        return Err("a retired writer stays unnamed".to_owned());
    }
    Ok(read)
}

/// A started answer of no folds by another writer naming `members`.
fn started(page: Page, members: Vec<remote::held::Named>) -> Chunks {
    Chunks::Started {
        control: Version {
            counter: 1,
            nonce: 1,
        },
        seed: 1,
        seeded: None,
        page,
        writer: Writer::replica("twin other 1"),
        own: None,
        members,
        status: None,
        folded: None,
        landing: Delivery::Folds(Vec::new()),
    }
}

/// A text field `n + 1` writers wrote in turn, each but the last retired.
fn retired_field(n: u64) -> Out<Field> {
    written((0..=n).map(|at| (format!("twin retired {at}"), 1)))
}

/// A text field the writers wrote in turn, each its count of records, each but the last retired.
fn written(writers: impl IntoIterator<Item = (String, u64)>) -> Out<Field> {
    let mut text = String::from("a");
    let mut field =
        Field::seed(&sequence::Kind::Text, Some(&Value::String(text.clone()))).map_err(held)?;
    for (writer, writes) in writers {
        field.write_as(Writer::replica(&writer)).map_err(held)?;
        for _ in 0..writes {
            text.push('z');
            let version = field.sequence();
            field
                .write(
                    &Value::String(text.clone()),
                    version,
                    (0, Mutation::default()),
                    &mut || Ok(true),
                )
                .map_err(held)?;
        }
    }
    Ok(field)
}

/// Reads of the retired writers as the driver lands one started answer of no folds on a field `n`
/// writers retired from, their records gone so none stays queued, naming a
/// retired member and another, each with its ready status and no index, so no retired writer is
/// named (docs/spec/sync/link.yaml, Folded;
/// docs/spec/sync/reclaim.yaml, Owners).
fn delivered_retired(n: u64) -> Out<u64> {
    let mut field = retired_field(n)?;
    let counters: Vec<i64> = field.recorded().map(|record| record.counter).collect();
    for counter in counters {
        field
            .forget(storage::held::Dot::own(counter))
            .map_err(held)?;
    }
    if field.recorded().next().is_some() || field.owners().retired().len() as u64 != n {
        return Err("the retired writers' records stay queued, or their writers left".to_owned());
    }
    let mut held = Held::new(Writer::replica(&format!("twin retired {n}")));
    held.hold(NAME);
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    let named = [
        Writer::replica("twin retired 0"),
        Writer::replica("twin other 0"),
    ];
    let admission = remote::held::Admission {
        ready: Some(1),
        index: None,
        next: None,
        sealed: false,
    };
    let page = Page {
        row: None,
        digest: 1,
    };
    let transition = Transition {
        ts: 1,
        pages: vec![(NAME.to_owned(), page)],
        chunks: vec![(
            NAME.to_owned(),
            started(
                page,
                named
                    .iter()
                    .map(|writer| remote::held::Named {
                        writer: value::Hex::encode(&writer.0),
                        status: None,
                        admission,
                        folded: None,
                    })
                    .collect(),
            ),
        )],
        status: named
            .iter()
            .map(|writer| (*writer, NAME.to_owned(), None, admission))
            .collect(),
        ..Transition::default()
    };
    let before = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed);
    held.land(&mut fields, transition)
        .map_err(|error| format!("the driver's landing: {error}"))?;
    Ok(storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed) - before)
}

/// Reads of the retired writers as `pairs` pairs of records land on a field `n` writers retired
/// from: with `named`, each pair's first record is a retired writer's, naming it, else neither is.
fn followed_retired(n: u64, (pairs, named): (u64, bool)) -> Out<u64> {
    let mut field = retired_field(n)?;
    let unnamed = field.owners().unnamed_writers().count() as u64;
    if unnamed != n {
        return Err(format!("{unnamed} retired writers unnamed, not {n}"));
    }
    let records = (0..2 * pairs)
        .map(|at| {
            let writer = if named && at % 2 == 0 {
                format!("twin retired {}", at / 2)
            } else {
                format!("twin other {at}")
            };
            Ok(Landed {
                writer: Writer::replica(&writer),
                index: u32::try_from(n + 1 + at).map_err(|error| error.to_string())?,
                counter: i64::try_from(at + 1).map_err(|error| error.to_string())?,
                edits: Vec::new(),
                rank: None,
            })
        })
        .collect::<Out<Vec<Landed>>>()?;
    let Field::Text(chars) = &mut field else {
        return Err("a text seeded another kind".to_owned());
    };
    let before = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed);
    chars
        .followed(
            &[Answered {
                records: &records,
                entries: &[],
                version: 1,
            }],
            None,
        )
        .map_err(held)?;
    let read = storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed) - before;
    let unnamed = field.owners().unnamed_writers().count() as u64;
    let left = if named { n - pairs } else { n };
    if unnamed != left {
        return Err(format!(
            "{unnamed} retired writers left unnamed, not {left}"
        ));
    }
    Ok(read)
}

/// `bench-store twin growth|tails|copies|ahead|retired`: the device side of `--race oracle`'s growth sweep.
pub fn run(args: &[String]) -> ExitCode {
    bench_trace::phased();
    if args.first().map(String::as_str) == Some("vectors") {
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(1, 1), number(2, 100));
        for seed in from..from.saturating_add(count) {
            if let Some(failure) = vectors::seeded(seed) {
                println!("twin vectors: RED seed {seed}: {failure}");
                return ExitCode::FAILURE;
            }
        }
        println!("twin vectors: {count} seeds held to the reference");
        return ExitCode::SUCCESS;
    }
    let mut model = match Model::open() {
        Ok(model) => model,
        Err(error) => {
            eprintln!("twin: {error}");
            return ExitCode::FAILURE;
        }
    };
    let kind = args.get(1).map(String::as_str);
    let ran = match args.first().map(String::as_str) {
        Some("growth") => growth::sweep(&mut model, kind, args.get(2).map(String::as_str)),
        Some("copies") => copies(&mut model),
        Some("ahead") => ahead(&mut model),
        Some("retired") => retired(),
        Some("lent") => lent(),
        Some("pending") => pending::rows(),
        Some("tails") => growth::tails(
            &mut model,
            kind,
            args.get(2).and_then(|n| n.parse().ok()).unwrap_or(200),
        ),
        _ => {
            eprintln!(
                "usage: bench-store twin growth [kind] [axis] | tails [kind] [rounds] | copies | ahead | retired | pending | vectors [from] [count]"
            );
            return ExitCode::FAILURE;
        }
    };
    if ran {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
