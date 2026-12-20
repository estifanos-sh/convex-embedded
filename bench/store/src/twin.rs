//! `bench-store twin [count] [from] [all]` (the histories, then the growth sweep, `twin/growth.rs`),
//! `twin growth [kind] [axis]`, `twin tails [kind] [rounds]` (the tail gate's rule, `twin/growth.rs`),
//! `twin seed <n> [size]`, `twin replay '<json>'`: the
//! whole-system oracle's device side (`twin pairs`, `twin rekey` and `twin repointed`: the
//! hand-built re-keys of `twin/pairs.rs`; `twin removed`: a held field's removal, `twin/removed.rs`; `twin reborn`: a held text's seed and view once its last record leaves, `twin/reborn.rs`; `twin raw`: a held field raw and back after a re-key, `twin/raw.rs`; `twin followed`: an `_id` a read gave
//! written after a rename of its writer, `twin/followed.rs`; `twin declared`: the argument a push names
//! for each field a call declaring one wrote, `twin/declared.rs`; `twin settled`: a held field
//! refiled with its row when the row's insert settles, `twin/settled.rs`; `twin archived`: a refused
//! held record's archive, `twin/archived.rs`; `twin retired`: a chunk answer beside a retired
//! writer's record its status did not admit, `twin/retired.rs`; `twin restart [from] [count]`: a held field written
//! after its store reopens, `twin/restart.rs`; `twin drain [keystrokes] [prefill] [seed]`: the product check `drain-text`
//! hand built in `twin/drain.rs`; `twin inserts [inserts]`: the product check `inserts` over a list or tree nested in an object and a list of objects, `twin/inserts.rs`; `twin rekeyed [from] [count]`: each seed's drawn case of it alone, which every history also runs; `twin rooms [from] [count]`, `twin rooms probes [probe]`: two principals' devices sharing one audience over simulated peer links, each end held to plain Convex, `twin/rooms.rs`, whose seeds and probes every run also runs under the device's own room rule). A history (`twin/history.rs`, the TypeScript oracle's draw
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
//! keyed at mint), a list, a tree (half declaring each node's `v` as a `Cell`,
//! docs/spec/fields/kinds.yaml, Values; docs/spec/fields/merge.yaml, Holds), a map, and an object
//! (a map of a text, a list, a tree and a nested map with a text of its own: several containers a
//! field), and two of its own: a rich text and a paper (a rich title, blocks naming their rows by
//! `ref`, plain keys). A paper's
//! replayed handler names each row its record minted by the id the deployment files it under,
//! answered replaced (docs/spec/storage/ids.md, Named). A write's replayed handler is
//! drawn as the TypeScript oracle draws it, so a push is answered applied, replaced (its handler
//! wrote more, the deployment's correction in the chunks the answer carries, the view it showed
//! kept as a revision: docs/spec/mutations/revisions.yaml, Archive) or retracted (its
//! handler kept what it read, the record out of the view at once; docs/spec/fields/log.yaml,
//! Prepared). A write drawn to flip is answered applied while the stand-in's fold refuses it and
//! marks it: the marker stands until a call forgets it, lands with every landing and ahead of every
//! answer, and the record ends refused whichever comes first (docs/spec/fields/log.yaml,
//! Flipped). A failure is shrunk as the TypeScript shrinker does: devices, the seed's size, each
//! write's handler drawn plain, then steps by halves.

mod archived;
mod declared;
mod deployment;
mod drain;
mod followed;
mod gaps;
mod growth;
mod history;
mod ids;
mod inserts;
mod model;
mod note;
mod pairs;
mod raw;
mod read;
mod reborn;
mod removed;
mod restart;
mod retired;
mod rooms;
mod scanned;
mod settled;
mod spread;
mod values;
mod walked;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use remote::held::{
    Answer, Chunks, Code, Delivery, Fields, Held, Marker, Page, Resumed, Settled, Transition,
    Verdict, Version,
};
use sequence::Writer;
use serde_json::Value as Json;
use storage::held::{Doc, Field, Mutation, Phase, Remnant, Tip};
use storage::{EmbeddedStore, FieldAt, StoreSchema};
use value::Value;

use deployment::{Called, Deployment, Judge, Ran as Wrote, held};
use history::{Handler, History, SIZES, Step};
use model::Model;
use values::{By, Intent, Tokens, hosted, observe, shown};

type Out<T> = Result<T, String>;

/// The status each retired writer answers.
type Statuses = Vec<(Writer, remote::held::Admission)>;

const NAME: &str = "body";

/// The mutations every device ran before its first record of the field, none touching it: a
/// record's push, which a status and a chunk answer admit through and the driver's front names,
/// is its counter past them, as held counter 1 is mutation 9 (docs/spec/sync/reclaim.yaml, Wait).
pub(super) const SKEW: i64 = 8;

/// The dictionary index of a device's first fresh writer, past every device's and outside
/// writer's (`lean/Embedded/Cut.lean`, `fresh`).
const FRESH: u32 = 1000;

/// Shrunk histories every run replays beside its draws, so a change to the draw never loses the
/// failure each one found. Seed 286: a bare push's record answered replaced names its items
/// under the judge's index in a row of another digest than the device's render, and a record
/// written after a power cut sets one of them (docs/spec/fields/log.yaml, Born). Seed 251:
/// a chunk answer of the retired writer lands while its admitted record waits unanswered
/// (docs/spec/sync/reclaim.yaml, Wait). Seed 1330: a born call's record drawn to flip, its
/// answer lost to a power cut and the call sent again (docs/spec/fields/log.yaml, Born).
/// Seed 470: docs/spec/mutations/admission.yaml, Reminted.
const KEPT: &[&str] = &[
    r#"{"seed":286,"kind":"list","size":5,"devices":1,"steps":[{"t":"write","d":0,"pick":0.056656476808711886,"at":0.9343745075166225,"run":0.809860264416784},{"t":"write","d":0,"pick":0.007189565105363727,"at":0.6295718909241259,"run":0.2491203632671386},{"t":"write","d":0,"pick":0.059304338647052646,"at":0.681174831930548,"run":0.4543174437712878},{"t":"fly","d":0},{"t":"write","d":0,"pick":0.3610225236043334,"at":0.14031238062307239,"run":0.6749759456142783},{"t":"refuse","d":0,"pick":0.5997418933548033,"at":0.567169141722843},{"t":"cut","d":0},{"t":"write","d":0,"pick":0.8489571996033192,"at":0.7313190069980919,"run":0.1457100505940616}],"unstarted":true,"named":true,"keys":4,"born":true}"#,
    r#"{"seed":251,"kind":"text","size":0,"devices":1,"steps":[{"t":"write","d":0,"pick":0.537516464246437,"at":0.5032000858336687,"run":0.42223371053114533},{"t":"fly","d":0},{"t":"hosted","pick":0.07807183382101357,"at":0.32956305937841535,"stale":4},{"t":"cut","d":0}],"unstarted":true,"named":false,"keys":4,"born":true}"#,
    r#"{"seed":1330,"kind":"list","size":0,"devices":1,"steps":[{"t":"flip","d":0,"pick":0.22233444778248668,"at":0.2064973080996424},{"t":"fly","d":0},{"t":"cut","d":0}],"unstarted":true,"named":false,"keys":4,"born":true}"#,
    r#"{"seed":470,"kind":"rich","size":0,"devices":2,"steps":[{"t":"write","d":1,"pick":0.5480141146108508,"at":0.5517738244961947,"run":0.05766024417243898},{"t":"hosted","pick":0.3082992776762694,"at":0.0055144354701042175,"stale":1},{"t":"reopen","d":1},{"t":"push","d":1,"stale":4},{"t":"restore","d":1},{"t":"write","d":1,"pick":0.687705225078389,"at":0.6928863495122641,"run":0.0},{"t":"reconnect","d":1},{"t":"push","d":1,"stale":0},{"t":"restore","d":1},{"t":"reconnect","d":1},{"t":"push","d":1,"stale":0},{"t":"cut","d":1},{"t":"reconnect","d":1},{"t":"push","d":1,"stale":0}],"unstarted":true,"named":false,"keys":4,"born":false}"#,
];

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

    /// Its class: its check, where it was read, and what differed, without the tokens
    /// (`main.ts`, `shape`).
    fn shape(&self, unstarted: bool) -> String {
        let (place, what) = self
            .message
            .split_once(": ")
            .unwrap_or((self.message.as_str(), ""));
        let what = erase(what.split_once(" (record ").map_or(what, |(what, _)| what));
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
    judge: Judge,
    handler: Handler,
    /// The deployment's version whose commit folded it.
    folded: Option<u32>,
    fate: Fate,
    /// A refusal the model does not apply it past, none where it applies.
    excused: Option<Excused>,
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
    /// What its last fence synced of what the twin keeps beside the store, which a power cut
    /// takes it back to.
    fenced: Option<Fenced>,
    /// docs/spec/sync/reclaim.yaml, Copies; with how many of its writers were sealed then
    copy: Option<(Fenced, usize)>,
}

#[derive(Clone)]
struct Fenced {
    records: Vec<Kept>,
    archived: BTreeSet<i64>,
    at: u32,
    writer: Writer,
    index: u32,
    replica: [u8; 16],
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
            let probe = growth::Probe::now(Some(store));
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
            let probe = growth::Probe::now(Some(store));
            let owes = maintenance.idle().map_err(held)?;
            probe.stepped(Some(store), growth::IDLE);
            if !owes {
                return Ok(());
            }
        }
    }

    fn new(kind: &sequence::Kind, row: &Value, index: u32, dir: &std::path::Path) -> Out<Self> {
        let writer = Writer::replica(&format!("twin device {index}"));
        let mut field = Field::seed(kind, Some(row)).map_err(held)?;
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
            fenced: None,
            copy: None,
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
        (writer, u64::try_from(front + SKEW).unwrap_or_default())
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
    /// judge is the deployment's, so no cut or copy takes it back.
    fn unflipped(&mut self, records: &[(String, i64, Vec<sequence::chunk::fold::Edited>)]) {
        let kept = self
            .fenced
            .iter_mut()
            .chain(self.copy.iter_mut().map(|(copy, _)| copy))
            .flat_map(|fenced| fenced.records.iter_mut())
            .chain(self.records.iter_mut());
        for kept in kept {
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

    /// A fence: the store's files as a power cut keeps them, and what the twin keeps beside.
    fn fence(&mut self) -> Out<()> {
        if let Some(store) = &self.store {
            store.replica().fence().map_err(held)?;
        }
        self.fenced = Some(self.kept("fenced")?);
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Copies
    fn copied(&mut self, sealed: &BTreeMap<Writer, u32>) -> Out<()> {
        let seals = self.sealed(sealed);
        self.copy = Some((self.kept("copy")?, seals));
        Ok(())
    }

    /// How many of its writers `sealed` names.
    fn sealed(&self, sealed: &BTreeMap<Writer, u32>) -> usize {
        self.indexes
            .iter()
            .filter(|(writer, _)| sealed.contains_key(writer))
            .count()
    }

    /// The store's files under `{db}.{name}`, and what the twin keeps beside.
    fn kept(&self, name: &str) -> Out<Fenced> {
        let kept = PathBuf::from(format!("{}.{name}", self.db));
        std::fs::remove_dir_all(&kept).ok();
        std::fs::create_dir_all(&kept).map_err(|error| error.to_string())?;
        for file in files(&self.db)? {
            let name = file.file_name().ok_or("a store file with no name")?;
            std::fs::copy(&file, kept.join(name)).map_err(|error| error.to_string())?;
        }
        Ok(Fenced {
            records: self.records.clone(),
            archived: self.archived.clone(),
            at: self.at,
            writer: self.writer,
            index: self.index,
            replica: self.replica,
        })
    }

    /// The device loses power: its store is what its last fence synced, a call on the wire lost
    /// with its answer; it opens again with `fresh` where its marker was set.
    fn cut(&mut self) -> Out<()> {
        let fenced = self.fenced.clone().ok_or("a cut before any fence")?;
        self.back(fenced, "fenced")
    }

    /// The store's files put back as `{db}.{name}` kept them, a call on the wire lost with its
    /// answer.
    fn back(&mut self, fenced: Fenced, name: &str) -> Out<()> {
        drop(self.store.take());
        self.flight = None;
        for file in files(&self.db)? {
            std::fs::remove_file(file).map_err(|error| error.to_string())?;
        }
        let kept = PathBuf::from(format!("{}.{name}", self.db));
        let dir = kept.parent().ok_or("a store with no directory")?;
        for entry in std::fs::read_dir(&kept).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            std::fs::copy(entry.path(), dir.join(entry.file_name()))
                .map_err(|error| error.to_string())?;
        }
        self.records = fenced.records;
        self.archived = fenced.archived;
        self.at = fenced.at;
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
                let [unfolded, owed] = store.maintenance().closing().map_err(held)?;
                let probe = growth::Probe::now(None);
                store.close().map_err(held)?;
                probe.closed(unfolded + owed);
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
        let mut driver = Held::resume(self.writer, &resumed);
        driver.hold(NAME);
        driver.placed(
            field
                .placed()
                .into_iter()
                .map(|(dot, writer)| storage::PlacedHeld {
                    field: NAME.to_owned(),
                    dot,
                    writer,
                })
                .collect(),
        );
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
    /// Power cuts so far, the fresh writers the devices opened under, and the fences that set
    /// a marker.
    cuts: u64,
    rotations: u32,
    marks: u64,
    /// docs/spec/sync/reclaim.yaml, Copies, Taken
    restores: u64,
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
    reminted: u64,
    renamed: u64,
    /// Power cuts drawn, the fresh writers opened, and the marker's fences.
    cuts: u64,
    rotations: u32,
    marks: u64,
    /// docs/spec/sync/reclaim.yaml, Copies, Taken
    restores: u64,
    takens: u64,
    rekeys: u64,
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
            cuts: 0,
            rotations: 0,
            marks: 0,
            restores: 0,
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
        Ran {
            failure,
            commits: self.deployment.version,
            aligned: self.aligned,
            phased: std::mem::take(&mut self.phased),
            replaced: self.deployment.replaced,
            retracted: self.deployment.retracted,
            moved: self.deployment.moved,
            reminted: self.deployment.reminted,
            renamed: self.renamed,
            cuts: self.cuts,
            rotations: self.rotations,
            marks: self.marks,
            restores: self.restores,
            takens: self.takens,
            rekeys: self.rekeys,
        }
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
            let index = first.saturating_add(u32::try_from(d + past).unwrap_or(u32::MAX));
            let mut device = Device::new(&self.kind, &row, index, &self.dir)?;
            device.at = self.deployment.version;
            self.deployment.name(index, device.writer.tie());
            device.fence()?;
            device.copied(&self.sealed)?;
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
            Step::Flip { d, pick, at } => self.write(d, (pick, at), Judge::Flipped, Handler::As),
            Step::Refuse { d, pick, at } => {
                if !self.devices.get(d).is_some_and(|device| device.online) {
                    return Ok(());
                }
                self.write(d, (pick, at), Judge::Refused, Handler::As)?;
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
            Step::Restore { d } => self.restore(d),
            Step::Idle { d } => self.guard(self.devices.get(d).map_or(Ok(()), Device::idle)),
            Step::Fly { d } => self.launch(d),
            Step::Ranked { d } => self.ranked(d),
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
            device.persist()
        })();
        probe.add(device.store.as_ref());
        ranked.map_err(|error| Failure::of(step, format!("d{account}'s rank: {error}")))?;
        self.hold(d, "own view after its rank")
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
        let push = device.records.last().map_or(1, |kept| kept.counter + 1) + SKEW;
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
            if counter.is_some_and(|counter| counter + SKEW != push) {
                return Err(format!("its write took {counter:?}, not push {push}"));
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
        device.records.push(Kept {
            counter,
            seed,
            intent: intent.clone(),
            judge,
            handler,
            folded: None,
            fate: Fate::Unsent,
            excused: None,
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

    /// `fly`: the device's unsent records on the wire, committed at once, their answer held.
    fn launch(&mut self, d: usize) -> Result<(), Failure> {
        let device = self.device(d)?;
        if !device.online || device.flight.is_some() || !self.ready(d)? {
            return Ok(());
        }
        let flown = self.fly(d, false);
        let flight = self.guard(flown)?;
        self.say(match &flight {
            Flight::Committed(committed) => format!(
                "d{} flew, committed at {}: {}",
                d + 1,
                committed.version,
                committed.said.join(", ")
            ),
            Flight::Rekeyed => format!("d{} flew, rekeyed", d + 1),
        });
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
                .and_then(|counter| u64::try_from(*counter + SKEW).ok()),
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
                    .and_then(|counter| u64::try_from(*counter + SKEW).ok()),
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
            for retired in &field.owners().retired {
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
        self.carried = call.records.len() as u64;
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
            self.deployment.name(unnamed, tie);
            (unnamed, tie)
        } else {
            (device.index_of(call.writer), tie)
        };
        let sent = (call.records.as_slice(), call.pairs.as_slice());
        self.markers
            .retain(|marker| !call.forget.contains(&marker.id));
        let Called::Ran(mut verdicts) =
            self.deployment
                .push(whom, sent, (&judge, &handler, &seed), &mut draw)?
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
                .push(whom, sent, (&judge, &handler, &seed), &mut draw)?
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
        if let Chunks::Started { admitted, .. } = &mut chunks {
            *admitted = None;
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
        let settled = device
            .held
            .answer(&mut device.fields, Answer::Rekeyed)
            .map_err(|error| format!("its rekey: {error}"))?;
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
            device.held.answer(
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
            .rotate()
            .map_err(held)?;
        let fresh = Writer::replica(&value::Hex::encode(&rotated.id));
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
        device.replica = rotated.id;
        let unkeyed: Vec<i64> = refused.iter().map(|unkeyed| unkeyed.counter).collect();
        for kept in &mut device.records {
            if unkeyed.contains(&kept.counter) {
                kept.fate = Fate::Refused(Code::Rejected);
            }
        }
        device.queue.retain(|counter| !unkeyed.contains(counter));
        device.persist()?;
        device.fence()?;
        self.deployment.name(index, fresh.tie());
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

    /// docs/spec/sync/reclaim.yaml, Copies: the device's store goes back to its last clean copy,
    /// one that writes under the writer the device still writes as.
    fn restore(&mut self, d: usize) -> Result<(), Failure> {
        let sealed = self.sealed.clone();
        let device = self.device(d)?;
        let seals = device.sealed(&sealed);
        let Some((copy, _)) = device
            .copy
            .clone()
            .filter(|(copy, at)| copy.writer == device.writer && *at == seals)
        else {
            self.say(format!("d{} holds no clean copy under its writer", d + 1));
            return Ok(());
        };
        self.restores += 1;
        let kind = self.kind.clone();
        let restored = self.device(d)?.back(copy, "copy");
        self.guard(restored)?;
        let opened = self.reopened(d, &kind, false)?;
        let device = self.device(d)?;
        let carried = device.unsettled();
        self.carried = carried;
        if let Some(lost) = self.guard(opened)? {
            return Err(self.fail(
                "lost",
                format!("d{}'s store after a restore: {lost}", d + 1),
            ));
        }
        // docs/spec/storage/durability.md, Names
        let fenced = self.device(d)?.fence();
        self.guard(fenced)?;
        let copied = self
            .model
            .send(&format!("copy copy{d} at{d}"))
            .and_then(|()| self.model.send(&format!("copy at{d} fence{d}")));
        self.guard(copied)?;
        self.hold(d, "view after a restore")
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
            let sealed = self.sealed.clone();
            let device = self.device(d)?;
            let fenced = device.fence().and_then(|()| device.copied(&sealed));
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

fn ran(history: &History, model: &mut Model, log: bool) -> (Ran, Vec<String>) {
    let mut system = System::new(history, history.schema(), model, log);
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
    if args.first().map(String::as_str) == Some("retired") {
        return if retired::retired() {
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
    if args.first().map(String::as_str) == Some("restart") {
        let number = |at: usize, or: u32| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let (from, count) = (number(1, 1), number(2, 1));
        let mut counted = restart::Restarted::default();
        let mut failed = 0;
        for seed in from..from.saturating_add(count) {
            let (case, failure) = restart::restart(seed);
            counted.add(&case);
            if let Some(failure) = failure {
                failed += 1;
                println!("seed {seed}: {failure}");
            }
        }
        println!("restart: {}; {failed} failed", counted.line());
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
    if args.first().map(String::as_str) == Some("gaps") {
        return if gaps::gaps() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("walked") {
        return if walked::walked_rows() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if args.first().map(String::as_str) == Some("scanned") {
        return if scanned::scanned() {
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
    if args.first().map(String::as_str) == Some("reborn") {
        return if reborn::reborn() {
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
        Some("tails") => {
            let kind = args.get(1).map(String::as_str);
            let rounds = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(200);
            return if growth::tails(&mut model, kind, rounds) {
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
                println!("seed {seed}: pass ({})", history.label());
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
    let mut answered = [0u64; 11];
    let mut aligned = Aligned::default();
    let mut phased = Phased::default();
    let mut first = None;
    let mut rekeyed = inserts::Rekeyed::default();
    let Some(listed) = Classes::decode(growth::REDS, false) else {
        println!("twin: RED bench/oracle/reds.json does not decode");
        return ExitCode::FAILURE;
    };
    for seed in from..from.saturating_add(count) {
        let history = History::draw(seed);
        let timed = Instant::now();
        let (ran, _) = ran(&history, &mut model, false);
        runs += 1;
        let kind = kinds.entry(history.label()).or_default();
        kind.0 += 1;
        kind.1 += timed.elapsed().as_secs_f64();
        commits += u64::from(ran.commits);
        answered[0] += ran.replaced;
        answered[1] += ran.retracted;
        answered[2] += ran.reminted;
        answered[3] += ran.renamed;
        answered[4] += ran.cuts;
        answered[5] += u64::from(ran.rotations);
        answered[6] += ran.marks;
        answered[7] += ran.restores;
        answered[8] += ran.takens;
        answered[9] += ran.moved;
        answered[10] += ran.rekeys;
        aligned.add(ran.aligned);
        phased.merge(&ran.phased);
        let (counted, cut) = inserts::rekeyed(seed);
        rekeyed.add(&counted);
        let cut = cut.map(|message| Failure {
            step: 0,
            check: "rekeyed",
            message,
        });
        let Some(failure) = ran.failure.or(cut) else {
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
            history.label(),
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
    let mut kept = 0;
    for text in KEPT {
        let Some(history) = serde_json::from_str::<Json>(text)
            .ok()
            .and_then(|json| History::decode(&json))
        else {
            kept += 1;
            println!("twin: RED a kept history does not decode");
            continue;
        };
        if let Some(failure) = ran(&history, &mut model, false).0.failure {
            kept += 1;
            println!(
                "twin: RED kept history of seed {}: {} at step {}: {}",
                history.seed, failure.check, failure.step, failure.message
            );
        }
    }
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
        "twin: {runs} histories ({}), {commits} commits, {} replaced, {} retracted, {} answered from a receipt minted again, {} minted refs renamed, {} power cuts, {} fresh writers, {} marker fences, {} restored copies, {} answered taken, {} ran at head, {} rekeyed, {} failure class(es), {} listed; wall {wall:.2} s; {:.1} histories/s; model {} lines, {} checks; first failure {}",
        kinds.join(", "),
        answered[0],
        answered[1],
        answered[2],
        answered[3],
        answered[4],
        answered[5],
        answered[6],
        answered[7],
        answered[8],
        answered[9],
        answered[10],
        unlisted + kept,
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
    println!("twin: {}", rekeyed.line());
    println!("twin: {}", aligned.line());
    println!("twin: {}", phased.line(&aligned));
    let grown = growth::sweep(&mut model, None, None);
    let tailed = growth::tails(&mut model, None, 101);
    let named = declared::declared();
    let refiled = settled::settled();
    let renamed = followed::followed();
    let unraw = raw::raw();
    let unborn = reborn::reborn();
    let scans = scanned::scanned();
    let gapped = gaps::gaps();
    let unwalked = walked::walked_rows();
    let backlogged = crate::scale::tails::backlogged();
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
        && kept == 0
        && stale == 0
        && grown
        && tailed
        && named
        && refiled
        && renamed
        && unraw
        && unborn
        && scans
        && gapped
        && unwalked
        && backlogged
        && repointed
        && roomed
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
