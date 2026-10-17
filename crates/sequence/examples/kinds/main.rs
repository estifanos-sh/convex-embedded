//! The Rust half of the kinds harness (`packages/embedded/bench/run.ts --race merge`):
//!
//! - `kinds script <kind> <seed> <steps> <writers> <out.json>` writes a concurrent history for
//!   one schema: writers authoring on their views, pushing and catching up at random, some pushes
//!   run by a handler that writes otherwise (Head);
//! - `kinds run <script.json>...` runs each history through model A on the v2 field
//!   (`sim.rs`): a deployment and its devices, the deployment expiring each writer's overrides
//!   at its pin, collecting at the floor and opening its head again from its pages every eighth
//!   push. It prints one line per event (every record's and entry's bytes, every root and every
//!   reopen), then whether every device converged on the deployment's root. `bench/walker.ts
//!   kinds run` prints the same lines from the TypeScript port;
//! - `ranges`, `dropcase`, `chains`, `hashes` (G9, G15; `gates.rs`) and `g18`, `g19`, `g20`,
//!   `g21` (`costs.rs`) are the v2 engine's counted gates.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::cast_precision_loss,
    reason = "a measurement harness: its sizes and counts stay far below 2^52"
)]

use std::collections::{BTreeMap, VecDeque};
use std::process::ExitCode;

mod apps;
mod costs;
mod gates;
mod scale;
mod sim;

use apps::{diverge, mutate};
use sequence::{Entry, Kind, Own, Record, Writer};
use serde_json::{json, Value as Json};
use sim::{field, short, Deployment, Device};
use value::Value;

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

type Fail = Box<dyn std::error::Error>;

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

fn writer(index: usize) -> Writer {
    Writer::replica(&format!("kinds replica-{index}"))
}

/// Pushes between two collections.
const COLLECT: u64 = 8;

struct Run {
    kind: String,
    deployment: Deployment,
    devices: Vec<Device>,
    outbox: Vec<VecDeque<(Record, [u32; 4], bool)>>,
    inbox: Vec<VecDeque<(Entry, Option<Own>)>>,
    lines: Vec<String>,
    tally: BTreeMap<&'static str, u64>,
    pushes: u64,
    reopens: (u64, u64),
}

impl Run {
    fn new(kind: &str, writers: usize) -> Result<Self, Fail> {
        let schema = named(kind).ok_or_else(|| format!("no schema {kind}"))?;
        Ok(Self {
            kind: kind.to_owned(),
            deployment: Deployment::new(schema.clone())?,
            devices: (0..writers)
                .map(|at| Device::new(&schema, writer(at)))
                .collect::<Result<_, _>>()?,
            outbox: (0..writers).map(|_| VecDeque::new()).collect(),
            inbox: (0..writers).map(|_| VecDeque::new()).collect(),
            lines: Vec::new(),
            tally: BTreeMap::new(),
            pushes: 0,
            reopens: (0, 0),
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

    fn broadcast(&mut self, entry: &Entry) {
        let written = self.deployment.written(entry.seq).cloned();
        for inbox in &mut self.inbox {
            inbox.push_back((entry.clone(), written.clone()));
        }
    }

    fn push(&mut self, device: usize) -> Result<(), Fail> {
        let Some((record, params, divergent)) = self.outbox[device].pop_front() else {
            return Ok(());
        };
        let kind = self.kind.clone();
        let params = if divergent { diverge(params) } else { params };
        let writer = self.devices[device].writer;
        let pin = self.devices[device].floor(record.counter);
        let (outcome, entry) = self
            .deployment
            .push(writer, &record, pin, &|value: &Value| {
                mutate(&kind, value, params)
            })?;
        *self.tally.entry(outcome.name()).or_default() += 1;
        self.lines.push(format!(
            "push d={device} c={} {} seq={} entry={} root={}",
            record.counter,
            outcome.name(),
            entry.seq,
            short(&entry.encode()),
            short(&entry.root.unwrap_or_default())
        ));
        self.broadcast(&entry);
        self.pushes += 1;
        if self.pushes.is_multiple_of(COLLECT) {
            self.collect()?;
        }
        Ok(())
    }

    /// Every writer's overrides expire at its pin, the deployment collects at the floor, and its
    /// head is opened again from its pages.
    fn collect(&mut self) -> Result<(), Fail> {
        for device in &self.devices {
            self.deployment.pin(device.writer, device.pin());
        }
        if let Some(entry) = self.deployment.collect()? {
            self.lines.push(format!(
                "collect seq={} entry={} root={}",
                entry.seq,
                short(&entry.encode()),
                short(&entry.root.unwrap_or_default())
            ));
            self.broadcast(&entry);
        }
        let (tops, same) = self.deployment.reopen()?;
        self.reopens.0 += u64::from(same);
        self.reopens.1 += 1;
        self.lines.push(format!(
            "reopen seq={} tops={tops} same={same}",
            self.deployment.seq
        ));
        Ok(())
    }

    fn deliver(&mut self, device: usize, count: usize) -> Result<(), Fail> {
        for _ in 0..count {
            let Some((entry, written)) = self.inbox[device].pop_front() else {
                break;
            };
            self.devices[device].receive(&entry, written.as_ref())?;
        }
        let held = &mut self.devices[device];
        let mut view = held.overlay()?;
        let root = held.canonical.root(&mut sequence::v2::Hashes::default())?;
        let viewed = view.root(&mut sequence::v2::Hashes::default())?;
        self.lines.push(format!(
            "deliver d={device} seq={} root={} view={}",
            held.seq,
            short(&root),
            short(&viewed)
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
        // Every device caught up, so the floor stands at the head: a collection drops every
        // tombstone the field holds, and once the devices have its drops the next purges them.
        for _ in 0..2 {
            self.collect()?;
            for device in 0..self.devices.len() {
                let count = self.inbox[device].len();
                self.deliver(device, count)?;
            }
        }
        let root = self
            .deployment
            .head
            .root(&mut sequence::v2::Hashes::default())?;
        let value = self.deployment.head.value()?;
        let mut converged = true;
        let mut pending = 0;
        for device in &mut self.devices {
            pending += device.pending();
            let mut view = device.overlay()?;
            converged &= device.seq == self.deployment.seq
                && device
                    .canonical
                    .root(&mut sequence::v2::Hashes::default())?
                    == root
                && view.root(&mut sequence::v2::Hashes::default())? == root
                && device.canonical.value()? == value;
        }
        converged &= pending == 0;
        let archived: u64 = self.devices.iter().map(|device| device.archived).sum();
        let errors = self.deployment.tally.errors
            + self
                .devices
                .iter()
                .map(|device| device.tally.errors)
                .sum::<u64>();
        let count = |name: &str| self.tally.get(name).copied().unwrap_or(0);
        self.lines.push(format!(
            "end seq={} root={} converged={converged} pending={pending} merge={} head={} archived={archived} errors={errors} drops={} purges={} reopens={}/{}",
            self.deployment.seq,
            short(&root),
            count("merge"),
            count("head"),
            self.deployment.tally.drops,
            self.deployment.tally.purges,
            self.reopens.0,
            self.reopens.1,
        ));
        let first = std::iter::once(&self.deployment.tally)
            .chain(self.devices.iter().map(|device| &device.tally))
            .find_map(|tally| tally.first.clone());
        if let Some(first) = first {
            eprintln!("first error: {first}");
        }
        Ok(())
    }
}

fn run(path: &str) -> Result<Vec<String>, Fail> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let loaded: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    let kind = loaded["kind"].as_str().unwrap_or("text");
    let writers = usize::try_from(loaded["writers"].as_u64().unwrap_or(2)).unwrap_or(2);
    let mut state = Run::new(kind, writers).map_err(|error| format!("{path}: {error}"))?;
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

/// Print a gate's lines, or its failure.
fn report(lines: Result<Vec<String>, String>) -> ExitCode {
    match lines {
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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |at: usize, default: u64| {
        args.get(at)
            .and_then(|text| text.parse::<u64>().ok())
            .unwrap_or(default)
    };
    match args.first().map(String::as_str) {
        Some("script") if args.len() == 6 => {
            let out = script(&args[1], number(2, 0), number(3, 0), number(4, 0));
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
                            failed |= line.starts_with("error")
                                || line.contains("converged=false")
                                || (line.starts_with("end ") && !line.contains(" errors=0 "));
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
        Some("ranges") => report(gates::ranges()),
        Some("dropcase") => report(gates::dropcase()),
        Some("chains") => report(gates::chains()),
        Some("hashes") => report(gates::hashes(number(1, 300))),
        Some("g18") => report(costs::marks(number(1, 500))),
        Some("g19") => report(costs::lists()),
        Some("g20") => report(costs::trees()),
        Some("g21") => report(costs::churn()),
        Some("scale") => report(scale::run()),
        _ => {
            eprintln!(
                "usage: kinds script <kind> <seed> <steps> <writers> <out.json> | run <script.json>... | ranges | dropcase | chains | hashes [edits] | g18 [marks] | g19 | g20 | g21"
            );
            ExitCode::FAILURE
        }
    }
}
