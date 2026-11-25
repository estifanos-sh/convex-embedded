//! The editing traces: `race <report.json> <trace.json>...` replays each editing trace
//! (`josephg/editing-traces`' sequential format, decompressed) through the device's held text,
//! one transaction per patch, and writes one row per trace.
//!
//! A row reads: `applyMs`, the replay applying each patch locally as its own transaction;
//! `updateMs` and `updateBytes`, a second replay that also encodes each transaction's update, the
//! bytes a peer is sent for it; `residentBytes`, the heap the document holds once the first
//! replay ends, counted by the allocator; `saveMs` and `saveBytes`, encoding the whole document;
//! and `loadMs`, decoding that save into a fresh document and reading its text. Every replay and
//! load is checked against the trace's final text.
//!
//! A concurrent trace (Eg-walker's `kind: "concurrent"` format) is not raced: its transactions
//! stand on branches no record the deployment sequences stands on.
#![expect(
    clippy::panic,
    reason = "a bench harness: an engine that refuses a trace ends the race loudly"
)]

use std::fs;
use std::time::Instant;

use serde_json::{Value as Json, json};

use crate::HEAP;

type Failure = String;

struct Patch {
    index: usize,
    remove: usize,
    insert: String,
}

struct Trace {
    name: String,
    patches: Vec<Patch>,
    end: String,
}

impl Trace {
    fn open(path: &str) -> Result<Self, Failure> {
        let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        let loaded: Json =
            serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
        let malformed = || format!("{path}: not an editing trace");
        let mut patches = Vec::new();
        for txn in loaded["txns"].as_array().ok_or_else(malformed)? {
            for patch in txn["patches"].as_array().ok_or_else(malformed)? {
                let number = |at: usize| {
                    patch[at]
                        .as_u64()
                        .and_then(|value| usize::try_from(value).ok())
                        .ok_or_else(malformed)
                };
                patches.push(Patch {
                    index: number(0)?,
                    remove: number(1)?,
                    insert: patch[2].as_str().ok_or_else(malformed)?.to_owned(),
                });
            }
        }
        let name = std::path::Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .map_or_else(
                || path.to_owned(),
                |name| name.trim_end_matches(".json").to_owned(),
            );
        Ok(Self {
            name,
            patches,
            end: loaded["endContent"]
                .as_str()
                .ok_or_else(malformed)?
                .to_owned(),
        })
    }
}

/// Ours, the device's held text (`storage::held::Chars`): each patch a local record, keyed and
/// folded into the head as the device folds one it is its own folder for, its update the row its
/// push would carry.
struct Ours {
    field: storage::held::Chars,
}

impl Ours {
    /// The patch's records: its delete, then its insert.
    fn write(&mut self, patch: &Patch) -> Vec<i64> {
        let wide = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
        let at = wide(patch.index);
        let mut counters = Vec::with_capacity(2);
        if patch.remove > 0 {
            match self.field.delete(at, wide(patch.remove)) {
                Ok(counter) => counters.push(counter),
                Err(error) => panic!("the held text refused a delete: {error}"),
            }
        }
        if !patch.insert.is_empty() {
            match self.field.insert(at, &patch.insert) {
                Ok(counter) => counters.push(counter),
                Err(error) => panic!("the held text refused an insert: {error}"),
            }
        }
        counters
    }

    fn fold(&mut self, counters: &[i64]) {
        for counter in counters {
            if let Err(error) = self.field.fold(*counter) {
                panic!("the held text cannot fold its record: {error}");
            }
        }
    }

    fn new() -> Self {
        Self::load(&[])
    }

    fn apply(&mut self, patch: &Patch) {
        let counters = self.write(patch);
        self.fold(&counters);
    }

    fn update(&mut self, patch: &Patch) -> usize {
        let counters = self.write(patch);
        if let Err(error) = self.field.mint(counters.len()) {
            panic!("the held text cannot key its records: {error}");
        }
        let mut bytes = 0;
        for (_, ops) in self.field.send(counters.len()) {
            match (sequence::chunk::op::Row { ops }).encode(sequence::chunk::op::Row::OWN) {
                Ok(row) => bytes += row.len(),
                Err(error) => panic!("the held text cannot encode its row: {error}"),
            }
        }
        self.fold(&counters);
        bytes
    }

    fn save(&self) -> Vec<u8> {
        self.field.render().into_bytes()
    }

    fn load(saved: &[u8]) -> Self {
        let Ok(text) = std::str::from_utf8(saved) else {
            panic!("the held text's save is not UTF-8");
        };
        match storage::held::Chars::seed(text) {
            Ok(field) => Self { field },
            Err(error) => panic!("the held text cannot seed its save: {error}"),
        }
    }

    fn text(&self) -> String {
        self.field.render()
    }
}

fn milliseconds(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1_000.0
}

fn checked(trace: &Trace, stage: &str, text: &str) -> Result<(), Failure> {
    if text == trace.end {
        Ok(())
    } else {
        Err(format!(
            "the held text on {}: the text after {stage} is not the trace's ({} chars, not {})",
            trace.name,
            text.chars().count(),
            trace.end.chars().count()
        ))
    }
}

fn race(trace: &Trace) -> Result<Json, Failure> {
    let started = Instant::now();
    let (usage, (subject, apply)) = HEAP.measure(|| {
        let mut subject = Ours::new();
        let started = Instant::now();
        for patch in &trace.patches {
            subject.apply(patch);
        }
        (subject, milliseconds(started))
    });
    checked(trace, "its replay", &subject.text())?;
    let saving = Instant::now();
    let saved = subject.save();
    let save = milliseconds(saving);
    drop(subject);
    let loading = Instant::now();
    let loaded = Ours::load(&saved);
    let text = loaded.text();
    let load = milliseconds(loading);
    checked(trace, "its load", &text)?;
    drop(loaded);
    let mut subject = Ours::new();
    let mut encoded = 0;
    let updating = Instant::now();
    for patch in &trace.patches {
        encoded += subject.update(patch);
    }
    let update = milliseconds(updating);
    checked(trace, "its update replay", &subject.text())?;
    let row = json!({
                "trace": trace.name,
        "host": "native",
        "patches": trace.patches.len(),
        "chars": trace.end.chars().count(),
        "applyMs": apply,
        "updateMs": update,
        "updateBytes": encoded,
        "residentBytes": usage.live,
        "peakBytes": usage.peak,
        "allocations": usage.blocks,
        "allocatedBytes": usage.allocated,
        "saveMs": save,
        "saveBytes": saved.len(),
        "loadMs": load,
    });
    eprintln!(
        "{}: {:.3} µs/op, {:.0} bytes allocated/op, {:.1} s in all",
        trace.name,
        apply * 1_000.0 / f64::from(u32::try_from(trace.patches.len()).unwrap_or(u32::MAX)),
        u32::try_from(usage.allocated).map_or(f64::MAX, f64::from)
            / f64::from(u32::try_from(trace.patches.len()).unwrap_or(u32::MAX)),
        started.elapsed().as_secs_f64()
    );
    Ok(row)
}

pub(crate) fn run(arguments: &[String]) -> Result<(), Failure> {
    let [out, traces @ ..] = arguments else {
        return Err("usage: race <report.json> <trace.json>...".to_owned());
    };
    let mut rows = Vec::new();
    for path in traces {
        let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        let loaded: Json =
            serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
        // A concurrent trace's transactions stand on other branches than the head, which no
        // record the deployment sequences does; only the engine parity types them, as records.
        if loaded["kind"].as_str() == Some("concurrent") {
            continue;
        }
        let trace = Trace::open(path)?;
        rows.push(race(&trace)?);
    }
    let report = json!({ "host": "native", "rows": rows });
    fs::write(out, report.to_string()).map_err(|error| format!("{out}: {error}"))
}
