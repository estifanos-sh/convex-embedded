//! The Rust half of the kinds harness (`tool bench --race merge`):
//!
//! - `kinds script <kind> <seed> <steps> <writers> <out.json>` writes a concurrent history for
//!   one schema: writers authoring on their views, pushing and catching up at random, some pushes
//!   run by a handler that writes otherwise (Head);
//! - `kinds run <script.json>...` runs each history through the deployment and its devices and
//!   prints one line per event: every record's and entry's bytes and every root, then whether
//!   every device converged on the deployment's root. `bench/walker.ts kinds` prints the same
//!   lines from the TypeScript port;
//! - `kinds v2 <script.json>...` runs each history with the v2 field held to the deployment
//!   record for record (`fields.rs`), collecting every eighth push, and prints a line per
//!   placement (its ops, root and value), collection and expiry, then the gates' counts.
//!   `bench/walker.ts kinds v2` prints the same lines from the TypeScript port;
//! - `kinds cost <kind> <size> <edits> <seed>` measures one writer's edits on a field of `size`
//!   elements, alone and against a concurrent entry, as JSON lines per edit kind.

#![expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a measurement harness: its sizes and counts stay far below 2^52"
)]

use std::collections::{BTreeMap, VecDeque};
use std::process::ExitCode;
use std::time::Instant;

mod apps;
mod costs;
mod fields;
mod gates;
mod model;
mod sim;
mod v2;

use apps::{diverge, mutate};
use sequence::{Entry, Kind, Own, Pager, Record, Values, Writer};
use serde_json::{json, Value as Json};
use sim::{field, short, Deployment, Device, Outcome};
use value::{Object, Value};

type Fail = Box<dyn std::error::Error>;

#[global_allocator]
pub(crate) static HEAP: heap::Heap = heap::Heap::new();

/// Heap blocks and bytes a run's pushes allocated, and how many pushes.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Spent {
    pub(crate) blocks: u64,
    pub(crate) bytes: u64,
    pub(crate) count: u64,
}

impl Spent {
    pub(crate) fn add(&mut self, usage: heap::Usage) {
        self.blocks += usage.blocks;
        self.bytes += usage.allocated;
        self.count += 1;
    }

    pub(crate) fn mean(&self) -> (u64, u64) {
        let count = self.count.max(1);
        (self.blocks / count, self.bytes / count)
    }
}

/// The schemas the harness drives, by name.
fn named(name: &str) -> Option<Kind> {
    let block = || Kind::Map(vec![("content".to_owned(), Kind::Rich)]);
    Some(match name {
        "text" => Kind::Text,
        "rich" => Kind::Rich,
        "list" => Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)]))),
        "tree" | "cycle" => Kind::Tree(Box::new(Kind::Map(Vec::new()))),
        "map" => Kind::Map(vec![
            ("tags".to_owned(), Kind::Set),
            ("score".to_owned(), Kind::Count),
        ]),
        "set" => Kind::Set,
        "count" => Kind::Count,
        "cell" => Kind::Cell,
        "doc" => Kind::Map(vec![
            ("title".to_owned(), Kind::Rich),
            ("blocks".to_owned(), Kind::Tree(Box::new(block()))),
        ]),
        "ids" => Kind::List(Box::new(Kind::Value)),
        "optional" => Kind::Map(vec![("cell".to_owned(), Kind::Cell)]),
        _ => return None,
    })
}

/// xorshift64*, the script's one source of randomness.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound.max(1)
    }

    fn params(&mut self) -> [u32; 4] {
        [0; 4].map(|_| u32::try_from(self.next() >> 40).unwrap_or(0))
    }
}

fn script(kind: &str, seed: u64, steps: u64, writers: u64) -> Json {
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut out = Vec::new();
    for _ in 0..steps {
        let device = random.below(writers);
        let roll = random.below(100);
        if roll < 45 {
            let params = random.params();
            let divergent = random.below(10) == 0;
            out.push(json!([
                0,
                device,
                params[0],
                params[1],
                params[2],
                params[3],
                u8::from(divergent)
            ]));
        } else if roll < 75 {
            out.push(json!([1, device]));
        } else {
            out.push(json!([2, device, 1 + random.below(4)]));
        }
    }
    json!({ "kind": kind, "seed": seed, "writers": writers, "steps": out })
}

enum Message {
    Entry(Box<(Entry, Option<Own>)>),
    Settled(u64, Outcome),
}

struct Run {
    kind: String,
    deployment: Deployment,
    devices: Vec<Device>,
    outbox: Vec<VecDeque<(Record, [u32; 4], bool)>>,
    inbox: Vec<VecDeque<Message>>,
    lines: Vec<String>,
    tally: BTreeMap<&'static str, u64>,
    /// What the old engine's pushes allocated.
    spent: Spent,
    /// The v2 engine held to the oracle record for record (`pipe`, gate G1).
    candidate: Option<v2::Candidate>,
    /// The same for every kind but a text.
    fields: Option<fields::Candidate>,
    /// Each push as the deployment's log and `B` hold it, for a cross-check against
    /// `component/sequenced/base.ts` (`DUMP`).
    dump: Option<Vec<Json>>,
}

fn writer(index: usize) -> Writer {
    Writer::replica(&format!("kinds replica-{index}"))
}

impl Run {
    fn new(kind: &str, writers: usize) -> Option<Self> {
        let schema = named(kind)?;
        Some(Self {
            kind: kind.to_owned(),
            deployment: Deployment::new(schema.clone()),
            devices: (0..writers)
                .map(|at| Device::new(schema.clone(), writer(at)))
                .collect(),
            outbox: (0..writers).map(|_| VecDeque::new()).collect(),
            inbox: (0..writers).map(|_| VecDeque::new()).collect(),
            lines: Vec::new(),
            tally: BTreeMap::new(),
            spent: Spent::default(),
            candidate: None,
            fields: None,
            dump: None,
        })
    }

    fn edit(&mut self, device: usize, params: [u32; 4], divergent: bool) -> Result<(), Fail> {
        let kind = self.kind.clone();
        let made = self.devices[device].author(&|value: &Value| mutate(&kind, value, params))?;
        match made {
            Some(record) => {
                self.lines.push(format!(
                    "edit d={device} c={} base={} record={}",
                    record.counter,
                    field(&record).base,
                    short(&record.encode())
                ));
                self.outbox[device].push_back((record, params, divergent));
            }
            None => self.lines.push(format!("edit d={device} none")),
        }
        Ok(())
    }

    fn push(&mut self, device: usize) -> Result<(), Fail> {
        let Some((record, params, divergent)) = self.outbox[device].pop_front() else {
            return Ok(());
        };
        let kind = self.kind.clone();
        let params = if divergent { diverge(params) } else { params };
        let before = self.deployment.head.render(&[]);
        let writer = self.devices[device].writer;
        let deployment = &mut self.deployment;
        let (usage, pushed) = HEAP.measure(|| {
            deployment.push(writer, &record, &|value: &Value| {
                mutate(&kind, value, params)
            })
        });
        self.spent.add(usage);
        let (outcome, entry) = pushed?;
        *self.tally.entry(outcome.name()).or_default() += 1;
        if let (Some(dump), Some(entry), Some((own, merged, b))) =
            (&mut self.dump, &entry, &self.deployment.last)
        {
            dump.push(logged(
                self.devices[device].writer,
                &record,
                own,
                *merged,
                b,
                entry,
                &before,
                &self.deployment.head.render(&[]),
            ));
        }
        if let (Some(candidate), Some(entry), Some((own, merged, b))) =
            (&mut self.candidate, &entry, &self.deployment.last)
        {
            // A rich text's view root orders its marks by v2's own grammar, not protocol §2.5's
            // the oracle's entry carries: it is held to a v2 root built afresh from the oracle's
            // scalars and the marks they render.
            let root = if kind == "rich" {
                v2::rebuilt(self.deployment.head.text(&[])).unwrap_or([0; 32])
            } else {
                entry.root.unwrap_or([0; 32])
            };
            candidate.push(
                self.devices[device].writer,
                record.counter,
                field(&record).base,
                own,
                *merged,
                b,
                entry.seq,
                &entry.ops,
                root,
            );
        }
        if let (Some(candidate), Some(entry), Some((own, _, b))) =
            (&mut self.fields, &entry, &self.deployment.last)
        {
            candidate.push(
                self.devices[device].writer,
                record.counter,
                field(&record).base,
                own,
                b,
                (
                    entry.seq,
                    &entry.ops,
                    entry.root.unwrap_or([0; 32]),
                    entry.head_of.is_some(),
                ),
                (
                    &self.deployment.head.render(&[]),
                    &self.deployment.head.retracted,
                ),
            );
        }
        match &entry {
            Some(entry) => {
                self.lines.push(format!(
                    "push d={device} c={} {} seq={} entry={} root={}",
                    record.counter,
                    outcome.name(),
                    entry.seq,
                    short(&entry.encode()),
                    short(&entry.root.unwrap_or([0; 32]))
                ));
                let written = self.deployment.written(entry.seq).cloned();
                for inbox in &mut self.inbox {
                    inbox.push_back(Message::Entry(Box::new((entry.clone(), written.clone()))));
                }
            }
            None => self.lines.push(format!(
                "push d={device} c={} {}",
                record.counter,
                outcome.name()
            )),
        }
        self.inbox[device].push_back(Message::Settled(record.counter, outcome));
        Ok(())
    }

    fn deliver(&mut self, device: usize, count: usize) -> Result<(), Fail> {
        for _ in 0..count {
            let Some(message) = self.inbox[device].pop_front() else {
                break;
            };
            match message {
                Message::Entry(held) => {
                    let (entry, written) = *held;
                    self.devices[device].receive(&entry, written.as_ref())?;
                }
                Message::Settled(counter, outcome) => {
                    self.devices[device].settle(counter, outcome);
                }
            }
        }
        let held = &self.devices[device];
        let (view, _) = held.view()?;
        self.lines.push(format!(
            "deliver d={device} seq={} root={} view={}",
            held.seq,
            short(&Pager::default().root(&held.canonical)),
            short(&Pager::default().root(&view))
        ));
        Ok(())
    }

    fn step(&mut self, step: &[Json]) -> Result<(), Fail> {
        let at = |index: usize| step.get(index).and_then(Json::as_u64).unwrap_or(0);
        let device = usize::try_from(at(1)).unwrap_or(0) % self.devices.len();
        match at(0) {
            0 => {
                let params = [2, 3, 4, 5].map(|index| u32::try_from(at(index)).unwrap_or(0));
                self.edit(device, params, at(6) == 1)
            }
            1 => self.push(device),
            _ => self.deliver(device, usize::try_from(at(2)).unwrap_or(1)),
        }
    }

    fn finish(&mut self) -> Result<(), Fail> {
        while self.outbox.iter().any(|outbox| !outbox.is_empty()) {
            for device in 0..self.devices.len() {
                while !self.outbox[device].is_empty() {
                    self.push(device)?;
                }
            }
        }
        for device in 0..self.devices.len() {
            let count = self.inbox[device].len();
            self.deliver(device, count)?;
        }
        let root = Pager::default().root(&self.deployment.head);
        let mut converged = true;
        let mut pending = 0;
        for device in &self.devices {
            let (view, _) = device.view()?;
            pending += device.pending();
            converged &= device.seq == self.deployment.seq()
                && Pager::default().root(&device.canonical) == root
                && Pager::default().root(&view) == root
                && device.canonical.render(&[]) == self.deployment.head.render(&[]);
        }
        converged &= pending == 0;
        let archived: u64 = self.devices.iter().map(|device| device.archived).sum();
        let count = |name: &str| self.tally.get(name).copied().unwrap_or(0);
        let tally = &self.deployment.tally;
        self.lines.push(format!(
            "end seq={} root={} converged={converged} pending={pending} merge={} head={} none={} archived={archived} rebuilt={} fixups={} cycles={} depth={}",
            self.deployment.seq(),
            short(&root),
            count("merge"),
            count("head"),
            count("none"),
            tally.rebuilt,
            tally.fixups,
            tally.cycles,
            tally.depth,
        ));
        Ok(())
    }
}

fn run(path: &str) -> Result<Vec<String>, Fail> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let loaded: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    let kind = loaded["kind"].as_str().unwrap_or("text");
    let writers = usize::try_from(loaded["writers"].as_u64().unwrap_or(2)).unwrap_or(2);
    let mut state = Run::new(kind, writers).ok_or_else(|| format!("{path}: no schema {kind}"))?;
    let steps = loaded["steps"].as_array().cloned().unwrap_or_default();
    let mut outcome: Result<(), Fail> = Ok(());
    for (index, step) in steps.iter().enumerate() {
        outcome = state
            .step(step.as_array().map_or(&[][..], Vec::as_slice))
            .map_err(|error| Fail::from(format!("step {index} {step}: {error}")));
        if outcome.is_err() {
            break;
        }
    }
    if outcome.is_ok() {
        outcome = state.finish();
    }
    if let Err(error) = outcome {
        state.lines.push(format!("error {error}"));
    }
    Ok(state.lines)
}

/// The size line: a head's runs and their bytes in the run codec, its placements' ops and their
/// bytes, and the items integration compared an op.
pub(crate) fn size(runs: &[sequence::v2::Run], (ops, op_bytes, scans): (u64, u64, u64)) -> String {
    let mut bytes = value::Writer::new();
    for run in runs {
        run.write(&mut bytes);
    }
    let run_bytes = bytes.finish().len() as f64;
    let count = runs.len() as u64;
    format!(
        "size runs={count} bytes/run={:.1} ops={ops} bytes/op={:.1} scans/op={:.2}",
        run_bytes / count.max(1) as f64,
        op_bytes as f64 / ops.max(1) as f64,
        scans as f64 / ops.max(1) as f64
    )
}

/// Placements between two collections in a `kinds v2` run.
const COLLECT: u64 = 8;

/// Run a history as `run` does with the v2 field beside the deployment, record for record
/// (`fields::Candidate`), every eighth push expiring each writer's overrides at its pin and
/// collecting at the lowest: the candidate's lines, then its gates, and whether a gate failed.
fn run_v2(path: &str) -> Result<(Vec<String>, bool), Fail> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let loaded: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    let kind = loaded["kind"].as_str().unwrap_or("text");
    let writers = usize::try_from(loaded["writers"].as_u64().unwrap_or(2)).unwrap_or(2);
    let mut state = Run::new(kind, writers).ok_or_else(|| format!("{path}: no schema {kind}"))?;
    let mut candidate = fields::Candidate::new(&named(kind).ok_or("no schema")?)?;
    candidate.trace = Some(Vec::new());
    state.fields = Some(candidate);
    let steps = loaded["steps"].as_array().cloned().unwrap_or_default();
    let mut pushes = 0u64;
    let mut failed = None;
    for (index, step) in steps.iter().enumerate() {
        let step = step.as_array().map_or(&[][..], Vec::as_slice);
        if let Err(error) = state.step(step) {
            eprintln!("{path} step {index}: {error}");
            failed = Some(index);
            break;
        }
        if step.first().and_then(Json::as_u64) != Some(1) {
            continue;
        }
        pushes += 1;
        if pushes.is_multiple_of(COLLECT) && std::env::var("NOCOLLECT").is_err() {
            let pins: std::collections::HashMap<Writer, u64> = state
                .devices
                .iter()
                .map(|device| (device.writer, device.pin()))
                .collect();
            let floor = pins.values().copied().min().unwrap_or(0);
            if let Some(candidate) = &mut state.fields {
                candidate.expire(&pins);
                candidate.collect(floor);
                candidate.reopen();
            }
        }
    }
    if failed.is_none() {
        if let Err(error) = state.finish() {
            eprintln!("{path} finish: {error}");
            failed = Some(steps.len());
        }
    }
    let candidate = state.fields.take().ok_or("no candidate")?;
    let mut lines = candidate.trace.clone().unwrap_or_default();
    if let Some(index) = failed {
        lines.push(format!("error step {index}"));
    }
    lines.push(candidate.summary());
    for (gate, first) in &candidate.gates.firsts {
        eprintln!("{path} {gate}: {first}");
    }
    Ok((lines, failed.is_some() || candidate.failed()))
}

/// The value a cost run seeds its field with: `size` elements of the schema's main sequence.
fn seeded(kind: &str, size: usize) -> Value {
    let obj = |fields: Vec<(&str, Value)>| Value::Object(fields.into_iter().collect());
    let rich = |text: String| {
        obj(vec![
            ("marks", Value::Array(Vec::new())),
            ("text", Value::String(text)),
        ])
    };
    let letters = |count: usize| -> String {
        (0..count)
            .map(|at| char::from(b'a' + (at % 26) as u8))
            .collect()
    };
    match kind {
        "text" => Value::String(letters(size)),
        "rich" => rich(letters(size)),
        "list" => Value::Array(
            (0..size)
                .map(|at| {
                    obj(vec![
                        ("n", Value::Float64(0.0)),
                        ("v", Value::Float64((at % 100) as f64)),
                    ])
                })
                .collect(),
        ),
        "tree" => {
            let width = (size as f64).sqrt().ceil() as usize;
            let node = |at: usize, children: Vec<Value>| {
                obj(vec![
                    ("children", Value::Array(children)),
                    ("v", Value::Float64((at % 100) as f64)),
                ])
            };
            Value::Array(
                (0..width)
                    .map(|at| {
                        node(
                            at,
                            (0..(size / width).saturating_sub(1))
                                .map(|leaf| node(leaf, Vec::new()))
                                .collect(),
                        )
                    })
                    .collect(),
            )
        }
        "map" => {
            let mut fields: Object = (0..size)
                .map(|at| (format!("k{at}"), Value::Float64((at % 100) as f64)))
                .collect();
            fields.insert("score", Value::Float64(0.0));
            fields.insert("tags", Value::Array(Vec::new()));
            Value::Object(fields)
        }
        "set" => Value::Array(
            (0..size)
                .map(|at| Value::Float64((at + 100) as f64))
                .collect(),
        ),
        "count" => Value::Float64(size as f64),
        "cell" => Value::Float64(1.0),
        "doc" => obj(vec![
            (
                "blocks",
                Value::Array(
                    (0..size / 10)
                        .map(|_| {
                            obj(vec![
                                ("children", Value::Array(Vec::new())),
                                ("content", rich(letters(10))),
                                ("type", Value::String("p".to_owned())),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("title", rich(letters(10))),
        ]),
        _ => Value::Null,
    }
}

const OPS: [(&str, &[&str]); 9] = [
    ("text", &["insert", "delete"]),
    ("rich", &["insert", "delete", "mark"]),
    ("list", &["add", "remove", "move", "set", "count"]),
    ("tree", &["add", "remove", "move", "set"]),
    ("map", &["assign", "unset", "tag", "score"]),
    ("set", &["toggle"]),
    ("count", &["add"]),
    ("cell", &["set"]),
    (
        "doc",
        &[
            "block add",
            "block remove",
            "block move",
            "block type",
            "type",
            "type",
            "type",
            "title",
        ],
    ),
];

fn op_name(kind: &str, params: [u32; 4]) -> String {
    let names = OPS
        .iter()
        .find(|(name, _)| *name == kind)
        .map_or(&[][..], |(_, ops)| *ops);
    if kind == "doc" && (4..7).contains(&(params[0] % 8)) {
        return ["content insert", "content delete", "content mark"][(params[3] % 3) as usize]
            .to_owned();
    }
    let len = u32::try_from(names.len().max(1)).unwrap_or(1);
    names
        .get((params[0] % len) as usize)
        .map_or_else(|| "edit".to_owned(), |name| (*name).to_owned())
}

#[derive(Default)]
struct Sample {
    count: u64,
    author_us: f64,
    push_us: f64,
    digest_us: f64,
    receive_us: f64,
    pages: u64,
    page_bytes: u64,
    superseded: u64,
    record_bytes: u64,
    entry_bytes: u64,
    rows: u64,
    events: u64,
    head: u64,
}

fn micros(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e6
}

fn pages(deployment: &Deployment) -> BTreeMap<[u8; 32], usize> {
    let mut pager = Pager::counting();
    pager.root(&deployment.head);
    pager.pages.unwrap_or_default().into_iter().collect()
}

#[expect(clippy::too_many_lines, reason = "one cost run, end to end")]
fn cost(kind: &str, size: usize, edits: u64, seed: u64) -> Result<Vec<Json>, Fail> {
    let schema = named(kind).ok_or("no such schema")?;
    let mut deployment = Deployment::new(schema.clone());
    let mut a = Device::new(schema.clone(), writer(0));
    let mut b = Device::new(schema, writer(1));
    let value = seeded(kind, size);
    let record = a.author(&|_| value.clone())?.ok_or("an empty seed")?;
    let (_, entry) = deployment.push(a.writer, &record, &|_| value.clone())?;
    let entry = entry.ok_or("the seed wrote nothing")?;
    a.receive(&entry, deployment.written(entry.seq))?;
    b.receive(&entry, deployment.written(entry.seq))?;
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut samples: BTreeMap<(String, &str), Sample> = BTreeMap::new();
    for _ in 0..edits {
        // b authors on the base it holds; a's entry lands past it before b pushes.
        let params_b = random.params();
        let start = Instant::now();
        let concurrent = b.author(&|value: &Value| mutate(kind, value, params_b))?;
        let author_b = micros(start);
        let params = random.params();
        let start = Instant::now();
        let mine = a.author(&|value: &Value| mutate(kind, value, params))?;
        let author_a = micros(start);
        let mut measured = Vec::new();
        if let Some(record) = mine {
            measured.push((a.writer, record, params, author_a, "alone"));
        }
        if let Some(record) = concurrent {
            measured.push((b.writer, record, params_b, author_b, "concurrent"));
        }
        let mut entries = Vec::new();
        for (writer, record, params, author_us, mode) in measured {
            let before = pages(&deployment);
            let start = Instant::now();
            let (outcome, entry) = deployment.push(writer, &record, &|value: &Value| {
                mutate(kind, value, params)
            })?;
            let push_us = micros(start);
            let start = Instant::now();
            std::hint::black_box(Pager::default().root(&deployment.head));
            let digest_us = micros(start);
            let after = pages(&deployment);
            let sample = samples.entry((op_name(kind, params), mode)).or_default();
            sample.count += 1;
            sample.author_us += author_us;
            sample.push_us += push_us - digest_us;
            sample.digest_us += digest_us;
            sample.record_bytes += record.encode().len() as u64;
            sample.rows += deployment.work.rows;
            sample.events += deployment.work.events;
            sample.head += u64::from(outcome == Outcome::Head);
            for (id, bytes) in &after {
                if !before.contains_key(id) {
                    sample.pages += 1;
                    sample.page_bytes += *bytes as u64;
                }
            }
            sample.superseded += before.keys().filter(|id| !after.contains_key(*id)).count() as u64;
            if let Some(entry) = entry {
                sample.entry_bytes += entry.encode().len() as u64;
                entries.push((
                    entry,
                    outcome,
                    record.counter,
                    writer,
                    op_name(kind, params),
                    mode,
                ));
            } else {
                a.settle(record.counter, outcome);
                b.settle(record.counter, outcome);
            }
        }
        for (entry, outcome, counter, writer, name, mode) in entries {
            let start = Instant::now();
            a.receive(&entry, deployment.written(entry.seq))?;
            let receive_us = micros(start);
            b.receive(&entry, deployment.written(entry.seq))?;
            if writer == a.writer {
                a.settle(counter, outcome);
            } else {
                b.settle(counter, outcome);
            }
            if let Some(sample) = samples.get_mut(&(name, mode)) {
                sample.receive_us += receive_us;
            }
        }
    }
    let mut out = Vec::new();
    for ((op, mode), sample) in samples {
        let count = sample.count.max(1) as f64;
        out.push(json!({
            "kind": kind, "size": size, "op": op, "mode": mode, "count": sample.count,
            "authorUs": sample.author_us / count,
            "pushUs": sample.push_us / count,
            "digestUs": sample.digest_us / count,
            "receiveUs": sample.receive_us / count,
            "pages": sample.pages as f64 / count,
            "pageBytes": sample.page_bytes as f64 / count,
            "superseded": sample.superseded as f64 / count,
            "recordBytes": sample.record_bytes as f64 / count,
            "entryBytes": sample.entry_bytes as f64 / count,
            "rows": sample.rows as f64 / count,
            "events": sample.events as f64 / count,
            "heads": sample.head,
        }));
    }
    Ok(out)
}

/// A writer whose own entries reach it `lag` pushes late, beside a writer that hears every entry
/// at once: how far back each of the first writer's pushes replays, and what it costs, as history
/// grows. Eager (`batch` false), each mutation is authored and sent at once, on a view holding the
/// records still in flight. Batched, mutations queue while any of its records is in flight, and
/// once the feed has brought every one back, all that queued are authored on the view then and sent
/// together: no record stands on one from an earlier batch.
fn pipeline(
    kind: &str,
    size: usize,
    edits: u64,
    lag: usize,
    batch: bool,
) -> Result<Vec<Json>, Fail> {
    let schema = named(kind).ok_or("no such schema")?;
    let mut deployment = Deployment::new(schema.clone());
    let mut a = Device::new(schema.clone(), writer(0));
    let mut b = Device::new(schema, writer(1));
    let value = seeded(kind, size);
    let record = a.author(&|_| value.clone())?.ok_or("an empty seed")?;
    let (_, entry) = deployment.push(a.writer, &record, &|_| value.clone())?;
    let entry = entry.ok_or("the seed wrote nothing")?;
    a.receive(&entry, deployment.written(entry.seq))?;
    b.receive(&entry, deployment.written(entry.seq))?;
    let mut random = Random(11);
    let mut late: VecDeque<(Entry, u64, Outcome)> = VecDeque::new();
    let mut queued: Vec<[u32; 4]> = Vec::new();
    let mut out = Vec::new();
    let (mut pushes, mut rows, mut most, mut sizes) = (0u64, 0u64, 0u64, Vec::new());
    let mut heads = 0u64;
    for step in 0..edits {
        queued.push(random.params());
        if !batch || a.pending() == 0 {
            sizes.push(queued.len());
            for params in std::mem::take(&mut queued) {
                let Some(record) = a.author(&|value: &Value| mutate(kind, value, params))? else {
                    continue;
                };
                let start = Instant::now();
                let (outcome, entry) = deployment.push(a.writer, &record, &|value: &Value| {
                    mutate(kind, value, params)
                })?;
                let push_us = micros(start);
                pushes += 1;
                heads += u64::from(outcome != Outcome::Merge);
                rows += deployment.work.rows;
                most = most.max(deployment.work.rows);
                if step % 50 == 0 || step + 1 == edits {
                    out.push(json!({
                        "kind": kind, "size": size, "lag": lag, "batch": batch, "step": step,
                        "rows": deployment.work.rows, "events": deployment.work.events,
                        "pushUs": push_us, "depth": a.depth(),
                    }));
                }
                match entry {
                    Some(entry) => {
                        b.receive(&entry, deployment.written(entry.seq))?;
                        late.push_back((entry, record.counter, outcome));
                    }
                    None => a.settle(record.counter, outcome),
                }
            }
        }
        let params = random.params();
        if let Some(record) = b.author(&|value: &Value| mutate(kind, value, params))? {
            let (outcome, entry) = deployment.push(b.writer, &record, &|value: &Value| {
                mutate(kind, value, params)
            })?;
            if let Some(entry) = entry {
                b.receive(&entry, deployment.written(entry.seq))?;
                late.push_back((entry, 0, outcome));
            } else {
                b.settle(record.counter, outcome);
            }
        }
        while late.len() > lag * 2 {
            let Some((entry, counter, outcome)) = late.pop_front() else {
                break;
            };
            a.receive(&entry, deployment.written(entry.seq))?;
            if counter > 0 {
                a.settle(counter, outcome);
            }
        }
    }
    let largest = sizes.iter().max().copied().unwrap_or(0);
    out.push(json!({
        "kind": kind, "lag": lag, "batch": batch, "summary": true, "pushes": pushes,
        "meanRows": rows as f64 / pushes.max(1) as f64, "maxRows": most,
        "batches": sizes.len(), "largestBatch": largest, "notMerged": heads,
        "converged": Pager::default().root(&deployment.head) == Pager::default().root(&b.canonical),
    }));
    Ok(out)
}

/// One edit by a lone writer, measured: what authoring and pushing it cost and the pages it
/// writes.
fn probe_edit(
    deployment: &mut Deployment,
    device: &mut Device,
    name: &str,
    edit: &dyn Fn(&Value) -> Value,
) -> Result<Json, Fail> {
    let start = Instant::now();
    let record = device
        .author(edit)?
        .ok_or_else(|| format!("the probe {name} wrote nothing"))?;
    let author_us = micros(start);
    let before = pages(deployment);
    let start = Instant::now();
    let (_, entry) = deployment.push(device.writer, &record, edit)?;
    let push_us = micros(start);
    let after = pages(deployment);
    let entry = entry.ok_or("the probe settled nothing")?;
    device.receive(&entry, deployment.written(entry.seq))?;
    let written: Vec<usize> = after
        .iter()
        .filter(|(id, _)| !before.contains_key(*id))
        .map(|(_, bytes)| *bytes)
        .collect();
    Ok(json!({
        "probe": name, "authorUs": author_us, "pushUs": push_us,
        "pages": written.len(), "pageBytes": written.iter().sum::<usize>(),
        "recordBytes": record.encode().len(), "entryBytes": entry.encode().len(),
        "ops": entry.ops.len(),
    }))
}

/// Edits the random mix does not isolate: a subtree moved whole, and a rich text holding many
/// marks.
#[expect(clippy::too_many_lines, reason = "each probe's edit spelled out")]
fn probe(size: usize) -> Result<Vec<Json>, Fail> {
    let mut out = Vec::new();
    let tree = named("tree").ok_or("no tree")?;
    let mut deployment = Deployment::new(tree.clone());
    let mut device = Device::new(tree, writer(0));
    let seed = seeded("tree", size);
    probe_edit(&mut deployment, &mut device, "seed", &|_| seed.clone())?;
    let roots = |value: &Value| Values::items(value).to_vec();
    out.push(probe_edit(
        &mut deployment,
        &mut device,
        "tree: a leaf to another parent",
        &|value| {
            let mut nodes = roots(value);
            let mut first = nodes[0].clone();
            let Value::Object(fields) = &mut first else {
                return value.clone();
            };
            let mut children = fields
                .get("children")
                .map_or_else(Vec::new, |held| Values::items(held).to_vec());
            let leaf = children.remove(0);
            fields.insert("children".to_owned(), Value::Array(children));
            nodes[0] = first;
            if let Value::Object(target) = &mut nodes[1] {
                let mut moved = target
                    .get("children")
                    .map_or_else(Vec::new, |held| Values::items(held).to_vec());
                moved.insert(0, leaf);
                target.insert("children".to_owned(), Value::Array(moved));
            }
            Value::Array(nodes)
        },
    )?);
    out.push(probe_edit(
        &mut deployment,
        &mut device,
        "tree: a node and its subtree to the end",
        &|value| {
            let mut nodes = roots(value);
            let node = nodes.remove(0);
            nodes.push(node);
            Value::Array(nodes)
        },
    )?);
    out.push(probe_edit(
        &mut deployment,
        &mut device,
        "tree: a node and its subtree under another",
        &|value| {
            let mut nodes = roots(value);
            let node = nodes.remove(0);
            if let Value::Object(target) = &mut nodes[0] {
                let mut children = target
                    .get("children")
                    .map_or_else(Vec::new, |held| Values::items(held).to_vec());
                children.push(node);
                target.insert("children".to_owned(), Value::Array(children));
            }
            Value::Array(nodes)
        },
    )?);
    for every in [0usize, 4] {
        let rich = named("rich").ok_or("no rich")?;
        let mut deployment = Deployment::new(rich.clone());
        let mut device = Device::new(rich, writer(0));
        let text: String = (0..size)
            .map(|at| char::from(b'a' + (at % 26) as u8))
            .collect();
        let marks: Vec<Value> = match size.checked_div(every) {
            None => Vec::new(),
            Some(runs) => (0..runs)
                .map(|run| {
                    Value::Object(
                        [
                            ("from".to_owned(), Value::Float64((run * every) as f64)),
                            ("key".to_owned(), Value::String("b".to_owned())),
                            (
                                "to".to_owned(),
                                Value::Float64((run * every + every / 2) as f64),
                            ),
                            ("value".to_owned(), Value::Boolean(true)),
                        ]
                        .into_iter()
                        .collect(),
                    )
                })
                .collect(),
        };
        let seed = Value::Object(
            [
                ("marks".to_owned(), Value::Array(marks)),
                ("text".to_owned(), Value::String(text)),
            ]
            .into_iter()
            .collect(),
        );
        probe_edit(&mut deployment, &mut device, "seed", &|_| seed.clone())?;
        let label = if every == 0 {
            "no marks"
        } else {
            "a mark run every 4 chars"
        };
        let at = size / 2 + 1;
        out.push(probe_edit(
            &mut deployment,
            &mut device,
            &format!("rich, {label}: insert inside a run"),
            &|value| mutate("rich", value, [0, 0, u32::try_from(at).unwrap_or(0), 1]),
        )?);
        out.push(probe_edit(
            &mut deployment,
            &mut device,
            &format!("rich, {label}: mark 6 chars"),
            &|value| mutate("rich", value, [2, 4, u32::try_from(at).unwrap_or(0), 5]),
        )?);
    }
    Ok(out)
}

/// The owner's mark rule, by example: one writer bolds `abcdef` while another concurrently
/// inserts `X` inside it. The mark covers exactly what its author marked, so `X` stays plain.
fn marks() -> Result<String, Fail> {
    let rich = named("rich").ok_or("no rich")?;
    let mut deployment = Deployment::new(rich.clone());
    let mut a = Device::new(rich.clone(), writer(0));
    let mut b = Device::new(rich, writer(1));
    let text = |text: &str, marks: Vec<Value>| {
        Value::Object(
            [
                ("marks".to_owned(), Value::Array(marks)),
                ("text".to_owned(), Value::String(text.to_owned())),
            ]
            .into_iter()
            .collect(),
        )
    };
    let bold = |from: f64, to: f64| {
        Value::Object(
            [
                ("from".to_owned(), Value::Float64(from)),
                ("key".to_owned(), Value::String("b".to_owned())),
                ("to".to_owned(), Value::Float64(to)),
                ("value".to_owned(), Value::Boolean(true)),
            ]
            .into_iter()
            .collect(),
        )
    };
    let seed = text("abcdefgh", Vec::new());
    let record = a.author(&|_| seed.clone())?.ok_or("no seed")?;
    let (_, entry) = deployment.push(a.writer, &record, &|_| seed.clone())?;
    let entry = entry.ok_or("no entry")?;
    a.receive(&entry, deployment.written(entry.seq))?;
    b.receive(&entry, deployment.written(entry.seq))?;
    let marked = text("abcdefgh", vec![bold(0.0, 6.0)]);
    let inserted = text("abcXdefgh", Vec::new());
    let mark = a.author(&|_| marked.clone())?.ok_or("no mark")?;
    let insert = b.author(&|_| inserted.clone())?.ok_or("no insert")?;
    let mut entries = Vec::new();
    let (_, entry) = deployment.push(b.writer, &insert, &|_| inserted.clone())?;
    entries.extend(entry);
    let (outcome, entry) = deployment.push(a.writer, &mark, &|_| marked.clone())?;
    entries.extend(entry);
    for entry in &entries {
        a.receive(entry, deployment.written(entry.seq))?;
        b.receive(entry, deployment.written(entry.seq))?;
    }
    let same = Pager::default().root(&a.canonical) == Pager::default().root(&b.canonical);
    Ok(format!(
        "mark {} | head {:?} | devices equal {same}",
        outcome.name(),
        deployment.head.render(&[])
    ))
}

#[expect(clippy::too_many_lines, reason = "one arm a command")]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |at: usize| {
        args.get(at)
            .and_then(|text| text.parse::<u64>().ok())
            .unwrap_or(0)
    };
    match args.first().map(String::as_str) {
        Some("script") if args.len() == 6 => {
            let out = script(&args[1], number(2), number(3), number(4));
            if std::fs::write(&args[5], out.to_string()).is_err() {
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Some("run") => {
            let mut failed = false;
            for path in &args[1..] {
                match run(path) {
                    Ok(lines) => {
                        for line in lines {
                            failed |= line.starts_with("error") || line.contains("converged=false");
                            println!("{path} {line}");
                        }
                    }
                    Err(error) => {
                        eprintln!("{error}");
                        failed = true;
                    }
                }
            }
            if failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Some("v2") => {
            let mut failed = false;
            for path in &args[1..] {
                match run_v2(path) {
                    Ok((lines, broke)) => {
                        failed |= broke;
                        for line in lines {
                            println!("{path} {line}");
                        }
                    }
                    Err(error) => {
                        eprintln!("{error}");
                        failed = true;
                    }
                }
            }
            if failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Some("marks") => match marks() {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("probe") if args.len() == 2 => match probe(usize::try_from(number(1)).unwrap_or(0)) {
            Ok(lines) => {
                for line in lines {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("pipe") if args.len() == 6 => {
            match pipe(&args[1], number(2), number(3), number(4), number(5)) {
                Ok(lines) => {
                    for line in lines {
                        println!("{} k={} {line}", args[1], number(5));
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("ranges") => match gates::ranges() {
            Ok(lines) => {
                for line in lines {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("dropcase") => match gates::dropcase() {
            Ok(lines) => {
                for line in lines {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("chains") => match gates::chains() {
            Ok(lines) => {
                for line in lines {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("g19") => match costs::lists() {
            Ok(lines) => {
                for line in lines {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("g20") => match costs::trees() {
            Ok(lines) => {
                for line in lines {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("g18") => match costs::marks(
            args.get(1)
                .and_then(|text| text.parse().ok())
                .unwrap_or(500),
        ) {
            Ok(lines) => {
                for line in lines {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("hashes") => match gates::hashes(
            args.get(1)
                .and_then(|text| text.parse().ok())
                .unwrap_or(300),
        ) {
            Ok(lines) => {
                for line in lines {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Some("noroot") if args.len() == 6 => {
            match noroot(&args[1], number(2), number(3), number(4), number(5)) {
                Ok(lines) => {
                    for line in lines {
                        println!("{} k={} {line}", args[1], number(5));
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("pipeline") if args.len() == 6 => {
            let size = usize::try_from(number(2)).unwrap_or(0);
            let lag = usize::try_from(number(4)).unwrap_or(1);
            match pipeline(&args[1], size, number(3), lag, number(5) == 1) {
                Ok(lines) => {
                    for line in lines {
                        println!("{line}");
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("cost") if args.len() == 5 => {
            let size = usize::try_from(number(2)).unwrap_or(0);
            match cost(&args[1], size, number(3), number(4)) {
                Ok(lines) => {
                    for line in lines {
                        println!("{line}");
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!(
                "usage: kinds script <kind> <seed> <steps> <writers> <out.json> | run <script.json>... | cost <kind> <size> <edits> <seed>"
            );
            ExitCode::FAILURE
        }
    }
}

/// Gate G1: `writers` writers each with `k` records in flight, every record pushed as it is
/// authored and its device hearing the feed once `k` of its pushes are unanswered; one push in
/// twenty run by a handler that writes otherwise (Head). The v2 candidate is held to the oracle
/// and to full branches at every placement, and every 16 steps the deployment expires overrides
/// by pin and collects. With `EVENT` (`snapshot`, `reclaim`, `reopen`, `switch`), every ten steps
/// each device holding an override above its pin meets that event, as the design carries it
/// (`CARRY`) or not.
fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        for nibble in [byte >> 4, byte & 0xf] {
            out.push(char::from(b"0123456789abcdef"[usize::from(nibble)]));
        }
    }
    out
}

fn chars(value: &Value) -> Vec<char> {
    match value {
        Value::String(text) => text.chars().collect(),
        _ => Vec::new(),
    }
}

/// One push as `Logged` holds it, beside its writer's `B` and the canonical text after it.
#[expect(clippy::too_many_arguments, reason = "one push, whole")]
fn logged(
    writer: Writer,
    record: &Record,
    own: &Own,
    merged: bool,
    b: &Value,
    entry: &Entry,
    before: &Value,
    after: &Value,
) -> Json {
    let mut text = chars(b);
    let mut removed = String::new();
    for edit in &own.edits {
        match &edit.change {
            sequence::Change::Insert { rank, text: put } => {
                let at = usize::try_from(*rank).unwrap_or(0);
                text.splice(at..at, put.chars());
            }
            sequence::Change::Delete { rank, len } => {
                let at = usize::try_from(*rank).unwrap_or(0);
                let end = at + usize::try_from(*len).unwrap_or(0);
                removed.extend(text.drain(at..end));
            }
            _ => {}
        }
    }
    let mut canonical = chars(before);
    let mut erased = String::new();
    for canon in &entry.ops {
        match &canon.op {
            sequence::Op::Insert {
                rank, text: put, ..
            } => {
                let at = usize::try_from(*rank).unwrap_or(0);
                canonical.splice(at..at, put.chars());
            }
            sequence::Op::Delete { rank, len, .. } => {
                let at = usize::try_from(*rank).unwrap_or(0);
                let end = at + usize::try_from(*len).unwrap_or(0);
                erased.extend(canonical.drain(at..end));
            }
            _ => {}
        }
    }
    json!({
        "writer": hex(&writer.0),
        "counter": record.counter,
        "base": field(record).base,
        "b": chars(b).into_iter().collect::<String>(),
        "merged": merged,
        "seq": entry.seq,
        "row": {
            "seq": entry.seq,
            "base": own.base,
            "writer": hex(&entry.writer.0),
            "counter": entry.counter,
            "head": entry.head_of.map(|(of, counter)| json!({"writer": hex(&of.0), "counter": counter})),
            "changes": hex(&sequence::Edit::bytes(&own.edits)),
            "removed": removed,
            "entry": hex(&entry.encode()),
            "erased": erased,
            "length": chars(after).len(),
        },
        "text": chars(after).into_iter().collect::<String>(),
    })
}

#[expect(clippy::too_many_lines, reason = "the driver and its report")]
fn pipe(kind: &str, seed: u64, steps: u64, writers: u64, k: u64) -> Result<Vec<String>, Fail> {
    let mut run = Run::new(kind, usize::try_from(writers)?).ok_or("no schema")?;
    let all: Vec<Writer> = run.devices.iter().map(|device| device.writer).collect();
    if kind == "text" || kind == "rich" {
        run.candidate = Some(v2::Candidate::new(&all, kind == "rich"));
    } else {
        run.fields = Some(fields::Candidate::new(&named(kind).ok_or("no schema")?)?);
    }
    let dump = std::env::var("DUMP").ok();
    if dump.is_some() {
        run.dump = Some(Vec::new());
    }
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let event = std::env::var("EVENT").ok();
    let carry = std::env::var("CARRY").is_ok();
    let mut away: Option<(usize, u64)> = None;
    let mut unanswered = vec![0u64; run.devices.len()];
    let mut fired = 0u64;
    let started = Instant::now();
    for step in 0..steps {
        let d = usize::try_from(random.below(writers))?;
        if let (Some(kind), Some(candidate)) = (&event, &mut run.fields) {
            if step % 10 == 5 && kind == "reopen" {
                candidate.reopen();
                fired += 1;
            }
        }
        if let Some(kind) = &event {
            if step % 10 == 5 {
                for who in 0..run.devices.len() {
                    let device = &run.devices[who];
                    let (writer, pin) = (device.writer, device.pin());
                    if let Some(candidate) = &mut run.candidate {
                        if candidate.live(&writer, pin) > 0 {
                            candidate.event(writer, kind, carry);
                            fired += 1;
                            if kind == "switch" && away.is_none() {
                                away = Some((who, step + 100));
                            }
                        }
                    }
                }
            }
        }
        if let Some((who, until)) = away {
            if step >= until {
                away = None;
            } else if d == who {
                continue;
            }
        }
        let params = random.params();
        let divergent = random.below(20) == 0;
        run.edit(d, params, divergent)?;
        if !run.outbox[d].is_empty() {
            run.push(d)?;
            unanswered[d] += 1;
        }
        if unanswered[d] >= k {
            let count = run.inbox[d].len();
            run.deliver(d, count)?;
            unanswered[d] = 0;
        }
        if step % 16 == 0 && std::env::var("NOCOLLECT").is_err() {
            let pins: std::collections::HashMap<Writer, u64> = run
                .devices
                .iter()
                .map(|device| (device.writer, device.pin()))
                .collect();
            let floor = pins.values().copied().min().unwrap_or(0);
            if let Some(candidate) = &mut run.candidate {
                candidate.expire(&pins);
                candidate.collect(floor);
            }
            if let Some(candidate) = &mut run.fields {
                candidate.expire(&pins);
                candidate.collect(floor);
            }
        }
        if step % 100 == 0 {
            if let Some(candidate) = &mut run.candidate {
                candidate.sample(k);
            }
        }
        run.lines.clear();
    }
    run.finish()?;
    if let (Some(path), Some(pushes)) = (&dump, &run.dump) {
        std::fs::write(path, Json::Array(pushes.clone()).to_string())?;
    }
    let mut out: Vec<String> = run
        .lines
        .iter()
        .filter(|line| line.starts_with("end"))
        .cloned()
        .collect();
    let g = run
        .candidate
        .as_ref()
        .map_or_else(v2::Gates::default, |candidate| candidate.gates.clone());
    let hashes = run
        .candidate
        .as_ref()
        .map_or_else(sequence::v2::Hashes::default, v2::Candidate::hashes);
    if run.candidate.is_some() {
        out.push(format!(
            "g1 placements={} oracle-mismatches={} root-mismatches={} b={}/{} errors={} rebuild-checks={} rebuild-mismatches={} resolutions={} differing={} device-frames={} differing={} events={fired} overrides-held-max={} bound(2k+10)-breaks={} expired={} marks-expired={} expired-read={} drops={} purges={} kept-fix3={} waited-named={} codec-pages={} codec-differing={} below-own-head={} base-at-a-drop={} hashes(leaves/pages)={}/{} ({:.1} s)",
            g.placements,
            g.mismatches,
            g.roots,
            g.b_checked - g.b_mismatches,
            g.b_checked,
            g.errors,
            g.rebuild_checks,
            g.rebuild_mismatches,
            g.resolve_checked,
            g.resolve_differ,
            g.dev_checked,
            g.dev_differ,
            g.held_max,
            g.held_bound_breaks,
            g.expired,
            g.marks_expired,
            g.expired_read,
            g.drops,
            g.purges,
            g.kept,
            g.waited_named,
            g.codec_pages,
            g.codec_differ,
            g.under_head,
            g.at_drop,
            hashes.leaves,
            hashes.pages,
            started.elapsed().as_secs_f64()
        ));
    }
    if let Some(candidate) = &run.candidate {
        let (old_blocks, old_bytes) = run.spent.mean();
        let (blocks, bytes) = candidate.spent.mean();
        out.push(format!(
            "bar heap a push: old engine {old_blocks} blocks / {old_bytes} bytes, v2 {blocks} blocks / {bytes} bytes"
        ));
    }
    for (kind, first) in &g.firsts {
        out.push(format!(
            "g1 first {kind}: {}",
            first.chars().take(1500).collect::<String>()
        ));
    }
    if let Some(candidate) = &run.candidate {
        out.push(candidate.size());
    }
    if let Some(candidate) = &run.fields {
        out.push(candidate.size());
        let g = &candidate.gates;
        let hashes = candidate.hashes();
        out.push(format!(
            "g1 placements={} oracle-mismatches={} render-mismatches={} b={}/{} errors={} follower-mismatches={} oracle-roots={}/{} expired={} drops={} purges={} kept-latest={} reopens={fired} pages-written={} reopen-differing={} g4 checks={} wrong={} flags-max={} eager-max={} flag-breaks={} hashes(leaves/pages)={}/{} ({:.1} s)",
            g.placements,
            g.mismatches,
            g.renders,
            g.b_checked - g.b_mismatches,
            g.b_checked,
            g.errors,
            g.follower,
            g.oracle_roots - g.oracle_root_mismatches,
            g.oracle_roots,
            g.expired,
            g.drops,
            g.purges,
            g.kept,
            g.pages,
            g.reopen_differ,
            g.retraction_checks,
            g.wrong,
            g.flags_max,
            g.eager_max,
            g.flag_breaks,
            hashes.leaves,
            hashes.pages,
            started.elapsed().as_secs_f64()
        ));
        let (old_blocks, old_bytes) = run.spent.mean();
        let (blocks, bytes) = candidate.spent.mean();
        out.push(format!(
            "bar heap a push: old engine {old_blocks} blocks / {old_bytes} bytes, v2 {blocks} blocks / {bytes} bytes"
        ));
        for (kind, first) in &g.firsts {
            out.push(format!(
                "g1 first {kind}: {}",
                first.chars().take(1500).collect::<String>()
            ));
        }
    }
    Ok(out)
}

enum Delivery {
    Entry(model::Entry),
    Settled(u64, model::Outcome),
}

/// What one model-A run on the v2 engine came to, for G3's comparison.
#[derive(Default)]
struct Outcomes {
    /// Each entry's seq, its record and its ops' bytes.
    entries: Vec<(u64, u64, String)>,
    /// Each record's settlement, by device and counter.
    settled: BTreeMap<(usize, u64), &'static str>,
    roots: Vec<[u8; 32]>,
    authored: u64,
    merged: u64,
    archived: u64,
    pending: u64,
    parted: u64,
    root_heads: u64,
    rooted: Vec<(usize, u64)>,
}

/// One model-A run on the v2 engine: the `pipe` driver's schedule.
fn modeled(
    kind: &str,
    seed: u64,
    steps: u64,
    writers: u64,
    k: u64,
    root: bool,
) -> Result<Outcomes, Fail> {
    if kind != "text" {
        return Err("the v2 engine places text alone in this wave".into());
    }
    let count = usize::try_from(writers)?;
    let mut deployment = model::Deployment::new(root);
    let mut devices: Vec<model::Device> = (0..count)
        .map(|at| model::Device::new(writer(at)))
        .collect();
    let mut inbox: Vec<VecDeque<Delivery>> = (0..count).map(|_| VecDeque::new()).collect();
    let mut unanswered = vec![0u64; count];
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut out = Outcomes::default();
    let deliver = |devices: &mut Vec<model::Device>,
                   inbox: &mut Vec<VecDeque<Delivery>>,
                   d: usize|
     -> Result<(), Fail> {
        while let Some(message) = inbox[d].pop_front() {
            match message {
                Delivery::Entry(entry) => devices[d].receive(&entry)?,
                Delivery::Settled(counter, outcome) => devices[d].settle(counter, outcome)?,
            }
        }
        Ok(())
    };
    for _ in 0..steps {
        let d = usize::try_from(random.below(writers))?;
        let params = random.params();
        let divergent = random.below(20) == 0;
        let made = devices[d].author(&|value: &Value| mutate(kind, value, params))?;
        if let Some(record) = made {
            out.authored += 1;
            let used = if divergent { diverge(params) } else { params };
            let (outcome, entry) =
                deployment.push(devices[d].writer, &record, &|value: &Value| {
                    mutate(kind, value, used)
                })?;
            out.settled.insert(
                (d, record.counter),
                match outcome {
                    model::Outcome::Merge => "merge",
                    model::Outcome::Head => "head",
                    model::Outcome::None => "none",
                },
            );
            if let Some(entry) = entry {
                let mut bytes = Vec::new();
                for op in &entry.ops {
                    let mut out = value::Writer::new();
                    sequence::v2::Op {
                        path: Vec::new(),
                        form: op.clone(),
                    }
                    .write(&mut out);
                    bytes.extend(out.finish());
                }
                out.entries.push((entry.seq, record.counter, short(&bytes)));
                for held in &mut inbox {
                    held.push_back(Delivery::Entry(entry.clone()));
                }
            }
            inbox[d].push_back(Delivery::Settled(record.counter, outcome));
            unanswered[d] += 1;
        }
        if unanswered[d] >= k {
            deliver(&mut devices, &mut inbox, d)?;
            unanswered[d] = 0;
        }
    }
    for d in 0..count {
        deliver(&mut devices, &mut inbox, d)?;
    }
    let root_of = deployment.root();
    let head = out.entries.last().map_or(0, |entry| entry.0);
    out.roots.push(root_of);
    for device in &mut devices {
        let root = device.root();
        out.roots.push(root);
        out.parted += u64::from(root != root_of || device.seq != head);
        out.merged += device.merged;
        out.archived += device.archived;
        out.pending += device.pending() as u64;
    }
    out.root_heads = deployment.root_heads;
    out.rooted = deployment
        .rooted
        .iter()
        .filter_map(|(held, counter)| {
            devices
                .iter()
                .position(|device| device.writer == *held)
                .map(|d| (d, *counter))
        })
        .collect();
    Ok(out)
}

/// Gate G3: the v2 engine's model A run with the view-root check and without it, compared by
/// identity: every entry's op bytes, every settlement, every replica's final root, and the
/// no-write-lost accounting.
fn noroot(kind: &str, seed: u64, steps: u64, writers: u64, k: u64) -> Result<Vec<String>, Fail> {
    let started = Instant::now();
    let with = modeled(kind, seed, steps, writers, k, true)?;
    let without = modeled(kind, seed, steps, writers, k, false)?;
    let prefix = with
        .entries
        .iter()
        .zip(&without.entries)
        .take_while(|(a, b)| a == b)
        .count();
    let first = with
        .rooted
        .iter()
        .map(|(d, counter)| {
            with.settled
                .keys()
                .position(|key| *key == (*d, *counter))
                .unwrap_or(0)
        })
        .min();
    let mut explained = 0u64;
    let mut unexplained = 0u64;
    let mut root_after: BTreeMap<usize, u64> = BTreeMap::new();
    for (d, counter) in &with.rooted {
        let held = root_after.entry(*d).or_insert(*counter);
        *held = (*held).min(*counter);
    }
    for (key, outcome) in &with.settled {
        let theirs = without.settled.get(key).copied();
        if theirs == Some(*outcome) {
            continue;
        }
        // A root Head, or a later record of its writer whose view folded it as merged.
        if *outcome == "head"
            && theirs == Some("merge")
            && root_after.get(&key.0).is_some_and(|from| key.1 >= *from)
        {
            explained += 1;
        } else {
            unexplained += 1;
        }
    }
    let identical = with.entries == without.entries
        && with.settled == without.settled
        && with.roots == without.roots;
    let lost = |out: &Outcomes| out.authored - out.merged - out.archived - out.pending;
    let heads = |out: &Outcomes| {
        out.settled
            .values()
            .filter(|outcome| **outcome == "head")
            .count()
    };
    let _ = first;
    Ok(vec![format!(
        "g3 records={} entries={} identical={identical} equal-entries-before-first-root-head={prefix} root-heads(with)={} merged-past-a-differing-root(without)={} settlements-differing-after-divergence: explained={explained} other={unexplained} lost={}/{} parted={}/{} pending={}/{} heads={}/{} ({:.1} s)",
        with.authored,
        with.entries.len(),
        with.root_heads,
        without.root_heads,
        lost(&with),
        lost(&without),
        with.parted,
        without.parted,
        with.pending,
        without.pending,
        heads(&with),
        heads(&without),
        started.elapsed().as_secs_f64()
    )])
}
