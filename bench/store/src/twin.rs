//! `bench-store twin [count] [from] [all]` (the histories, then the growth sweep, `twin/growth.rs`),
//! `twin growth [kind] [axis]`, `twin seed <n> [size]`, `twin replay '<json>'`: the
//! whole-system oracle's device side (`twin pairs`, `twin rekey` and `twin repointed`: the
//! hand-built re-keys of `twin/pairs.rs`; `twin removed`: a held field's removal, `twin/removed.rs`; `twin raw`: a held field raw and back after a re-key, `twin/raw.rs`; `twin followed`: an `_id` a read gave
//! written after a rename of its writer, `twin/followed.rs`; `twin sealed`: a retired writer sealed
//! while a field log owes its row, `twin/sealed.rs`; `twin declared`: the argument a push names
//! for each field a call declaring one wrote, `twin/declared.rs`; `twin settled`: a held field
//! refiled with its row when the row's insert settles, `twin/settled.rs`; `twin archived`: a refused
//! held record's archive, `twin/archived.rs`; `twin shown [from] [count]`: each seed's drawn
//! field-log case alone, `twin/shown.rs`, which every history also runs; `twin paged [from] [count]`:
//! each seed's field landing over several feed pages with local writes between them alone,
//! `twin/paged.rs`, which every history also runs; `twin paged growth [writes] [backlog]`: a
//! write's fold work while that backlog waits unrendered, at it and ten times it; `twin drain [keystrokes] [prefill] [seed]`: the product check `drain-text`
//! hand built in `twin/drain.rs`; `twin inserts [inserts]`: the product check `inserts` over a list or tree nested in an object and a list of objects, `twin/inserts.rs`; `twin rekeyed [from] [count]`: each seed's drawn case of it alone, which every history also runs; `twin unlanded [from] [count]`: each seed's own record answered over another writer's unlanded records, `twin/unlanded.rs`, which every history also runs; `twin row [from] [count]`: each seed's row of two fields landing through separate feed pages, one state after each, `twin/row.rs`, which every history also runs; `twin rooms [from] [count]`, `twin rooms probes [probe]`: two principals' devices sharing one audience over simulated peer links, each end held to plain Convex, `twin/rooms.rs`, whose seeds and probes every run also runs under the device's own room rule). A history (`twin/history.rs`, the TypeScript oracle's draw
//! and replay JSON, `packages/embedded/bench/oracle`) runs against the device's real held state:
//! each device a held field of `crates/storage` (`storage::held::Field`: seeded from the row,
//! written whole, keyed, landed, re-keyed) stored in its own store under
//! `$TMPDIR/device-harness/twin/` after every step, and the replication driver's held state
//! (`remote::held::Held`: the wait on a chunk answer, the mint, the call, its answer, every
//! transition), driven sans-I/O with every timestamp the twin's own count, so a seed decides the
//! run. The deployment is the stand-in `twin/deployment.rs` names.
//!
//! After every step the reads are held to the Lean token model (`twin/model.rs`): a device's view
//! after each of its steps is the model at its last landing with its own unsettled writes
//! applied (docs/spec/fields/log.yaml, Unlanded; docs/spec/principles.yaml, `Deterministic`), and
//! the row after a settle is the model. A crash drops the store unclosed and opens it again, a
//! reopen closes it first: every record not yet settled is still held, the unsent ones the
//! outbox's (its push lane walks them again), and the view is the one stored. The power cut is
//! the store's (`lean/Embedded/Cut.lean`, `fresh`): a close is a fence that clears the store's
//! marker, and the first send after an open is the store's arming, a fence that sets it
//! (docs/spec/storage/durability.md, Marker); a power cut takes the store back to what its last
//! fence synced, and the device's view back to its view then (docs/spec/storage/durability.md,
//! Commit). A store that opens with its marker set, after a cut or a crash, draws a fresh
//! replica before anything is written, and the device takes a fresh writer with it, its retired
//! writer's records going first as they stand under it (docs/spec/sync/reclaim.yaml, Fresh,
//! Owners), so a record the deployment admitted since the fence is the deployment's and none is
//! answered `taken`. At the end every
//! device comes online, pushes, the field settles and each lands: every write is folded or
//! refused with a typed code (docs/spec/principles.yaml, `NoLoss`), none `EMBEDDED_INVARIANT`.
//!
//! The twin runs every kind the TypeScript oracle draws: a text (held as `storage::held::Chars`,
//! keyed at mint), a list, a tree, a map, and an object (a map of a text, a list, a tree and a
//! nested map with a text of its own: several containers a field), and two of its own: a rich
//! text and a paper (a rich title, blocks naming their rows by `ref`, plain keys). A paper's
//! replayed handler names each row its record minted by the id the deployment files it under,
//! answered replaced (docs/spec/storage/ids.md, Named). A write's replayed handler is
//! drawn as the TypeScript oracle draws it, so a push is answered applied, replaced (its handler
//! wrote more, the deployment's correction in the chunks the answer carries, the view it showed
//! kept as a revision: docs/spec/mutations/revisions.yaml, Archive) or retracted (its
//! handler kept what it read, the record out of the view at once; docs/spec/fields/log.yaml,
//! Prepared). A failure is shrunk as the TypeScript shrinker does: devices, the seed's size, each
//! write's handler drawn plain, then steps by halves.

mod archived;
mod burst;
mod declared;
mod deployment;
mod drain;
mod followed;
mod growth;
mod history;
mod ids;
mod inserts;
mod model;
mod paged;
mod pairs;
mod raw;
mod read;
mod removed;
mod rooms;
mod row;
mod sealed;
mod settled;
mod shown;
mod spread;
mod unlanded;
mod values;
mod window;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use remote::held::{
    Answer, Chunks, Code, Delivery, Fields, Held, Page, Resumed, Settled, Transition, Verdict,
};
use sequence::Writer;
use serde_json::Value as Json;
use storage::held::{Field, Mutation, Phase};
use storage::{EmbeddedStore, FieldAt, StoreSchema};
use value::Value;

use deployment::{Deployment, Ran as Wrote, held};
use history::{Handler, History, SIZES, Step};
use model::Model;
use values::{By, Intent, Tokens, hosted, observe, shown};

type Out<T> = Result<T, String>;

/// The status each writer of a placed record answers, and the writers read, by their authors'
/// places.
type Statuses = (Vec<(Writer, remote::held::Admission)>, Vec<(u32, Writer)>);

const NAME: &str = "body";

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
        }
    }

    /// The Lean model's kind it is held to.
    const fn model(self) -> &'static str {
        match self {
            Self::Rich => "text",
            Self::Paper => "object",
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

    /// Its class: its check, where it was read, and what differed, without the tokens
    /// (`main.ts`, `shape`).
    fn shape(&self, unstarted: bool) -> String {
        let (place, what) = self
            .message
            .split_once(": ")
            .unwrap_or((self.message.as_str(), ""));
        let what = erase(what);
        format!(
            "{}{} | {place} | {}",
            if unstarted { "unstarted " } else { "" },
            self.check,
            what.chars().take(60).collect::<String>()
        )
    }
}

/// The failure classes `reds.json` lists (a device row naming a `class`, the seed it stood at and
/// its owner): a listed class is reported, not failed; an unlisted class fails, and so does a
/// listed one whose seed ran without it. The classes of the rooms world (`rooms/`) name
/// themselves `rooms product ...`.
struct Classes {
    rows: Vec<(String, u32, String)>,
}

impl Classes {
    fn decode(input: &str, rooms: bool) -> Option<Self> {
        let rows = serde_json::from_str::<Json>(input).ok()?;
        let text = |row: &Json, key: &str| row.get(key)?.as_str().map(str::to_owned);
        let rows = rows
            .as_array()?
            .iter()
            .filter(|row| {
                row.get("side").and_then(Json::as_str) == Some("device")
                    && row
                        .get("class")
                        .and_then(Json::as_str)
                        .is_some_and(|class| class.starts_with("rooms ") == rooms)
            })
            .map(|row| {
                Some((
                    text(row, "class")?,
                    u32::try_from(row.get("seed")?.as_u64()?).ok()?,
                    text(row, "owner")?,
                ))
            })
            .collect::<Option<_>>()?;
        Some(Self { rows })
    }

    fn owner(&self, key: &str) -> Option<&str> {
        self.rows
            .iter()
            .find(|(class, _, _)| class == key)
            .map(|(_, _, owner)| owner.as_str())
    }
}

/// `main.ts`'s erasure: quoted tokens to `_`, numbers to `#`, runs of `_` joined, counts of
/// tokens folded.
fn erase(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len());
    let mut inside = false;
    for c in text.chars() {
        if c == '"' {
            if !inside {
                quoted.push('_');
            }
            inside = !inside;
        } else if !inside {
            quoted.push(c);
        }
    }
    let mut numbered = String::with_capacity(quoted.len());
    let mut digit = false;
    for c in quoted.chars() {
        if c.is_ascii_digit() {
            if !digit {
                numbered.push('#');
            }
            digit = true;
        } else {
            numbered.push(c);
            digit = false;
        }
    }
    let mut joined = numbered;
    while joined.contains("_, _") {
        joined = joined.replace("_, _", "_");
    }
    let mut out = joined.replace(", ...", "");
    for letter in 'a'..='z' {
        out = out.replace(&format!("{letter}# token(s)"), "tokens");
    }
    out.replace("# token(s)", "tokens")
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
    /// Drawn fresh at its write, as a record's seed is at its mint: no cut takes it back.
    seed: u64,
    intent: Intent,
    refuse: bool,
    handler: Handler,
    /// The deployment's version whose commit folded it.
    folded: Option<u32>,
    fate: Fate,
    /// A refusal the model does not apply it past, none where it applies.
    excused: Option<Excused>,
    /// The stamp its frame took at its first send, 0 while none went
    /// (docs/spec/sync/peers.yaml, Stamp), and its device's place in the session it was written
    /// in.
    stamp: u64,
    place: Option<u32>,
}

/// Another member's record a frame placed on a device (docs/spec/sync/peers.yaml, Placed): its
/// author's device and place, its counter, writer, stamp and words as its frame carried them,
/// and whether a status of its author let it into the view (Released).
#[derive(Clone)]
struct Placed {
    author: usize,
    place: u32,
    counter: i64,
    writer: Writer,
    stamp: u64,
    words: String,
    shown: bool,
    /// A status at the version the view stood on showed it committed: it left pending.
    released: bool,
}

/// A frame on the wire: its author's device, place and writer, its record's counter, stamp,
/// seed, rows and words, and the deployment's version when it went.
struct Wired {
    author: usize,
    place: u32,
    writer: Writer,
    counter: i64,
    stamp: u64,
    seed: u64,
    sent: u32,
    rows: Vec<u8>,
    words: String,
}

/// What a status of a writer reads (docs/spec/sync/peers.yaml, Released;
/// docs/spec/sync/reclaim.yaml, Sealed): the version each writer's record was committed at, by
/// the writer and its counter, and the version each retired writer was sealed at.
#[derive(Default)]
struct Commits {
    committed: BTreeMap<(Writer, i64), u32>,
    sealed: BTreeMap<Writer, u32>,
}

impl Commits {
    /// The version a status read first shows `writer`'s record `counter` decided at: its own
    /// admission, or, where none ran, its writer's seal, after which nothing of it is admitted.
    fn decided(&self, writer: Writer, counter: i64) -> Option<u32> {
        self.committed
            .get(&(writer, counter))
            .or_else(|| self.sealed.get(&writer))
            .copied()
    }
}

/// The principal every member of the twin's session is, and the chain its frames go out at.
const PRINCIPAL: [u8; sequence::chunk::rank::PRINCIPAL] = [7; sequence::chunk::rank::PRINCIPAL];
const CHAIN: [u8; sequence::chunk::rank::CHAIN] = [0; sequence::chunk::rank::CHAIN];
/// The place a device's own records rank under outside a session (`Containers::rank`).
const ALONE: u32 = u32::MAX;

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
    /// Its place in a peer session, none outside one.
    session: Option<u32>,
    /// The records other members' frames placed here, and the writers, by their authors'
    /// places, whose status it read since its store opened: each writer of an author is decided
    /// through its own status (docs/spec/sync/peers.yaml, Indexed, Released).
    placed: Vec<Placed>,
    statused: BTreeSet<(u32, Writer)>,
    /// The frames of the wire, by index, it took: a power cut takes back those its fence did not
    /// keep.
    delivered: BTreeSet<usize>,
    /// docs/spec/fields/conflicts.yaml, Front: the version of the push answer that registered
    /// the store, the first that settled a record, and whether a landing at or past it took up
    /// the field's chunks since, which opens the gate a frame of a held field of any kind but a
    /// text waits on; both kept in the store, so a reopen keeps them.
    registered: Option<u32>,
    gate: bool,
    /// What its last fence synced of what the twin keeps beside the store, which a power cut
    /// takes it back to.
    fenced: Option<Fenced>,
}

#[derive(Clone)]
struct Fenced {
    records: Vec<Kept>,
    archived: BTreeSet<i64>,
    at: u32,
    placed: Vec<Placed>,
    delivered: BTreeSet<usize>,
    registered: Option<u32>,
    gate: bool,
    writer: Writer,
    index: u32,
    replica: [u8; 16],
}

/// A call the deployment committed, its answer held on the wire: what the device lands, and what
/// the deployment's state was at the commit, which the device's view stands on once it does.
struct Flight {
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
    /// The places of the authors whose status its chunks answered.
    heard: Vec<(u32, Writer)>,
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

fn at() -> FieldAt<'static> {
    FieldAt::new("notes", "notes|row", NAME)
}

/// The store's files at `db`: its pool's slots, its outbox and its lease, each named from it.
fn files(db: &str) -> Out<Vec<PathBuf>> {
    let path = std::path::Path::new(db);
    let dir = path.parent().ok_or("a store with no directory")?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("a store with no name")?;
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let file = entry.file_name();
        let named = file.to_str().is_some_and(|file| {
            file.starts_with(name) && !file.ends_with(".fenced") && entry.path().is_file()
        });
        if named {
            files.push(entry.path());
        }
    }
    Ok(files)
}

/// The store at `db`, its `opens`th open seeding its entropy apart, so a fresh replica it draws
/// is not the one an earlier open drew.
fn opened(db: &str, opens: u8) -> Out<EmbeddedStore> {
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = EmbeddedStore::open(db, "", "identity", [opens; 32], bench_trace::KEY, now)
        .map_err(held)?;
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
    fn new(kind: &sequence::Kind, row: &Value, index: u32, dir: &std::path::Path) -> Out<Self> {
        let writer = Writer::replica(&format!("twin device {index}"));
        let mut field = Field::seed(kind, Some(row), NAME).map_err(held)?;
        field.write_as(writer).map_err(held)?;
        let mut held = Held::new(writer);
        held.hold(NAME);
        let mut fields = Fields::new();
        fields.insert(NAME.to_owned(), field);
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let db = dir
            .join(format!("device{index}.db"))
            .to_string_lossy()
            .into_owned();
        let store = opened(&db, 0)?;
        let replica = store.replica().id().map_err(|error| error.to_string())?;
        let mut device = Self {
            index,
            writer,
            indexes: vec![(writer, index)],
            replica,
            opens: 0,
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
            session: None,
            placed: Vec::new(),
            statused: BTreeSet::new(),
            delivered: BTreeSet::new(),
            registered: None,
            gate: false,
            fenced: None,
        };
        device.persist()?;
        Ok(device)
    }

    /// It read the status of the writers at `places` at `version`: their placed records enter
    /// the view, and those committed by then leave pending (docs/spec/sync/peers.yaml,
    /// Released).
    fn heard(&mut self, places: &[(u32, Writer)], version: u32, commits: &Commits) {
        for placed in &mut self.placed {
            if !places.contains(&(placed.place, placed.writer)) {
                continue;
            }
            placed.shown = true;
            if commits
                .decided(placed.writer, placed.counter)
                .is_some_and(|at| at <= version)
            {
                placed.released = true;
            }
        }
        self.statused.extend(places.iter().copied());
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
        let front = self
            .records
            .iter()
            .filter(|kept| kept.fate == Fate::Unsent)
            .map(|kept| kept.counter)
            .min()
            .unwrap_or(next);
        let writer = self
            .fields
            .get(NAME)
            .and_then(|field| field.writer_of(front))
            .unwrap_or(self.writer);
        (writer, u64::try_from(front).unwrap_or_default())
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
    /// born from, once it started.
    fn foreign(&mut self, first: Option<u128>) -> Out<bool> {
        Ok(match first {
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

    /// docs/spec/storage/durability.md, Marker: the store arms before a send, whether it fenced.
    fn arm(&mut self) -> Out<bool> {
        let store = self.store.as_ref().ok_or("no store")?;
        store.replica().arm().map_err(held)
    }

    /// A fence: the store's files as a power cut keeps them, and what the twin keeps beside.
    fn fence(&mut self) -> Out<()> {
        let kept = PathBuf::from(format!("{}.fenced", self.db));
        std::fs::remove_dir_all(&kept).ok();
        std::fs::create_dir_all(&kept).map_err(|error| error.to_string())?;
        for file in files(&self.db)? {
            let name = file.file_name().ok_or("a store file with no name")?;
            std::fs::copy(&file, kept.join(name)).map_err(|error| error.to_string())?;
        }
        self.fenced = Some(Fenced {
            records: self.records.clone(),
            archived: self.archived.clone(),
            at: self.at,
            placed: self.placed.clone(),
            delivered: self.delivered.clone(),
            registered: self.registered,
            gate: self.gate,
            writer: self.writer,
            index: self.index,
            replica: self.replica,
        });
        Ok(())
    }

    /// The device loses power: its store is what its last fence synced, a call on the wire lost
    /// with its answer; it opens again with `fresh` where its marker was set.
    fn cut(&mut self) -> Out<()> {
        let fenced = self.fenced.clone().ok_or("a cut before any fence")?;
        drop(self.store.take());
        self.flight = None;
        for file in files(&self.db)? {
            std::fs::remove_file(file).map_err(|error| error.to_string())?;
        }
        let kept = PathBuf::from(format!("{}.fenced", self.db));
        let dir = kept.parent().ok_or("a store with no directory")?;
        for entry in std::fs::read_dir(&kept).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            std::fs::copy(entry.path(), dir.join(entry.file_name()))
                .map_err(|error| error.to_string())?;
        }
        self.records = fenced.records;
        self.archived = fenced.archived;
        self.at = fenced.at;
        self.placed = fenced.placed;
        self.delivered = fenced.delivered;
        self.registered = fenced.registered;
        self.gate = fenced.gate;
        self.writer = fenced.writer;
        self.index = fenced.index;
        self.replica = fenced.replica;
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
                store.close().map_err(held)?;
            }
            drop(store);
        }
        self.fields.clear();
        self.opens = self.opens.wrapping_add(1);
        let store = opened(&self.db, self.opens)?;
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
        let mut field = Field::open(kind, &stored, PRINCIPAL).map_err(held)?;
        field.name(self.session).map_err(held)?;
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
                    answered: record.stage.phase() == Phase::Sent,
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
        let mut driver = Held::resume(self.writer, &resumed);
        driver.hold(NAME);
        for counter in &queue {
            driver.author(NAME, *counter, 0);
        }
        driver.placed(
            field
                .placed()
                .into_iter()
                .map(|(author, dot, writer, frame, push)| storage::PlacedHeld {
                    field: NAME.to_owned(),
                    author,
                    dot,
                    writer,
                    record: push,
                    frame,
                })
                .collect(),
        );
        self.statused.clear();
        self.held = driver;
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
    /// The session's Lamport clock, the frames sent, and the version each device's record was
    /// committed at, which a member's status of its author reads.
    clock: u64,
    wire: Vec<Wired>,
    commits: Commits,
    /// Frames delivered, placed, delivered again and placed nothing, pushes held on a placed
    /// record, sends a shut gate held, frames at a place and counter another writer's frame
    /// holds, placed records of a retired writer and those still pending at the end, and the
    /// retired writers a call named sealed.
    frames: [u64; 9],
    /// The next write's seed, and the seeds of the records the model's row applied.
    seeds: u64,
    applied: BTreeSet<u64>,
    /// The model row's floors by name (docs/spec/fields/conflicts.yaml, Framed).
    framed: BTreeMap<String, u64>,
    /// Power cuts so far, the fresh writers the devices opened under, and the fences that set
    /// a marker.
    cuts: u64,
    rotations: u32,
    marks: u64,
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
                    .map(|shape| shape.shelves.as_ref().map_or(0, Vec::len))
                    .sum();
                let docs: usize = docs.iter().map(|(_, bytes)| bytes.len()).sum();
                (shelves + docs) as u64
            }
        }
    }

    fn line(self) -> String {
        let each = |n: u64| n.checked_div(self.landings).unwrap_or(0);
        format!(
            "{} containers re-keyed, {} chars kept by key, alignment N+M {} D {} steps {}; {} re-keying landings ({} of a foreign start), {} allocations {} B each, of a {} B answer; {} records refused unpaired",
            self.texts,
            self.keyed,
            self.span,
            self.edits,
            self.steps,
            self.landings,
            self.foreign,
            each(self.blocks),
            each(self.bytes),
            each(self.answers),
            self.unpaired
        ) + &{
            let [n, blocks, bytes, answers] = self.plain;
            let each = |count: u64| count.checked_div(n).unwrap_or(0);
            format!(
                "; {n} landings of a started answer that re-key nothing, {} allocations {} B each, of a {} B answer; {} kept folds followed",
                each(blocks),
                each(bytes),
                each(answers),
                self.followed
            )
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

    fn merge(&mut self, other: &Self) {
        for (label, counts) in &other.0 {
            self.add(&[(*label, *counts)]);
        }
    }

    fn line(&self, aligned: &Aligned) -> String {
        let each = |n: u64| n.checked_div(aligned.landings).unwrap_or(0);
        let [blocks, bytes] = self.0.values().fold([0, 0], |[blocks, bytes], counts| {
            [blocks + counts[1], bytes + counts[2]]
        });
        let mut parts: Vec<String> = self
            .0
            .iter()
            .map(|(label, [_, blocks, bytes])| {
                format!("{label} {} / {} B", each(*blocks), each(*bytes))
            })
            .collect();
        parts.push(format!(
            "unphased {} / {} B",
            each(aligned.blocks.saturating_sub(blocks)),
            each(aligned.bytes.saturating_sub(bytes))
        ));
        format!("re-keying landing phases, each: {}", parts.join(", "))
    }
}

struct Ran {
    failure: Option<Failure>,
    commits: u32,
    aligned: Aligned,
    phased: Phased,
    /// Records the deployment answered replaced and retracted.
    replaced: u64,
    retracted: u64,
    moved: u64,
    renamed: u64,
    /// As `System::frames`.
    frames: [u64; 9],
    peered: bool,
    /// Power cuts drawn, the fresh writers opened, and the marker's fences.
    cuts: u64,
    rotations: u32,
    marks: u64,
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
            deployment: Deployment::new(sequence::Kind::Map(Vec::new()), NAME, Value::Null),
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
            clock: 0,
            wire: Vec::new(),
            commits: Commits::default(),
            frames: [0; 9],
            seeds: 0,
            applied: BTreeSet::new(),
            framed: BTreeMap::new(),
            cuts: 0,
            rotations: 0,
            marks: 0,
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
        Ran {
            failure,
            commits: self.deployment.version,
            aligned: self.aligned,
            phased: std::mem::take(&mut self.phased),
            replaced: self.deployment.replaced,
            retracted: self.deployment.retracted,
            moved: self.deployment.moved,
            renamed: self.renamed,
            frames: self.frames,
            peered: self.history.peered,
            cuts: self.cuts,
            rotations: self.rotations,
            marks: self.marks,
        }
    }

    fn body(&mut self) -> Result<(), Failure> {
        self.start().map_err(|error| Failure::of(0, error))?;
        for (at, step) in self.history.steps.iter().enumerate() {
            self.step = at;
            self.say(step.line());
            self.carried = 0;
            let before = growth::Meter::begin();
            let took = self.take(step);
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
        self.deployment = Deployment::new(self.kind.clone(), NAME, seed.clone());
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
            let index = first.saturating_add(u32::try_from(d + past).unwrap_or(u32::MAX));
            let mut device = Device::new(&self.kind, &row, index, &self.dir)?;
            device.at = self.deployment.version;
            if d == 0 {
                device.session = self.history.session;
                device.field()?.name(self.history.session).map_err(held)?;
            }
            if self.history.peered {
                let place = u32::try_from(d).ok();
                device.session = place;
                device.field()?.name(place).map_err(held)?;
                let writer = device.writer;
                device.field()?.frame_as(PRINCIPAL, Some(writer), 0);
            }
            self.deployment.name(index, device.writer.tie());
            device.fence()?;
            self.devices.push(device);
            self.model.send(&format!("copy main at{d}"))?;
            self.model.send(&format!("copy at{d} fence{d}"))?;
        }
        Ok(())
    }

    fn take(&mut self, step: &Step) -> Result<(), Failure> {
        match *step {
            Step::Write { d, pick, at, run } => {
                self.write(d, (pick, at), false, Handler::decode(run))
            }
            Step::Refuse { d, pick, at } => {
                if !self.devices.get(d).is_some_and(|device| device.online) {
                    return Ok(());
                }
                self.write(d, (pick, at), true, Handler::As)?;
                self.push(d, false)
            }
            Step::Push { d, .. } => self.push(d, false),
            Step::Reconnect { d } => self.push(d, true),
            Step::Hosted { pick, at, .. } => self.outside(pick, at, false),
            Step::Plain { pick, at } | Step::Move { pick, at } => self.outside(pick, at, true),
            Step::Settle => self.settle("the row after a settle"),
            Step::Sync { d } => self.sync(d),
            Step::Offline { d } | Step::Online { d } => {
                if let Some(device) = self.devices.get_mut(d) {
                    device.online = matches!(step, Step::Online { .. });
                }
                Ok(())
            }
            Step::Crash { d } => self.reopen(d, false),
            Step::Reopen { d } => self.reopen(d, true),
            Step::Cut { d } => self.cut(d),
            Step::Fly { d } => self.launch(d),
            Step::Frame { from, to, pick } => self.frame(from, to, pick),
            Step::Session { d, place } => {
                let device = self.device(d)?;
                device.session = place;
                let named = device
                    .field()
                    .and_then(|field| field.name(place).map_err(held));
                self.guard(named)?;
                self.hold(d, "view after its session moved")
            }
        }
    }

    fn device(&mut self, d: usize) -> Result<&mut Device, Failure> {
        let step = self.step;
        self.devices.get_mut(d).ok_or_else(|| Failure {
            step,
            check: "threw",
            message: format!("no device {d}"),
        })
    }

    /// The floor each name holds in the view landed at `at`: the rank of the last framed reset
    /// of the same principal applied there (docs/spec/fields/conflicts.yaml, Framed), every
    /// member being one principal. A framed put or remove stands only past it. A record framed
    /// only after its commit, by a device a cut left unaware of it, committed unframed: its push
    /// stated no stamp, so it leaves no floor.
    fn floors(&self, at: u32) -> BTreeMap<String, (u64, u32, u64, i64)> {
        let mut floors: BTreeMap<String, (u64, u32, u64, i64)> = BTreeMap::new();
        for wired in &self.wire {
            let landed = self
                .commits
                .committed
                .get(&(wired.writer, wired.counter))
                .is_some_and(|committed| *committed <= at && *committed > wired.sent);
            let unkeyed = self.devices.get(wired.author).is_some_and(|author| {
                self.deployment
                    .unkeyed
                    .contains(&(author.index_of(wired.writer), wired.counter))
            });
            if wired.stamp == 0 || !landed || !self.applied.contains(&wired.seed) || unkeyed {
                continue;
            }
            let floor = (wired.stamp, wired.place, wired.writer.tie(), wired.counter);
            for name in wired.words.split(" | ").filter_map(named) {
                let held = floors.entry(name.to_owned()).or_insert(floor);
                *held = (*held).max(floor);
            }
        }
        floors
    }

    /// The device's view against the model at its last landing with its unsettled writes
    /// applied.
    fn hold(&mut self, d: usize, place: &str) -> Result<(), Failure> {
        let kind = self.history.kind;
        let device = self.device(d)?;
        let at = device.at;
        let shown = device.read();
        let own = device.session.unwrap_or(ALONE);
        let rank = |stamp: u64, place: u32, tie: u64, counter: i64| {
            (
                if stamp == 0 { u64::MAX } else { stamp },
                place,
                tie,
                counter,
            )
        };
        let mut ranked: Vec<((u64, u32, u64, i64), String)> = device
            .records
            .iter()
            .filter(|kept| {
                // A record its device folded at a commit its view does not stand on yet (its head
                // the seed of another value than the row's, docs/spec/fields/log.yaml, Born) is
                // still its own write over that view.
                matches!(kept.fate, Fate::Unsent | Fate::Sent | Fate::Folded)
                    && kept.folded.is_none_or(|folded| folded > at)
            })
            .map(|kept| {
                (
                    rank(kept.stamp, own, 0, kept.counter),
                    kept.intent.words.clone(),
                )
            })
            .collect();
        // docs/spec/sync/peers.yaml, Placed, Released: a placed record a status of its author
        // let in folds over the view at its stamp until a status at the version the view stands
        // on shows it committed.
        let placed: Vec<(Writer, u32, i64, u64, String)> = device
            .placed
            .iter()
            .filter(|placed| placed.shown)
            .map(|placed| {
                (
                    placed.writer,
                    placed.place,
                    placed.counter,
                    placed.stamp,
                    placed.words.clone(),
                )
            })
            .collect();
        for (writer, place, counter, stamp, words) in placed {
            if self
                .commits
                .decided(writer, counter)
                .is_some_and(|committed| committed <= at)
            {
                continue;
            }
            ranked.push((rank(stamp, place, writer.tie(), counter), words));
        }
        let floors = self.floors(at);
        ranked.sort_by_key(|(rank, _)| *rank);
        let pending: Vec<String> = ranked
            .into_iter()
            .filter_map(|(rank, words)| {
                let stands: Vec<&str> = words
                    .split(" | ")
                    .filter(|op| {
                        named(op)
                            .and_then(|name| floors.get(name))
                            .is_none_or(|floor| rank > *floor)
                    })
                    .collect();
                (!stands.is_empty()).then(|| stands.join(" | "))
            })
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
        refuse: bool,
        handler: Handler,
    ) -> Result<(), Failure> {
        let kind = self.history.kind;
        let device = self.device(d)?;
        let view = device.read();
        let view = self.guard(view)?;
        let (next, intent) = self.tokens.write(kind, &view, (pick, at), By::Device);
        let device = self.device(d)?;
        let probe = growth::Probe::now(device.store.as_ref());
        let wrote: Out<Option<i64>> = (|| {
            let field = device.field()?;
            let version = field.sequence();
            let counter = field
                .write(&next, version, (0, Mutation::default()), &mut || Ok(true))
                .map_err(|error| format!("its write: {error}"))?;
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
        device.held.author(NAME, counter, 0);
        device.queue.push(counter);
        device.records.push(Kept {
            counter,
            seed,
            intent: intent.clone(),
            refuse,
            handler,
            folded: None,
            fate: Fate::Unsent,
            excused: None,
            stamp: 0,
            place: device.session,
        });
        self.say(format!("d{} #{counter} {}", d + 1, intent.words));
        if refuse {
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
        let rows = if page.row.is_none() {
            vec![(NAME.to_owned(), page.digest, self.deployment.value.clone())]
        } else {
            Vec::new()
        };
        let (status, read) = self.statuses(d);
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
            ..Transition::default()
        };
        device.gate |= device
            .registered
            .is_some_and(|registered| version >= registered);
        let foreign = device.foreign(self.deployment.first())?;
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
            bench_trace::HEAP.measure(|| device.held.transition(&mut device.fields, transition));
        probe.add(device.store.as_ref());
        growth::wire(0, answer);
        self.carried = device.unsettled();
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
        let device = self.devices.get_mut(d).ok_or("no device")?;
        // docs/spec/sync/reclaim.yaml, Wait: an answer held back leaves the view at its last
        // landing.
        if device.held.deferring().iter().any(|name| name == NAME) {
            self.say(format!("d{} holds its chunk answer back", d + 1));
            return Ok(());
        }
        // docs/spec/sync/peers.yaml, Released: a status read lands with the chunks it pairs with.
        device.heard(&read, version, &self.commits);
        let page = self.deployment.page();
        self.took(d, version, &page, "main")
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
                    && !self.commits.sealed.contains_key(writer)
            })
            .collect();
        Ok(named)
    }

    /// `fly`: the device's unsent records on the wire, committed at once, their answer held.
    fn launch(&mut self, d: usize) -> Result<(), Failure> {
        let device = self.device(d)?;
        if !device.online || device.flight.is_some() || !self.ready(d)? {
            return Ok(());
        }
        let flown = self.fly(d, false);
        let flight = self.guard(flown)?;
        self.say(format!(
            "d{} flew, committed at {}: {}",
            d + 1,
            flight.version,
            flight.said.join(", ")
        ));
        self.device(d)?.flight = Some(flight);
        Ok(())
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
        if self.device(d)?.queue.is_empty() {
            let sealing = self.sealing(d);
            return Ok(!self.guard(sealing)?.is_empty());
        }
        let device = self.device(d)?;
        let keyed = device.held.keys(
            &mut device.fields,
            NAME,
            device
                .queue
                .first()
                .and_then(|counter| u64::try_from(*counter).ok()),
            false,
        );
        if !self.guard(keyed.map_err(|error| error.to_string()))? {
            self.say(format!(
                "d{} waits on its chunk answer: lands it first",
                d + 1
            ));
            let landed = self.land(d);
            self.guard(landed)?;
            let device = self.device(d)?;
            if device.queue.is_empty() {
                self.hold(d, "view after its landing")?;
                return Ok(false);
            }
            let keyed = device.held.keys(
                &mut device.fields,
                NAME,
                device
                    .queue
                    .first()
                    .and_then(|counter| u64::try_from(*counter).ok()),
                false,
            );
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
            self.frames[3] += 1;
            self.say(format!(
                "d{} holds its push: its first record stands on a placed record not yet pushed",
                d + 1
            ));
            return Ok(false);
        }
        Ok(true)
    }

    /// How many of the device's unsent records go: those of the writer the queue's front is,
    /// each only once no other retired writer's items wait on an index, whose status it then
    /// reads (docs/spec/sync/reclaim.yaml, Owners), before the first that stands on a placed record its
    /// author's push has not carried (docs/spec/sync/peers.yaml, Waited).
    fn sendable(&mut self, d: usize) -> Out<usize> {
        let commits = &self.commits;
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
            let Some((place, _, _, on)) = device.field()?.resting(*counter).map_err(held)? else {
                continue;
            };
            let on = i64::try_from(on).unwrap_or(i64::MAX);
            let mut on = device
                .placed
                .iter()
                .filter(|placed| placed.place == place && placed.counter == on)
                .peekable();
            if on.peek().is_none()
                || on.any(|placed| commits.decided(placed.writer, placed.counter).is_none())
            {
                return Ok(at);
            }
        }
        Ok(queue.len())
    }

    /// The status each author of a record placed on device `d` and still pending answers at
    /// the deployment's version: every pushed row folded, decided through its last admitted
    /// push, under its dictionary index (docs/spec/sync/peers.yaml, Indexed, Released).
    fn statuses(&self, d: usize) -> Statuses {
        let Some(device) = self.devices.get(d) else {
            return (Vec::new(), Vec::new());
        };
        let mut authors: BTreeMap<(u32, Writer), usize> = BTreeMap::new();
        for placed in device.placed.iter().filter(|placed| !placed.released) {
            authors.insert((placed.place, placed.writer), placed.author);
        }
        let mut status = Vec::with_capacity(authors.len());
        let mut places = Vec::with_capacity(authors.len());
        for ((place, writer), author) in authors {
            let Some(author) = self.devices.get(author) else {
                continue;
            };
            // The dictionary gives a writer its index at its first admitted push.
            let index = author.index_of(writer);
            let ready = self.deployment.ready(index);
            status.push((
                writer,
                remote::held::Admission {
                    ready,
                    index: ready.map(|_| index),
                    next: None,
                    sealed: self.commits.sealed.contains_key(&writer),
                },
            ));
            if !places.contains(&(place, writer)) {
                places.push((place, writer));
            }
        }
        if let Some(field) = device.fields.get(NAME) {
            for retired in &field.owners().retired {
                let index = device.index_of(retired.writer);
                let ready = self.deployment.written(retired.writer.tie());
                status.push((
                    retired.writer,
                    remote::held::Admission {
                        ready,
                        index: ready.map(|_| index),
                        next: None,
                        sealed: self.commits.sealed.contains_key(&retired.writer),
                    },
                ));
            }
        }
        (status, places)
    }

    /// `frame`: device `from` sends its unsent records' frames in counter order, each stamped at
    /// its first send past every stamp the session gave, stopping at the first a frame cannot
    /// carry (one refused, one whose handler writes more or keeps what it read, one written
    /// at another place), and none while its gate is shut: a held field's records go keyed on
    /// the log only once a landing past the store's registration took up its chunks
    /// (docs/spec/fields/conflicts.yaml, Front); then one frame of it reaches device `to`, out of
    /// order or again (docs/spec/sync/peers.yaml, Stamp, Placed). A frame placed again places
    /// nothing and moves no view, and the store holding it opens to the view it shows.
    fn frame(&mut self, from: usize, to: usize, pick: f64) -> Result<(), Failure> {
        let (Some(author), Some(member)) = (
            self.devices.get(from).and_then(|device| device.session),
            self.devices.get(to).and_then(|device| device.session),
        ) else {
            return Ok(());
        };
        if author == member {
            return Ok(());
        }
        let sent = self.send(from, author);
        if self.guard(sent)? > 0 {
            self.hold(from, "own view after its frames went")?;
        }
        let (mut again, mut fresh) = (Vec::new(), Vec::new());
        let delivered = self.device(to)?.delivered.clone();
        for (at, wired) in self.wire.iter().enumerate() {
            if wired.author != from || wired.place != author {
                continue;
            }
            if delivered.contains(&at) {
                again.push(at);
            } else {
                fresh.push(at);
            }
        }
        let duplicate = pick < history::DUPLICATE;
        let pool = if (duplicate && !again.is_empty()) || fresh.is_empty() {
            &again
        } else {
            &fresh
        };
        if pool.is_empty() {
            self.say(format!("d{} has no frame for d{}", from + 1, to + 1));
            return Ok(());
        }
        let scaled = if duplicate {
            pick / history::DUPLICATE
        } else {
            (pick - history::DUPLICATE) / (1.0 - history::DUPLICATE)
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "a draw over a handful of frames"
        )]
        let chosen = pool
            .get(((scaled * pool.len() as f64).floor() as usize).min(pool.len() - 1))
            .copied();
        let Some(chosen) = chosen else {
            return Ok(());
        };
        let placed = self.deliver(chosen, to);
        self.guard(placed)?;
        self.hold(to, "view after a frame placed")
    }

    /// Device `from`'s unsent records not yet framed go out, in counter order, at `place`.
    fn send(&mut self, from: usize, place: u32) -> Out<usize> {
        let gated = !matches!(self.kind, sequence::Kind::Text);
        let device = self.devices.get_mut(from).ok_or("no device")?;
        if gated && !device.gate && !device.queue.is_empty() {
            self.frames[4] += 1;
            self.say(format!(
                "d{} frames nothing: its gate waits on its registration and a landing past it",
                from + 1
            ));
            return Ok(0);
        }
        let mut went = 0;
        let mut batch = None;
        let queued: Vec<i64> = device.queue.clone();
        for counter in queued {
            let Some(kept) = device.records.iter().find(|kept| kept.counter == counter) else {
                break;
            };
            if kept.stamp > 0 {
                continue;
            }
            let writer = device.field()?.writer_of(counter).unwrap_or(device.writer);
            if batch.is_some_and(|batch| batch != writer) {
                break;
            }
            if batch.is_none() {
                batch = Some(writer);
                device.field()?.frame_as(PRINCIPAL, Some(writer), 0);
            }
            let Some(kept) = device.records.iter().find(|kept| kept.counter == counter) else {
                break;
            };
            if kept.refuse || kept.handler != Handler::As || kept.place != Some(place) {
                break;
            }
            let (words, seed) = (kept.intent.words.clone(), kept.seed);
            let Some(rows) = device.field()?.framed(counter, place).map_err(held)? else {
                break;
            };
            self.clock += 1;
            let stamp = self.clock;
            device.field()?.restamp(&[counter], stamp).map_err(held)?;
            if let Some(kept) = device
                .records
                .iter_mut()
                .find(|kept| kept.counter == counter)
            {
                kept.stamp = stamp;
            }
            self.wire.push(Wired {
                author: from,
                place,
                writer,
                counter,
                stamp,
                seed,
                sent: self.deployment.version,
                rows,
                words,
            });
            went += 1;
        }
        if went > 0 {
            device.persist()?;
            // A frame is a send (`lean/Embedded/Cut.lean`, `arm`).
            if device.arm()? {
                device.fence()?;
                self.marks += 1;
                self.model.send(&format!("copy at{from} fence{from}"))?;
            }
            self.say(format!("d{} sent {went} frame(s)", from + 1));
        }
        Ok(went)
    }

    /// Frame `at` of the wire reaches device `to`.
    #[expect(
        clippy::too_many_lines,
        reason = "a placement and the laws it is held to, each counted"
    )]
    fn deliver(&mut self, index: usize, to: usize) -> Out<()> {
        let kind = self.kind.clone();
        let wired = self.wire.get(index).ok_or("no frame")?;
        let (author, place, writer, counter, stamp) = (
            wired.author,
            wired.place,
            wired.writer,
            wired.counter,
            wired.stamp,
        );
        let (rows, words) = (wired.rows.clone(), wired.words.clone());
        let again = self
            .devices
            .get(to)
            .is_some_and(|device| device.delivered.contains(&index));
        let committed = self.commits.decided(writer, counter);
        let device = self.devices.get_mut(to).ok_or("no device")?;
        let before = device.read()?;
        let mine =
            |held: &Placed| held.place == place && held.writer == writer && held.counter == counter;
        let shared = device
            .placed
            .iter()
            .any(|held| held.place == place && held.counter == counter && held.writer != writer);
        let own = device.writer;
        device.field()?.frame_as(PRINCIPAL, Some(own), 0);
        let frame = u64::try_from(counter).unwrap_or_default() + 1;
        let dot = device
            .field()?
            .place(
                (place, writer),
                counter,
                (stamp, frame, frame - 1, CHAIN),
                &rows,
                PRINCIPAL,
            )
            .map_err(|error| format!("its placement: {error}"))?;
        let placed = dot.is_some();
        self.frames[0] += 1;
        let line = format!(
            "d{} placed d{}#{counter} at stamp {stamp}{}: {}",
            to + 1,
            author + 1,
            if again { " again" } else { "" },
            if placed { "placed" } else { "placed nothing" }
        );
        // docs/spec/sync/peers.yaml, Placed: a frame is skipped only where the member holds it,
        // so one released before a reopen, which keeps no status, is placed again, held out; so
        // is one a status had decided, placing nothing, and a landing had folded.
        let released = device.placed.iter().any(|held| mine(held) && held.released)
            || committed.is_some_and(|committed| committed <= device.at);
        if again && placed && released {
            device.placed.retain(|held| !mine(held));
        }
        if again && !(placed && released) {
            self.frames[2] += 1;
            if placed {
                return Err(format!("d{}: a frame placed twice", to + 1));
            }
            if device.read()? != before {
                return Err(format!("d{}: a frame placed again moved the view", to + 1));
            }
        } else if placed {
            self.frames[1] += 1;
            if shared {
                self.frames[5] += 1;
            }
            let shown = device.statused.contains(&(place, writer));
            // docs/spec/sync/peers.yaml, Placed: a placed record is its writer and counter.
            device.placed.retain(|held| !mine(held));
            device.placed.push(Placed {
                author,
                place,
                counter,
                writer,
                stamp,
                words,
                shown,
                released: false,
            });
            device.held.placed(vec![storage::PlacedHeld {
                field: NAME.to_owned(),
                author: place,
                dot: dot.ok_or("a placed record with no dot")?,
                writer,
                record: frame - 1,
                frame,
            }]);
        } else {
            let decided = device.statused.contains(&(place, writer))
                && committed.is_some_and(|committed| committed <= device.at);
            if !decided {
                return Err(format!(
                    "d{}: d{}#{counter}'s first frame placed nothing, its author's push undecided here{}",
                    to + 1,
                    author + 1,
                    if shared {
                        " (another writer's frame holds its counter)"
                    } else {
                        ""
                    }
                ));
            }
        }
        let device = self.devices.get_mut(to).ok_or("no device")?;
        device.delivered.insert(index);
        device.persist()?;
        let shows = device.read()?;
        let store = device.store.as_ref().ok_or("no store")?;
        let stored = store
            .held()
            .read(at())
            .map_err(held)?
            .ok_or("no held field stored")?;
        let mut shadow = Field::open(&kind, &stored, PRINCIPAL).map_err(held)?;
        shadow.write_as(device.writer).map_err(held)?;
        shadow.name(device.session).map_err(held)?;
        let opened = shadow.read().map_err(held)?;
        if opened != shows {
            return Err(format!(
                "d{}: the store holding a placed frame opens to another view than it shows",
                to + 1
            ));
        }
        self.say(line);
        Ok(())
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
        let mut stamps = BTreeMap::new();
        let sendable = self.sendable(d)?;
        let device = self.devices.get_mut(d).ok_or("no device")?;
        for counter in device.queue.iter().take(sendable) {
            let minted = device
                .held
                .minted(&mut device.fields, NAME, *counter, &mut cursor)
                .map_err(|error| format!("its mint: {error}"))?;
            fence |= minted.3;
            stamps.insert(*counter, minted.2);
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
        if device.arm()? {
            device.fence()?;
            self.marks += 1;
            self.model.send(&format!("copy at{d} fence{d}"))?;
        } else if !sealing.is_empty() {
            // docs/spec/sync/reclaim.yaml, Sealed: a call naming a writer sealed follows a fence
            // of the answers that drained it.
            device.fence()?;
            self.model.send(&format!("copy at{d} fence{d}"))?;
        }
        let device = self.devices.get_mut(d).ok_or("no device")?;
        self.carried = call.records.len() as u64;
        let ops: usize = call
            .records
            .iter()
            .flat_map(|(_, _, edits)| edits)
            .map(|edited| edited.ops.len())
            .sum();
        let refused: BTreeSet<i64> = device
            .records
            .iter()
            .filter(|kept| kept.refuse)
            .map(|kept| kept.counter)
            .collect();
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
        let stamp = |counter: i64| stamps.get(&counter).copied().unwrap_or(0);
        let (tokens, count) = (&mut self.tokens, &mut self.renamed);
        let mut more: BTreeMap<i64, Intent> = BTreeMap::new();
        let mut draw = |counter: i64, expected: &Value| {
            let (next, intent) = handled(kind, handlers.get(&counter), (tokens, count), expected);
            if let Some(intent) = intent {
                more.insert(counter, intent);
            }
            next
        };
        if self.commits.sealed.contains_key(&call.writer) {
            return Err(format!(
                "a push of sealed writer {}",
                value::Hex::encode(&call.writer.0)
            ));
        }
        let tie = call.writer.tie();
        let whom = if bare {
            let unnamed = self.deployment.unnamed();
            self.deployment.name(unnamed, tie);
            (unnamed, tie)
        } else {
            (device.index_of(call.writer), tie)
        };
        let sent = (call.records.as_slice(), call.pairs.as_slice());
        let mut verdicts =
            self.deployment
                .push(whom, sent, (&refused, &handler, &seed, &stamp), &mut draw)?;
        if lost {
            verdicts =
                self.deployment
                    .push(whom, sent, (&refused, &handler, &seed, &stamp), &mut draw)?;
        }
        if let Some(counter) = self.deployment.taken.take() {
            return Err(format!(
                "#{counter} answered taken: a receipt of another seed at its writer and counter"
            ));
        }
        let version = self.deployment.version;
        for writer in &sealing {
            self.commits.sealed.insert(*writer, version);
        }
        self.frames[8] += sealing.len() as u64;
        let (mut said, fates) = judged(
            (
                d,
                device,
                &mut *self.model,
                &mut self.applied,
                &mut self.framed,
            ),
            &call.records,
            (&verdicts, &stamp),
            (&more, &self.deployment.unkeyed, whom.0, version),
        )?;
        if !sealing.is_empty() {
            said.push(format!("named {} retired writer(s) sealed", sealing.len()));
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
            };
            let counters = call.records.iter().map(|(_, counter, _)| *counter);
            self.deployment.born = Some((tie, counters.collect(), answer.clone()));
            answer
        } else {
            self.deployment.chunks(call.writer, whom.0, None)?
        };
        let mut chunks = chunks;
        if let Chunks::Started { admitted, .. } = &mut chunks {
            *admitted = None;
        }
        for (counter, fate, folded) in &fates {
            let admitted = match (fate, folded) {
                (Fate::Sent, Some(folded)) => Some(*folded),
                (Fate::Unsent | Fate::Sent, None) => None,
                _ => Some(version),
            };
            if let Some(admitted) = admitted {
                self.commits
                    .committed
                    .entry((call.writer, *counter))
                    .or_insert(admitted);
            }
        }
        let (status, heard) = self.statuses(d);
        if let Chunks::Started { members, .. } = &mut chunks {
            members.extend(
                status
                    .into_iter()
                    .map(|(writer, admission)| remote::held::Named {
                        writer: value::Hex::encode(&writer.0),
                        status: None,
                        admission,
                    }),
            );
        }
        let device = self.devices.get_mut(d).ok_or("no device")?;
        device.sent(&call.records);
        self.model.send(&format!("copy main fl{d}"))?;
        Ok(Flight {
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
            heard,
        })
    }

    /// The device lands its call's answer: its records' fates, the chunks the answer carries, and
    /// its view the deployment's state at the commit.
    fn answer(&mut self, d: usize, flight: Flight) -> Out<String> {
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
        if device.registered.is_none()
            && flight
                .verdicts
                .iter()
                .any(|verdict| !matches!(verdict, Verdict::NotRun))
        {
            device.registered = Some(flight.version);
        }
        let foreign = device.foreign(flight.first)?;
        let was = device.rekeyed();
        let answer = Aligned::answer(&flight.chunks);
        self.aligned.followed += Aligned::folds(&flight.chunks);
        let verdicts = flight.verdicts.clone();
        bench_trace::phases::clear();
        growth::wire(flight.ops as u64, answer);
        device.held.heard = Some(device.front());
        let probe = growth::Probe::now(device.store.as_ref());
        let (usage, settled) = bench_trace::HEAP.measure(|| {
            device.held.answer(
                &mut device.fields,
                Answer::Ran {
                    ts: u64::from(flight.version),
                    verdicts: flight.verdicts,
                    chunks: flight
                        .receipt
                        .into_iter()
                        .chain([flight.chunks])
                        .map(|chunks| (NAME.to_owned(), chunks))
                        .collect(),
                },
            )
        });
        probe.add(device.store.as_ref());
        let settled = settled.map_err(|error| format!("its answer: {error}"))?;
        // The twin holds no rows, so the release a record answered retracted waits on is its
        // answer (docs/spec/fields/log.yaml, Prepared).
        device
            .held
            .retract(&mut device.fields, u64::MAX)
            .map_err(|error| format!("its retraction: {error}"))?;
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
        let (refused, unpaired) = device.take(settled, kind, &flight.row, foreign);
        self.aligned.unpaired += unpaired;
        device.archives(&flight.replaced)?;
        let mut said = flight.said;
        if !refused.is_empty() {
            said.push(format!("settled refused {}", refused.join(", ")));
        }
        let probe = growth::Probe::now(device.store.as_ref());
        device.persist()?;
        probe.add(device.store.as_ref());
        let device = self.devices.get_mut(d).ok_or("no device")?;
        if device.held.deferring().iter().any(|name| name == NAME) {
            said.push("holds its chunks back".to_owned());
            return Ok(said.join(", "));
        }
        device.heard(&flight.heard, flight.version, &self.commits);
        self.took(d, flight.version, &flight.page, &format!("fl{d}"))?;
        Ok(said.join(", "))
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
            deployment.name(index, writer.tie());
            (writer, index)
        };
        Ok(device.reopen(kind, close, &mut fresh))
    }

    /// The device loses power (docs/spec/storage/durability.md, Commit).
    fn cut(&mut self, d: usize) -> Result<(), Failure> {
        self.cuts += 1;
        let kind = self.kind.clone();
        let restored = self.device(d)?.cut();
        self.guard(restored)?;
        let cut = self.reopened(d, &kind, false)?;
        let device = self.device(d)?;
        let carried = device.unsettled();
        self.carried = carried;
        if let Some(lost) = self.guard(cut)? {
            return Err(self.fail("lost", format!("d{}'s store after a cut: {lost}", d + 1)));
        }
        let copied = self.model.send(&format!("copy fence{d} at{d}"));
        self.guard(copied)?;
        self.hold(d, "view after a power cut")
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
        let carried = device.unsettled();
        self.carried = carried;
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
            let fenced = self.device(d)?.fence();
            self.guard(fenced)?;
            let copied = self.model.send(&format!("copy at{d} fence{d}"));
            self.guard(copied)?;
        }
        self.hold(d, "view after its store opened again")
    }

    fn end(&mut self) -> Result<(), Failure> {
        self.say("end: every device online, pushed, settled, landed".to_owned());
        // A push held on a placed record goes once its author's has (docs/spec/sync/peers.yaml,
        // Waited): one round a link of the longest chain.
        for _ in 0..self.devices.len() {
            for d in 0..self.devices.len() {
                self.device(d)?.online = true;
                // A call carries one writer's records (docs/spec/sync/reclaim.yaml, Owners).
                loop {
                    let queued = self.device(d)?.queue.len();
                    self.push(d, false)?;
                    let left = self.device(d)?.queue.len();
                    if left == 0 || left == queued {
                        break;
                    }
                }
            }
        }
        self.settle("the row after the last settle")?;
        for d in 0..self.devices.len() {
            self.sync(d)?;
        }
        for device in &self.devices {
            for placed in &device.placed {
                if self
                    .devices
                    .get(placed.author)
                    .is_some_and(|author| author.writer != placed.writer)
                {
                    self.frames[6] += 1;
                }
                if !placed.released
                    && self
                        .commits
                        .decided(placed.writer, placed.counter)
                        .is_none_or(|at| at > device.at)
                {
                    self.frames[7] += 1;
                }
            }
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
                    Fate::Refused(code) if !kept.refuse && kept.excused.is_none() => {
                        return Err(self.fail(
                            "refused",
                            format!("{name} refused {code:?}, which the model applies"),
                        ));
                    }
                    Fate::Unsent => {
                        return Err(self.fail("lost", format!("{name}: never sent")));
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

/// The name a model op resets, `asg <key>` or `set <token>` under its part, where it is a put,
/// remove or set; an insert or a delete keeps no floor.
fn named(op: &str) -> Option<&str> {
    let (name, _) = op.rsplit_once(' ')?;
    let verb = name
        .strip_prefix("part ")
        .and_then(|rest| rest.split_once(' '))
        .map_or(name, |(_, rest)| rest);
    (verb.starts_with("asg ") || verb.starts_with("set ")).then_some(name)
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
    (d, device, model, applied, framed): (
        usize,
        &Device,
        &mut Model,
        &mut BTreeSet<u64>,
        &mut BTreeMap<String, u64>,
    ),
    records: &[(String, i64, Vec<sequence::chunk::fold::Edited>)],
    (verdicts, stamp): (&[Verdict], &dyn Fn(i64) -> u64),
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
            Verdict::Applied | Verdict::Replaced => {
                fates.push((*counter, Fate::Sent, Some(version)));
                // A record a cut took back and sent again was applied at its first answer.
                if !applied.insert(kept.seed) {
                    continue;
                }
                let owner = format!("d{}.{}", d + 1, kept.seed);
                if unkeyed.contains(&(index, *counter)) {
                    said.push("ran at head, its ops dropped".to_owned());
                } else {
                    // docs/spec/fields/conflicts.yaml, Framed
                    let stamp = stamp(*counter);
                    let words = if (1..sequence::SAFE).contains(&stamp) {
                        let stands: Vec<&str> = kept
                            .intent
                            .words
                            .split(" | ")
                            .filter(|op| {
                                named(op)
                                    .and_then(|name| framed.get(name))
                                    .is_none_or(|floor| stamp > *floor)
                            })
                            .collect();
                        for name in stands.iter().filter_map(|op| named(op)) {
                            framed.insert(name.to_owned(), stamp);
                        }
                        stands.join(" | ")
                    } else {
                        kept.intent.words.clone()
                    };
                    if !words.is_empty() {
                        model.apply("main", &owner, &words)?;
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

fn ran(history: &History, model: &mut Model, log: bool) -> (Ran, Vec<String>) {
    let mut system = System::new(history, history.kind.schema(), model, log);
    let ran = system.run();
    (ran, system.log.unwrap_or_default())
}

fn class(history: &History, model: &mut Model) -> Option<String> {
    ran(history, model, false)
        .0
        .failure
        .map(|failure| failure.shape(history.unstarted))
}

/// The TypeScript shrinker's order (`main.ts`, `Shrink`): devices, the seed's size, each write's
/// handler drawn plain, then steps by halves, while the same class fails.
fn shrink(start: &History, target: &str, model: &mut Model) -> (History, usize) {
    let mut runs = 0;
    let mut fails = |history: &History, model: &mut Model| {
        runs += 1;
        class(history, model).as_deref() == Some(target)
    };
    let mut held = start.clone();
    let mut moved = true;
    while moved {
        moved = false;
        let mut gone = held.devices;
        while gone > 0 && held.devices > 1 {
            gone -= 1;
            let fewer = held.without(gone);
            if fails(&fewer, model) {
                held = fewer;
                moved = true;
            }
        }
        for size in SIZES {
            if size >= held.size {
                break;
            }
            let smaller = History {
                size,
                ..held.clone()
            };
            if fails(&smaller, model) {
                held = smaller;
                moved = true;
                break;
            }
        }
        for at in 0..held.steps.len() {
            let Some(Step::Write {
                d,
                pick,
                at: place,
                run,
            }) = held.steps.get(at).cloned()
            else {
                continue;
            };
            if run < 0.7 {
                continue;
            }
            let mut plainer = held.clone();
            if let Some(step) = plainer.steps.get_mut(at) {
                *step = Step::Write {
                    d,
                    pick,
                    at: place,
                    run: 0.0,
                };
            }
            if fails(&plainer, model) {
                held = plainer;
                moved = true;
            }
        }
        let mut chunk = (held.steps.len() >> 1).max(1);
        loop {
            let mut at = held.steps.len().checked_sub(chunk);
            while let Some(from) = at {
                let mut shorter = held.clone();
                shorter
                    .steps
                    .drain(from..(from + chunk).min(shorter.steps.len()));
                if fails(&shorter, model) {
                    held = shorter;
                    moved = true;
                }
                at = from.checked_sub(chunk);
            }
            if chunk == 1 {
                break;
            }
            chunk >>= 1;
        }
    }
    (held, runs)
}

fn seconds(since: Instant) -> String {
    format!("{:.2} s", since.elapsed().as_secs_f64())
}

fn report(history: &History, model: &mut Model, began: Instant) -> Option<()> {
    let target = class(history, model)?;
    let shrinking = Instant::now();
    let (shrunk, runs) = shrink(history, &target, model);
    let took = seconds(shrinking);
    let (ran, lines) = ran(&shrunk, model, true);
    println!(
        "shrunk seed {}: {} steps, {} devices, size {} -> {} steps, {} devices, size {} ({runs} runs, {took}; command to counterexample {})",
        history.seed,
        history.steps.len(),
        history.devices,
        history.size,
        shrunk.steps.len(),
        shrunk.devices,
        shrunk.size,
        seconds(began)
    );
    println!("  replay: {}", shrunk.encode());
    match ran.failure {
        Some(failure) => println!(
            "  kind {}; fails {} at step {}: {}",
            shrunk.kind.name(),
            failure.check,
            failure.step,
            failure.message
        ),
        None => println!("  kind {}; passed when replayed", shrunk.kind.name()),
    }
    for line in lines {
        println!("{line}");
    }
    println!();
    Some(())
}

/// `bench-store twin`: the device side of `--race oracle`.
#[expect(
    clippy::too_many_lines,
    reason = "the command's three forms and its summary"
)]
pub fn run(args: &[String]) -> ExitCode {
    let began = Instant::now();
    bench_trace::phased();
    if args.first().map(String::as_str) == Some("rooms") {
        return if rooms::command(args.get(1..).unwrap_or_default()) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("drain") {
        let number = |at: usize, or: usize| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let seed = u32::try_from(number(3, 7)).unwrap_or(7);
        return if drain::drains(number(1, 200), number(2, 200), seed) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("inserts") {
        let count = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(200);
        return if inserts::inserts(count) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("rekeyed") {
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(1, 1), number(2, 1));
        let mut counted = inserts::Rekeyed::default();
        let mut failed = 0;
        for seed in from..from.saturating_add(count) {
            let (case, failure) = inserts::rekeyed(seed);
            counted.add(&case);
            if let Some(failure) = failure {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
        }
        println!("rekeyed: {}; {failed} failed", counted.line());
        return if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("minted") {
        let number = |at: usize, or: usize| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        return if ids::ids(number(1, 40)) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("spread") {
        return match spread::spreads() {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(error) => {
                println!("spread: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().map(String::as_str) == Some("read") {
        return match read::reads() {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(error) => {
                println!("read: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().map(String::as_str) == Some("archived") {
        return if archived::archived() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("settled") {
        return if settled::settled() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("declared") {
        return if declared::declared() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("sealed") {
        return if sealed::sealed() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("paged")
        && args.get(1).map(String::as_str) == Some("growth")
    {
        let number = |at: usize, or: usize| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        return if paged::growth(number(2, 20), number(3, 100)) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("paged") {
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(1, 1), number(2, 1));
        let mut counted = paged::Paged::default();
        let mut failed = 0;
        for seed in from..from.saturating_add(count) {
            let (case, failure) = paged::paged(seed);
            counted.add(&case);
            if let Some(failure) = failure {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
        }
        println!("paged: {}; {failed} failed", counted.line());
        return if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("burst") {
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(1, 1), number(2, 1));
        let (mut logged, mut failed) = (burst::Burst::default(), 0);
        for seed in from..from.saturating_add(count) {
            let (counted, failure) = burst::burst(seed);
            logged.add(&counted);
            if let Some(failure) = failure {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
        }
        println!("burst: {}; {failed} failed", logged.line());
        return if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("window") {
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(1, 1), number(2, 1));
        let (mut counted, mut failed) = (window::Windowed::default(), 0);
        for seed in from..from.saturating_add(count) {
            let (case, failures) = window::window(seed);
            counted.add(&case);
            for failure in failures {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
        }
        println!("window: {}; {failed} failed", counted.line());
        return if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("shown") {
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(1, 1), number(2, 1));
        let mut logged = shown::Shown::default();
        let mut failed = 0;
        for seed in from..from.saturating_add(count) {
            let (counted, failure) = shown::shown(seed);
            logged.add(&counted);
            if let Some(failure) = failure {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
        }
        println!(
            "shown: {}; {failed} failed; {} after-images kept, {} beside a retired writer's pending row",
            logged.line(),
            storage::WAS_KEPT[0].load(std::sync::atomic::Ordering::Relaxed),
            storage::WAS_KEPT[1].load(std::sync::atomic::Ordering::Relaxed)
        );
        return if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("unlanded") {
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(1, 1), number(2, 1));
        let (mut cases, mut failed) = (unlanded::Queued::default(), 0);
        for seed in from..from.saturating_add(count) {
            let (counted, failure) = unlanded::pending(seed);
            cases.cases += counted.cases;
            cases.lowered += counted.lowered;
            cases.lowered_rows += counted.lowered_rows;
            cases.retired += counted.retired;
            cases.retired_writes += counted.retired_writes;
            if let Some(failure) = failure {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
        }
        println!(
            "pending: {} case(s); {} lowered ({} queued rows lowered), {} retired ({} writes \
             checked) (log.yaml, Stated); {failed} failed",
            cases.cases, cases.lowered, cases.lowered_rows, cases.retired, cases.retired_writes
        );
        return if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("rounds") {
        let number = |at: usize, or: f64| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let rate = number(1, 1.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "small counts"
        )]
        let (pages, seeds, reads) = (
            [number(2, 2.0) as usize, number(3, 4.0) as usize],
            number(4, 10.0) as u32,
            number(5, 200.0) as usize,
        );
        let mut failed = 0;
        let mut total = row::Burst::default();
        for seed in 1..=seeds {
            let (case, failure) = row::burst(seed, rate, pages, reads);
            if let Some(failure) = failure {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
            total.reads += case.reads;
            total.records += case.records;
            total.rounds += case.rounds;
            total.round_reads += case.round_reads;
            total.most_reads = total.most_reads.max(case.most_reads);
            total.backlog += case.backlog;
            total.most_backlog = total.most_backlog.max(case.most_backlog);
            total.most_needed = total.most_needed.max(case.most_needed);
            total.over_needed += case.over_needed;
            total.past += case.past;
            total.most_past = total.most_past.max(case.most_past);
            total.renders += case.renders;
            total.unended += case.unended;
        }
        println!("{}; {failed} failed", total.line(rate, pages));
        return if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("row")
        && args.get(1).map(String::as_str) == Some("held")
        && args.get(2).map(String::as_str) == Some("older")
    {
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(3, 1), number(4, 1));
        let mut counted = row::Held::default();
        let mut failed = 0;
        for seed in from..from.saturating_add(count) {
            let (case, failure) = row::older(seed);
            counted.add(&case);
            if let Some(failure) = failure {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
        }
        println!("row held older: {}; {failed} failed", counted.line());
        return if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("row")
        && args.get(1).map(String::as_str) == Some("held")
    {
        let reopened = args.get(2).map(String::as_str) == Some("reopened");
        let at = 2 + usize::from(reopened);
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(at, 1), number(at + 1, 1));
        let mut counted = row::Held::default();
        let mut failed = 0;
        for seed in from..from.saturating_add(count) {
            let (case, failure) = row::held(seed, reopened);
            counted.add(&case);
            if let Some(failure) = failure {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
        }
        println!("row held: {}; {failed} failed", counted.line());
        return if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("row") {
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(1, 1), number(2, 1));
        let mut counted = row::Rowed::default();
        let mut failed = 0;
        for seed in from..from.saturating_add(count) {
            let (case, failure) = row::row(seed);
            counted.add(&case);
            if let Some(failure) = failure {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
        }
        println!("row: {}; {failed} failed", counted.line());
        return if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("followed") {
        return if followed::followed() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("raw") {
        return if raw::raw() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("removed") {
        return if removed::removed() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let mut model = match Model::open() {
        Ok(model) => model,
        Err(error) => {
            eprintln!("twin: {error}");
            return ExitCode::FAILURE;
        }
    };
    match args.first().map(String::as_str) {
        Some("replay") => {
            let parsed: Option<History> = args
                .get(1)
                .and_then(|text| serde_json::from_str::<Json>(text).ok())
                .and_then(|json| History::decode(&json));
            let Some(history) = parsed else {
                println!("replay: not a history");
                return ExitCode::from(2);
            };
            let (ran, lines) = ran(&history, &mut model, true);
            match &ran.failure {
                Some(failure) => println!(
                    "replay: {} at step {}: {}",
                    failure.check, failure.step, failure.message
                ),
                None => println!("replay: pass"),
            }
            println!("replay: {}", ran.aligned.line());
            for line in lines {
                println!("{line}");
            }
            return if ran.failure.is_some() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
        }
        Some("growth") => {
            let kind = args.get(1).map(String::as_str);
            let axis = args.get(2).map(String::as_str);
            return if growth::sweep(&mut model, kind, axis) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        Some("pairs") => {
            return match pairs::pairs() {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(error) => {
                    println!("pairs: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("repointed") => {
            return match pairs::repointed() {
                Ok(line) => {
                    println!("repointed: {line}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    println!("repointed: RED {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("rekey") => {
            let size = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(400);
            let records = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(8);
            let foreign = args.iter().any(|arg| arg == "foreign");
            let kind = if args.iter().any(|arg| arg == "tree") {
                Kind::Tree
            } else {
                Kind::List
            };
            return match pairs::rekey(kind, size, records, foreign) {
                Ok(usage) => {
                    println!(
                        "rekey: {} of {size} items, {records} records{}: {} allocations, {} B",
                        kind.name(),
                        if foreign { ", foreign" } else { "" },
                        usage.blocks,
                        usage.allocated
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    println!("rekey: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("seed") => {
            let seed = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(1);
            let mut history = History::draw(seed);
            if let Some(size) = args.get(2).and_then(|n| n.parse().ok()) {
                history.size = size;
                println!("seed {seed} at size {size}: {}", history.encode());
            }
            let failed = report(&history, &mut model, began).is_some();
            if !failed {
                println!("seed {seed}: pass ({})", history.kind.name());
                println!(
                    "seed {seed}: {}",
                    ran(&history, &mut model, false).0.aligned.line()
                );
            }
            return if failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
        }
        _ => {}
    }
    let count: u32 = args.first().and_then(|n| n.parse().ok()).unwrap_or(300);
    let from: u32 = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(1);
    let all = args.iter().any(|arg| arg == "all");
    let mut classes: Vec<(String, Vec<u32>)> = Vec::new();
    let (mut runs, mut commits) = (0, 0u64);
    let mut kinds: BTreeMap<&str, (u32, f64)> = BTreeMap::new();
    let mut answered = [0u64; 7];
    let mut aligned = Aligned::default();
    let mut phased = Phased::default();
    let mut first = None;
    let mut frames = [0u64; 13];
    let mut logged = shown::Shown::default();
    let mut rekeyed = inserts::Rekeyed::default();
    let mut landed = paged::Paged::default();
    let mut rowed = row::Rowed::default();
    let Some(listed) = Classes::decode(growth::REDS, false) else {
        println!("twin: RED bench/oracle/reds.json does not decode");
        return ExitCode::FAILURE;
    };
    for seed in from..from.saturating_add(count) {
        let history = History::draw(seed);
        let timed = Instant::now();
        let (ran, _) = ran(&history, &mut model, false);
        runs += 1;
        let kind = kinds.entry(history.kind.name()).or_default();
        kind.0 += 1;
        kind.1 += timed.elapsed().as_secs_f64();
        commits += u64::from(ran.commits);
        answered[0] += ran.replaced;
        answered[1] += ran.retracted;
        answered[2] += ran.moved;
        answered[3] += ran.renamed;
        frames[0] += u64::from(ran.peered);
        for (held, count) in frames.iter_mut().skip(1).zip(ran.frames) {
            *held += count;
        }
        if ran.peered {
            frames[10] += ran.cuts;
            frames[11] += u64::from(ran.rotations);
            frames[12] += ran.marks;
        }
        answered[4] += ran.cuts;
        answered[5] += u64::from(ran.rotations);
        answered[6] += ran.marks;
        aligned.add(ran.aligned);
        phased.merge(&ran.phased);
        let (counted, failed) = shown::shown(seed);
        logged.add(&counted);
        let failed = failed.map(|message| Failure {
            step: 0,
            check: "shown",
            message,
        });
        let (counted, cut) = inserts::rekeyed(seed);
        rekeyed.add(&counted);
        let cut = cut.map(|message| Failure {
            step: 0,
            check: "rekeyed",
            message,
        });
        let (counted, lost) = paged::paged(seed);
        landed.add(&counted);
        let lost = lost.map(|message| Failure {
            step: 0,
            check: "paged",
            message,
        });
        let (_, own) = unlanded::pending(seed);
        let own = own.map(|message| Failure {
            step: 0,
            check: "unlanded",
            message,
        });
        let (counted, torn) = row::row(seed);
        rowed.add(&counted);
        let torn = torn.map(|message| Failure {
            step: 0,
            check: "row",
            message,
        });
        let Some(failure) = ran.failure.or(failed).or(cut).or(lost).or(own).or(torn) else {
            continue;
        };
        let key = failure.shape(history.unstarted);
        if let Some((_, seeds)) = classes.iter_mut().find(|(held, _)| *held == key) {
            seeds.push(seed);
            continue;
        }
        let known = listed.owner(&key).is_some();
        classes.push((key, vec![seed]));
        if known {
            continue;
        }
        first.get_or_insert_with(|| seconds(began));
        println!(
            "seed {seed} ({}, size {}): {} at step {}/{}: {} [{} from start, history {runs}]",
            history.kind.name(),
            history.size,
            failure.check,
            failure.step,
            history.steps.len(),
            failure.message,
            seconds(began)
        );
        report(&history, &mut model, began);
        if !all {
            break;
        }
    }
    let mut unlisted = 0;
    for (key, seeds) in &classes {
        let shown: Vec<String> = seeds.iter().take(12).map(u32::to_string).collect();
        let owner = listed.owner(key);
        unlisted += usize::from(owner.is_none());
        println!(
            "class {key}: {} seed(s): {}{}",
            seeds.len(),
            shown.join(" "),
            owner.map_or_else(String::new, |owner| format!("; listed, owner {owner}"))
        );
    }
    let ran = from..from.saturating_add(runs);
    let mut stale = 0;
    for (key, seed, owner) in &listed.rows {
        if ran.contains(seed) && !classes.iter().any(|(held, _)| held == key) {
            stale += 1;
            println!(
                "class RED {key} (seed {seed}, owner {owner}) is no longer red: delete its row in bench/oracle/reds.json"
            );
        }
    }
    let wall = began.elapsed().as_secs_f64();
    let kinds: Vec<String> = kinds
        .iter()
        .map(|(kind, (n, took))| format!("{n} {kind} in {took:.2} s"))
        .collect();
    println!(
        "twin: {runs} histories ({}), {commits} commits, {} replaced, {} retracted, {} ran at head, {} minted refs renamed, {} power cuts, {} fresh writers, {} marker fences, {unlisted} failure class(es), {} listed; wall {wall:.2} s; {:.1} histories/s; model {} lines, {} checks; first failure {}",
        kinds.join(", "),
        answered[0],
        answered[1],
        answered[2],
        answered[3],
        answered[4],
        answered[5],
        answered[6],
        classes.len() - unlisted,
        f64::from(runs) / wall,
        model.lines,
        model.checks,
        first.unwrap_or_else(|| "none".to_owned())
    );
    println!(
        "twin: {} after-images kept, {} beside a retired writer's pending row (revisions.yaml, Shown)",
        storage::WAS_KEPT[0].load(std::sync::atomic::Ordering::Relaxed),
        storage::WAS_KEPT[1].load(std::sync::atomic::Ordering::Relaxed)
    );
    println!("twin: {}", logged.line());
    println!("twin: {}", rekeyed.line());
    println!("twin: {}", landed.line());
    println!("twin: {}", rowed.line());
    println!("twin: {}", aligned.line());
    println!("twin: {}", phased.line(&aligned));
    println!(
        "twin: {} peered histories ({} power cuts, {} fresh writers, {} marker fences), {} frames delivered, {} placed, {} delivered again, {} pushes held on a placed record, {} sends held by a shut gate, {} placed at a counter another writer's frame holds, {} placed records of a retired writer, {} still pending at the end, {} retired writers named sealed (Peered, Sealed)",
        frames[0],
        frames[10],
        frames[11],
        frames[12],
        frames[1],
        frames[2],
        frames[3],
        frames[4],
        frames[5],
        frames[6],
        frames[7],
        frames[8],
        frames[9]
    );
    let grown = growth::sweep(&mut model, None, None);
    let named = declared::declared();
    let refiled = settled::settled();
    let renamed = followed::followed();
    let unraw = raw::raw();
    let repointed = match pairs::repointed() {
        Ok(line) => {
            println!("repointed: {line}");
            true
        }
        Err(error) => {
            println!("repointed: RED {error}");
            false
        }
    };
    let roomed = rooms::seeded(from, runs);
    if unlisted == 0
        && stale == 0
        && grown
        && named
        && refiled
        && renamed
        && unraw
        && repointed
        && roomed
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
