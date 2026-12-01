//! `bench-store twin [count] [from] [all]` (the histories, then the growth sweep, `twin/growth.rs`),
//! `twin growth [kind] [axis]`, `twin seed <n> [size]`, `twin replay '<json>'`: the
//! whole-system oracle's device side (`twin pairs` and `twin rekey`: the hand-built re-keys of
//! `twin/pairs.rs`; `twin removed`: a held field's removal, `twin/removed.rs`; `twin archived`: a refused
//! held record's archive, `twin/archived.rs`; `twin drain [keystrokes] [prefill] [seed]`: the product check `drain-text`
//! hand built in `twin/drain.rs`). A history (`twin/history.rs`, the TypeScript oracle's draw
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
//! outbox's (its push lane walks them again), and the view is the one stored. At the end every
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
mod deployment;
mod drain;
mod growth;
mod history;
mod ids;
mod model;
mod pairs;
mod read;
mod removed;
mod spread;
mod values;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use remote::held::{
    Answer, Chunks, Code, Fields, Held, Page, Resumed, Settled, Transition, Verdict,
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

const NAME: &str = "body";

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

struct Kept {
    counter: i64,
    intent: Intent,
    refuse: bool,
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
    chunks: Chunks,
    /// Each record's fate as its verdict sets it, and the counters answered replaced.
    fates: Vec<(i64, Fate, Option<u32>)>,
    replaced: Vec<i64>,
    said: Vec<String>,
    ops: usize,
    /// The call held the field bare (docs/spec/fields/log.yaml, Born).
    bare: bool,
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

fn opened(db: &str) -> Out<EmbeddedStore> {
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store =
        EmbeddedStore::open(db, "", "identity", [9; 32], bench_trace::KEY, now).map_err(held)?;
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
        field.write_as(writer);
        let mut held = Held::new(writer);
        held.hold(NAME);
        let mut fields = Fields::new();
        fields.insert(NAME.to_owned(), field);
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let db = dir
            .join(format!("device{index}.db"))
            .to_string_lossy()
            .into_owned();
        let mut device = Self {
            index,
            writer,
            store: Some(opened(&db)?),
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
        };
        device.persist()?;
        Ok(device)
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

    /// The process ends (`close` false: without closing its store) and the store opens again:
    /// the field from what it stored, the driver's held state resumed as the reopened core
    /// resumes it (`remote/src/driver/dispatch.rs`, `resumed`).
    fn reopen(&mut self, kind: &sequence::Kind, close: bool) -> Out<Option<String>> {
        if let Some(store) = self.store.take() {
            if close {
                store.close().map_err(held)?;
            }
            drop(store);
        }
        self.fields.clear();
        let store = opened(&self.db)?;
        let stored = store
            .held()
            .read(at())
            .map_err(held)?
            .ok_or("no held field stored")?;
        let mut field = Field::open(kind, &stored).map_err(held)?;
        field.write_as(self.writer);
        let mut resumed = Vec::new();
        let mut queue = Vec::new();
        for record in field.recorded() {
            if record.phase == Phase::Local {
                queue.push(record.counter);
            } else {
                resumed.push(Resumed {
                    name: NAME.to_owned(),
                    counter: record.counter,
                    writer: record.writer,
                    answered: true,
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
        self.held = driver;
        self.queue = queue;
        field.name(self.session);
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

    /// The bytes of `chunks`' documents and shelves.
    fn answer(chunks: &Chunks) -> u64 {
        match chunks {
            Chunks::Unstarted { .. } => 0,
            Chunks::Started {
                containers, docs, ..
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
                "; {n} landings of a started answer that re-key nothing, {} allocations {} B each, of a {} B answer",
                each(blocks),
                each(bytes),
                each(answers)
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
                device.field()?.name(self.history.session);
            }
            self.deployment.name(index, device.writer.tie());
            self.devices.push(device);
            self.model.send(&format!("copy main at{d}"))?;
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
            Step::Fly { d } => self.launch(d),
            Step::Session { d, place } => {
                let device = self.device(d)?;
                device.session = place;
                let named = device.field().map(|field| field.name(place));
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
        let device = self.device(d)?;
        device.held.author(NAME, counter, 0);
        device.queue.push(counter);
        device.records.push(Kept {
            counter,
            intent: intent.clone(),
            refuse,
            handler,
            folded: None,
            fate: Fate::Unsent,
            excused: None,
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
        let chunks = self.deployment.chunks(device.writer, device.index, None)?;
        let rows = if page.row.is_none() {
            vec![(NAME.to_owned(), page.digest, self.deployment.value.clone())]
        } else {
            Vec::new()
        };
        let transition = Transition {
            ts: u64::from(version),
            pages: vec![(NAME.to_owned(), page)],
            rows,
            chunks: vec![(NAME.to_owned(), chunks)],
            ..Transition::default()
        };
        let foreign = device.foreign(self.deployment.first())?;
        let was = device.rekeyed();
        let answer = transition
            .chunks
            .iter()
            .map(|(_, chunks)| Aligned::answer(chunks))
            .sum();
        bench_trace::phases::clear();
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
    /// its keys wait on one.
    fn ready(&mut self, d: usize) -> Result<bool, Failure> {
        let device = self.device(d)?;
        if device.queue.is_empty() {
            return Ok(false);
        }
        let keyed = device.held.keys(&mut device.fields, NAME, None, false);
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
            let keyed = device.held.keys(&mut device.fields, NAME, None, false);
            if !self.guard(keyed.map_err(|error| error.to_string()))? {
                self.say(format!("d{} still waits", d + 1));
                self.hold(d, "view while it waits")?;
                return Ok(false);
            }
        }
        Ok(true)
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
        let device = self.devices.get_mut(d).ok_or("no device")?;
        let probe = growth::Probe::now(device.store.as_ref());
        let mut cursor = None;
        let mut fence = false;
        let mut entries = Vec::with_capacity(device.queue.len());
        for counter in &device.queue {
            let minted = device
                .held
                .minted(&mut device.fields, NAME, *counter, &mut cursor)
                .map_err(|error| format!("its mint: {error}"))?;
            fence |= minted.3;
            entries.push((NAME.to_owned(), *counter));
        }
        let call = device
            .held
            .fly(&mut device.fields, &entries, fence)
            .map_err(|error| format!("its call: {error}"))?;
        probe.add(device.store.as_ref());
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
        let (tokens, count) = (&mut self.tokens, &mut self.renamed);
        let mut more: BTreeMap<i64, Intent> = BTreeMap::new();
        let mut draw = |counter: i64, expected: &Value| {
            let (next, intent) = handled(kind, handlers.get(&counter), (tokens, count), expected);
            if let Some(intent) = intent {
                more.insert(counter, intent);
            }
            next
        };
        let tie = device.writer.tie();
        let whom = if bare {
            let unnamed = self.deployment.unnamed();
            self.deployment.name(unnamed, tie);
            (unnamed, tie)
        } else {
            (device.index, tie)
        };
        let sent = (call.records.as_slice(), call.pairs.as_slice());
        let mut verdicts = self
            .deployment
            .push(whom, sent, (&refused, &handler), &mut draw)?;
        if lost {
            verdicts = self
                .deployment
                .push(whom, sent, (&refused, &handler), &mut draw)?;
        }
        let version = self.deployment.version;
        let (said, fates) = judged(
            (d, device, &mut *self.model),
            &call.records,
            &verdicts,
            (&more, &self.deployment.unkeyed, whom.0, version),
        )?;
        let chunks = if bare {
            self.deployment.bare()?;
            Chunks::Unstarted {
                page: self.deployment.page(),
                own: Some(whom.0),
            }
        } else {
            self.deployment.chunks(device.writer, device.index, None)?
        };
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
            fates,
            said,
            ops,
            bare,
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
        let foreign = device.foreign(flight.first)?;
        let was = device.rekeyed();
        let answer = Aligned::answer(&flight.chunks);
        let verdicts = flight.verdicts.clone();
        bench_trace::phases::clear();
        growth::wire(flight.ops as u64, answer);
        let probe = growth::Probe::now(device.store.as_ref());
        let (usage, settled) = bench_trace::HEAP.measure(|| {
            device.held.answer(
                &mut device.fields,
                Answer::Ran {
                    ts: u64::from(flight.version),
                    verdicts: flight.verdicts,
                    chunks: vec![(NAME.to_owned(), flight.chunks)],
                },
            )
        });
        probe.add(device.store.as_ref());
        let settled = settled.map_err(|error| format!("its answer: {error}"))?;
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
        self.took(d, flight.version, &flight.page, &format!("fl{d}"))?;
        Ok(said.join(", "))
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
        let device = self.device(d)?;
        let probe = growth::Probe::now(None);
        let reopened = device.reopen(&kind, close);
        probe.add(None);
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
        self.hold(d, "view after its store opened again")
    }

    fn end(&mut self) -> Result<(), Failure> {
        self.say("end: every device online, pushed, settled, landed".to_owned());
        for d in 0..self.devices.len() {
            self.device(d)?.online = true;
            self.push(d, false)?;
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

/// Each record's verdict as device `d` takes it once its answer lands, and the model with it at
/// the commit: applied or replaced, its intent committed, unless it ran at head (`unkeyed` under
/// the pusher's `index`: its ops dropped), and a replaced one's handler write after it;
/// retracted, nothing.
#[expect(
    clippy::type_complexity,
    reason = "the said lines and each record's fate, folded at `version`"
)]
fn judged(
    (d, device, model): (usize, &Device, &mut Model),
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
            Verdict::Applied | Verdict::Replaced => {
                fates.push((*counter, Fate::Sent, Some(version)));
                let owner = format!("d{}.{counter}", d + 1);
                if unkeyed.contains(&(index, *counter)) {
                    said.push("ran at head, its ops dropped".to_owned());
                } else {
                    model.apply("main", &owner, &kept.intent.words)?;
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
    if args.first().map(String::as_str) == Some("drain") {
        let number = |at: usize, or: usize| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
        let seed = u32::try_from(number(3, 7)).unwrap_or(7);
        return if drain::drains(number(1, 200), number(2, 200), seed) {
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
    let mut answered = [0u64; 4];
    let mut aligned = Aligned::default();
    let mut phased = Phased::default();
    let mut first = None;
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
        aligned.add(ran.aligned);
        phased.merge(&ran.phased);
        let Some(failure) = ran.failure else {
            continue;
        };
        let key = failure.shape(history.unstarted);
        if let Some((_, seeds)) = classes.iter_mut().find(|(held, _)| *held == key) {
            seeds.push(seed);
            continue;
        }
        classes.push((key, vec![seed]));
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
    for (key, seeds) in &classes {
        let listed: Vec<String> = seeds.iter().take(12).map(u32::to_string).collect();
        println!("class {key}: {} seed(s): {}", seeds.len(), listed.join(" "));
    }
    let wall = began.elapsed().as_secs_f64();
    let kinds: Vec<String> = kinds
        .iter()
        .map(|(kind, (n, took))| format!("{n} {kind} in {took:.2} s"))
        .collect();
    println!(
        "twin: {runs} histories ({}), {commits} commits, {} replaced, {} retracted, {} ran at head, {} minted refs renamed, {} failure class(es); wall {wall:.2} s; {:.1} histories/s; model {} lines, {} checks; first failure {}",
        kinds.join(", "),
        answered[0],
        answered[1],
        answered[2],
        answered[3],
        classes.len(),
        f64::from(runs) / wall,
        model.lines,
        model.checks,
        first.unwrap_or_else(|| "none".to_owned())
    );
    println!("twin: {}", aligned.line());
    println!("twin: {}", phased.line(&aligned));
    let grown = growth::sweep(&mut model, None, None);
    if classes.is_empty() && grown {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
