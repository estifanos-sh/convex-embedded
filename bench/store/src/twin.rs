//! `bench-store twin [count] [from] [all]`, `twin seed <n>`, `twin replay '<json>'`: the
//! whole-system oracle's device side. A history (`twin/history.rs`, the TypeScript oracle's draw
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
//! The twin runs the list, tree and map histories; a text (a held text is `storage::held::Chars`,
//! keyed at mint) and an object (several containers a field) are counted and skipped. A failure
//! is shrunk as the TypeScript shrinker does: devices, the seed's size, each write's handler
//! drawn plain, then steps by halves.

mod deployment;
mod history;
mod model;
mod values;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use remote::held::{Answer, Code, Fields, Held, Resumed, Settled, Transition, Verdict};
use sequence::Writer;
use serde_json::Value as Json;
use storage::held::{Field, Mutation, Phase};
use storage::{EmbeddedStore, FieldAt, StoreSchema};
use value::Value;

use deployment::{Deployment, held};
use history::{History, SIZES, Step};
use model::Model;
use values::{Intent, Tokens, observe, shown};

type Out<T> = Result<T, String>;

const NAME: &str = "body";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    List,
    Tree,
    Map,
    Object,
}

impl Kind {
    const fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::List => "list",
            Self::Tree => "tree",
            Self::Map => "map",
            Self::Object => "object",
        }
    }

    /// The field's schema kind: a list or tree of plain objects, a map of plain values.
    fn schema(self) -> Option<sequence::Kind> {
        let item = || Box::new(sequence::Kind::Map(Vec::new()));
        match self {
            Self::List => Some(sequence::Kind::List(item())),
            Self::Tree => Some(sequence::Kind::Tree(item())),
            Self::Map => Some(sequence::Kind::Map(Vec::new())),
            Self::Text | Self::Object => None,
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
    Refused(Code),
}

struct Kept {
    counter: i64,
    intent: Intent,
    refuse: bool,
    /// The deployment's version whose commit folded it.
    folded: Option<u32>,
    fate: Fate,
    /// A refusal by its device's re-key, its tree parent gone (docs/spec/fields/log.yaml,
    /// Unlanded).
    orphaned: bool,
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
    /// The deployment's version its view last landed.
    at: u32,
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
            at: 0,
        };
        device.persist()?;
        Ok(device)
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

    /// The records that left pending: the refused ones named.
    fn take(&mut self, settled: Vec<Settled>, row: &Value) -> Vec<String> {
        let standing = shown(row);
        let mut refused = Vec::new();
        for each in settled {
            let (counter, fate) = match each {
                Settled::Folded { counter, .. } => (counter, Fate::Folded),
                Settled::Refused { counter, code, .. } => (counter, Fate::Refused(code)),
            };
            if let Some(kept) = self.records.iter_mut().find(|kept| kept.counter == counter) {
                if let Fate::Refused(code) = fate {
                    refused.push(format!("#{counter} {code:?}"));
                    kept.orphaned = kept
                        .intent
                        .parent
                        .as_ref()
                        .is_some_and(|parent| !standing.contains(parent));
                    self.queue.retain(|queued| *queued != counter);
                }
                kept.fate = fate;
            }
        }
        refused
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
}

struct Ran {
    failure: Option<Failure>,
    commits: u32,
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
            tokens: Tokens::default(),
            deployment: Deployment::new(sequence::Kind::Map(Vec::new()), NAME, Value::Null),
            devices: Vec::new(),
            dir,
            step: 0,
            log: log.then(Vec::new),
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
        }
    }

    fn body(&mut self) -> Result<(), Failure> {
        self.start().map_err(|error| Failure::of(0, error))?;
        for (at, step) in self.history.steps.iter().enumerate() {
            self.step = at;
            self.say(step.line());
            self.take(step)?;
        }
        self.step = self.history.steps.len();
        self.end()
    }

    fn guard<T>(&self, done: Out<T>) -> Result<T, Failure> {
        done.map_err(|error| Failure::of(self.step, error))
    }

    fn start(&mut self) -> Out<()> {
        let kind = self.history.kind;
        let seed = self.tokens.seed(kind, self.history.size);
        self.deployment = Deployment::new(self.kind.clone(), NAME, seed.clone());
        self.model.send(&format!("new main {}", kind.name()))?;
        self.model
            .send(&format!("seed main {}", observe(kind, &seed)))?;
        if !self.history.unstarted {
            self.deployment.start()?;
        }
        let row = self.deployment.value.clone();
        for d in 0..self.history.devices {
            let index = u32::try_from(d + 1).unwrap_or(u32::MAX);
            let mut device = Device::new(&self.kind, &row, index, &self.dir)?;
            device.at = self.deployment.version;
            self.deployment.name(index, device.writer.tie());
            self.devices.push(device);
            self.model.send(&format!("copy main at{d}"))?;
        }
        Ok(())
    }

    fn take(&mut self, step: &Step) -> Result<(), Failure> {
        match *step {
            Step::Write { d, pick, at, .. } => self.write(d, pick, at, false),
            Step::Refuse { d, pick, at } => {
                if !self.devices.get(d).is_some_and(|device| device.online) {
                    return Ok(());
                }
                self.write(d, pick, at, true)?;
                self.push(d, false)
            }
            Step::Push { d, .. } => self.push(d, false),
            Step::Reconnect { d } => self.push(d, true),
            Step::Hosted { pick, at, .. } | Step::Plain { pick, at } => self.outside(pick, at),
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
                matches!(kept.fate, Fate::Unsent | Fate::Sent)
                    && kept.folded.is_none_or(|folded| folded > at)
            })
            .map(|kept| kept.intent.words.clone())
            .collect();
        let shown = self.guard(shown)?;
        let checked: Out<Option<String>> = (|| {
            self.model.send(&format!("copy at{d} view"))?;
            for words in &pending {
                self.model.send(&format!("apply view - {words}"))?;
            }
            self.model.differs("view", &observe(kind, &shown))
        })();
        if let Some(how) = self.guard(checked)? {
            return Err(self.fail("read", format!("d{}'s {place}: {how}", d + 1)));
        }
        Ok(())
    }

    fn write(&mut self, d: usize, pick: f64, at: f64, refuse: bool) -> Result<(), Failure> {
        let kind = self.history.kind;
        let device = self.device(d)?;
        let view = device.read();
        let view = self.guard(view)?;
        let (next, intent) = self.tokens.write(kind, &view, pick, at);
        let device = self.device(d)?;
        let wrote: Out<Option<i64>> = (|| {
            let field = device.field()?;
            let version = field.sequence();
            let counter = field
                .write(&next, version, 0, Mutation::default())
                .map_err(|error| format!("its write: {error}"))?;
            device.persist()?;
            Ok(counter)
        })();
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
            folded: None,
            fate: Fate::Unsent,
            orphaned: false,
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
        let chunks = self.deployment.chunks(device.writer, device.index)?;
        let transition = Transition {
            ts: u64::from(version),
            pages: vec![(NAME.to_owned(), page)],
            chunks: vec![(NAME.to_owned(), chunks)],
            ..Transition::default()
        };
        let settled = device
            .held
            .transition(&mut device.fields, transition)
            .map_err(|error| format!("its landing: {error}"))?;
        let refused = device.take(settled, &self.deployment.value);
        device.at = version;
        device.persist()?;
        if !refused.is_empty() {
            self.say(format!(
                "d{} landed, its re-key refusing {}",
                d + 1,
                refused.join(", ")
            ));
        }
        self.model.send(&format!("copy main at{d}"))
    }

    fn sync(&mut self, d: usize) -> Result<(), Failure> {
        if !self.device(d)?.online {
            return Ok(());
        }
        let landed = self.land(d);
        self.guard(landed)?;
        self.hold(d, "view after a sync")
    }

    /// The device's unsent records in one call, as its push lane mints them; `lost` loses the
    /// answer with the socket, and the call goes again whole, answered from its receipts.
    fn push(&mut self, d: usize, lost: bool) -> Result<(), Failure> {
        let device = self.device(d)?;
        if !device.online || device.queue.is_empty() {
            return Ok(());
        }
        let keyed = device.held.keys(&mut device.fields, NAME);
        if !self.guard(keyed.map_err(|error| error.to_string()))? {
            self.say(format!(
                "d{} waits on its chunk answer: lands it first",
                d + 1
            ));
            let landed = self.land(d);
            self.guard(landed)?;
            let device = self.device(d)?;
            if device.queue.is_empty() {
                return self.hold(d, "view after its landing");
            }
            let keyed = device.held.keys(&mut device.fields, NAME);
            if !self.guard(keyed.map_err(|error| error.to_string()))? {
                self.say(format!("d{} still waits", d + 1));
                return self.hold(d, "view while it waits");
            }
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

    fn call(&mut self, d: usize, lost: bool) -> Out<String> {
        let device = self.devices.get_mut(d).ok_or("no device")?;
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
        let refused: BTreeSet<i64> = device
            .records
            .iter()
            .filter(|kept| kept.refuse)
            .map(|kept| kept.counter)
            .collect();
        let mut verdicts = self
            .deployment
            .push(device.index, &call.records, &refused)?;
        if lost {
            verdicts = self
                .deployment
                .push(device.index, &call.records, &refused)?;
        }
        let version = self.deployment.version;
        let mut said = Vec::with_capacity(verdicts.len());
        for ((_, counter, _), verdict) in call.records.iter().zip(&verdicts) {
            let Some(kept) = device
                .records
                .iter_mut()
                .find(|kept| kept.counter == *counter)
            else {
                continue;
            };
            said.push(format!("#{counter} {verdict:?}"));
            if *verdict == Verdict::Applied && kept.folded.is_none() {
                kept.folded = Some(version);
                kept.fate = Fate::Sent;
                self.model.send(&format!(
                    "apply main d{}.{counter} {}",
                    d + 1,
                    kept.intent.words
                ))?;
            }
        }
        let chunks = self.deployment.chunks(device.writer, device.index)?;
        let settled = device
            .held
            .answer(
                &mut device.fields,
                Answer::Ran {
                    ts: u64::from(version),
                    verdicts,
                    chunks: vec![(NAME.to_owned(), chunks)],
                },
            )
            .map_err(|error| format!("its answer: {error}"))?;
        let sent: BTreeSet<i64> = call
            .records
            .iter()
            .map(|(_, counter, _)| *counter)
            .collect();
        device.queue.retain(|counter| !sent.contains(counter));
        let refused = device.take(settled, &self.deployment.value);
        if !refused.is_empty() {
            said.push(format!("settled refused {}", refused.join(", ")));
        }
        device.at = version;
        device.persist()?;
        self.model.send(&format!("copy main at{d}"))?;
        Ok(said.join(", "))
    }

    fn outside(&mut self, pick: f64, at: f64) -> Result<(), Failure> {
        let kind = self.history.kind;
        let tokens = &mut self.tokens;
        let mut intent = None;
        let wrote = self.deployment.outside(&mut |read| {
            let (next, drawn) = tokens.write(kind, read, pick, at);
            intent = Some(drawn);
            next
        });
        self.guard(wrote.map_err(|error| format!("an outside write: {error}")))?;
        if let Some(intent) = intent {
            let applied = self.model.send(&format!("apply main - {}", intent.words));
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
        let kind = self.kind.clone();
        let device = self.device(d)?;
        let reopened = device.reopen(&kind, close);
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
                    Fate::Refused(code) if !kept.refuse && !kept.orphaned => {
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

/// One history run, or `None` for a kind the twin skips.
fn ran(history: &History, model: &mut Model, log: bool) -> Option<(Ran, Vec<String>)> {
    let kind = history.kind.schema()?;
    let mut system = System::new(history, kind, model, log);
    let ran = system.run();
    Some((ran, system.log.unwrap_or_default()))
}

fn class(history: &History, model: &mut Model) -> Option<String> {
    ran(history, model, false)
        .and_then(|(ran, _)| ran.failure)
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
    let (ran, lines) = ran(&shrunk, model, true)?;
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
            let Some((ran, lines)) = ran(&history, &mut model, true) else {
                println!(
                    "replay: a {} history, which the twin skips",
                    history.kind.name()
                );
                return ExitCode::SUCCESS;
            };
            match &ran.failure {
                Some(failure) => println!(
                    "replay: {} at step {}: {}",
                    failure.check, failure.step, failure.message
                ),
                None => println!("replay: pass"),
            }
            for line in lines {
                println!("{line}");
            }
            return if ran.failure.is_some() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
        }
        Some("seed") => {
            let seed = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(1);
            let history = History::draw(seed);
            let failed = report(&history, &mut model, began).is_some();
            if !failed {
                println!("seed {seed}: pass ({})", history.kind.name());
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
    let (mut runs, mut skipped, mut commits) = (0, 0, 0u64);
    let mut first = None;
    for seed in from..from.saturating_add(count) {
        let history = History::draw(seed);
        let Some((ran, _)) = ran(&history, &mut model, false) else {
            skipped += 1;
            continue;
        };
        runs += 1;
        commits += u64::from(ran.commits);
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
    println!(
        "twin: {runs} histories ({skipped} text or object skipped), {commits} commits, {} failure class(es); wall {wall:.2} s; {:.1} histories/s; model {} lines, {} checks; first failure {}",
        classes.len(),
        f64::from(runs) / wall,
        model.lines,
        model.checks,
        first.unwrap_or_else(|| "none".to_owned())
    );
    if classes.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
