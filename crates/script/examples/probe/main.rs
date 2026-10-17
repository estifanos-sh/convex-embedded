//! The engine's probes against a stub core (`stub.rs`), one JSON line a measurement:
//!
//!   probe cold <pack>        a fresh process's open, first query and first mutation, footprint
//!   probe launch cold <pack> the same in a child, with exec-to-main time
//!   probe bench <pack>       per-op micro operations and the text, items and page workloads
//!   probe coverage <pack>    every coverage row's answer under QuickJS-ng
//!   probe repeat <pack> <function> <count> <n>   one handler `count` times, for a profile
//!
//! Built with `--features heap`, it counts the engine's allocations per op through the counting
//! allocator (`crates/heap`), the stub's own subtracted.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::exit,
    reason = "a measurement harness prints its report and casts its counts to report them"
)]

mod memory;
mod stub;

use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use script::{Engine, Now, Pack, Run, RunId};
use value::{Object, Value};

use crate::stub::Stub;

#[cfg(feature = "heap")]
#[global_allocator]
pub static HEAP: heap::Heap = heap::Heap::new();

fn fail(what: &str, error: &str) -> ! {
    println!(
        "{{\"kind\":\"error\",\"what\":{},\"error\":{}}}",
        quote(what),
        quote(error)
    );
    std::process::exit(2);
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => {
                write!(out, "\\u{:04x}", c as u32).ok();
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn line(fields: &[(&str, String)]) {
    let body: Vec<String> = fields
        .iter()
        .map(|(key, value)| format!("\"{key}\":{value}"))
        .collect();
    println!("{{{}}}", body.join(","));
}

fn object(fields: &[(&str, Value)]) -> Value {
    Value::Object(
        fields
            .iter()
            .map(|(name, value)| (*name, value.clone()))
            .collect::<Object>(),
    )
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn number(value: f64) -> Value {
    Value::Float64(value)
}

/// A harness's run: a fixed seed and clock unless a probe names its own.
struct Harness {
    engine: Engine,
    stub: Stub,
    runs: u64,
    now: Now,
    seed: [u8; 16],
}

impl Harness {
    fn open(path: &Path) -> (Self, f64, f64) {
        let at = Instant::now();
        let bytes = std::fs::read(path).unwrap_or_else(|error| fail("read", &error.to_string()));
        let read = ms(at);
        let at = Instant::now();
        let pack = Pack::decode(bytes).unwrap_or_else(|error| fail("pack", &error.to_string()));
        let engine = Engine::open(pack).unwrap_or_else(|error| fail("open", &error.to_string()));
        let opened = ms(at);
        let harness = Self {
            engine,
            stub: Stub::default(),
            runs: 0,
            now: Now {
                wall_ms: 1_792_238_400_000.0,
                mono_ms: 1234.5,
            },
            seed: *b"sixteen seed bit",
        };
        (harness, read, opened)
    }

    fn call(&mut self, function: &str, args: &[u8]) -> Result<Vec<u8>, String> {
        self.runs += 1;
        let run = Run {
            id: RunId(self.runs),
            function,
            args,
            seed: self.seed,
            now: self.now,
        };
        if let Err(error) = self.engine.run(&mut self.stub, run) {
            return Err(error.to_string());
        }
        self.stub.take()
    }

    fn op(&mut self, function: &str, args: &Value) -> Vec<u8> {
        let args = args.encode();
        self.call(function, &args)
            .unwrap_or_else(|error| fail(function, &error))
    }
}

fn ms(at: Instant) -> f64 {
    at.elapsed().as_secs_f64() * 1e3
}

fn memory_fields(at: &str) -> Vec<(&'static str, String)> {
    let memory = memory::now();
    vec![
        ("kind", quote("memory")),
        ("at", quote(at)),
        ("resident", format!("{}", memory.resident)),
        ("peak", format!("{}", memory.peak)),
    ]
}

fn monotonic() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is the struct the call fills.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// Spawns this binary again for the mode after `launch`, handing it the clock at the spawn, so the
/// child reports exec-to-main time (dynamic linking and page-in) beside its own marks.
fn launch(args: &[String]) {
    let started = monotonic();
    let status = std::process::Command::new(&args[0])
        .args(&args[2..])
        .env("PROBE_T0", started.to_string())
        .status();
    if !status.is_ok_and(|status| status.success()) {
        std::process::exit(2);
    }
}

fn exec_ms(main_at: u64) -> f64 {
    std::env::var("PROBE_T0")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map_or(-1.0, |started| main_at.saturating_sub(started) as f64 / 1e6)
}

fn empty_note() -> Value {
    object(&[
        (
            "body",
            object(&[("text", text("")), ("marks", Value::Array(vec![]))]),
        ),
        ("plain", text("")),
        ("doc", object(&[])),
    ])
}

fn card(n: i32) -> Value {
    if n % 2 == 0 {
        object(&[
            ("n", number(f64::from(n))),
            ("note", text(&format!("note {n}"))),
        ])
    } else {
        object(&[("n", number(f64::from(n)))])
    }
}

fn expected_page() -> Value {
    Value::Array(
        (0..50)
            .map(|n| {
                object(&[
                    ("n", number(f64::from(n))),
                    (
                        "note",
                        if n % 2 == 0 {
                            text(&format!("note {n}"))
                        } else {
                            Value::Null
                        },
                    ),
                ])
            })
            .collect(),
    )
}

fn cold(path: &Path, main_at: u64) {
    let (mut harness, read, opened) = Harness::open(path);
    let note = harness.stub.insert("notes", empty_note());
    for n in 0..50 {
        harness.stub.insert("cards", card(n));
    }
    let at = Instant::now();
    let page = harness.op("notes:page", &object(&[("limit", number(50.0))]));
    let query = ms(at);
    let at = Instant::now();
    harness.op(
        "notes:type",
        &object(&[("id", text(&note)), ("text", text("a"))]),
    );
    let mutation = ms(at);
    let correct = Value::decode(&page).ok() == Some(expected_page());
    let mut fields = vec![
        ("kind", quote("cold")),
        ("exec", format!("{:.3}", exec_ms(main_at))),
        ("read", format!("{read:.3}")),
        ("open", format!("{opened:.3}")),
        ("query", format!("{query:.3}")),
        ("mutation", format!("{mutation:.3}")),
        ("total", format!("{:.3}", opened + query + mutation)),
        ("correct", correct.to_string()),
        ("heap", harness.engine.memory().bytes.to_string()),
    ];
    fields.extend(memory_fields("cold").into_iter().skip(2));
    line(&fields);
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[((sorted.len() as f64 - 1.0) * p).round() as usize]
}

/// Per-op counts: allocations the engine made (the stub's subtracted), nanoseconds at p50 and
/// p95, and the stub's own nanoseconds.
struct Counted {
    ns: Vec<f64>,
    stub_ns: f64,
    allocations: f64,
}

#[cfg(feature = "heap")]
fn allocations() -> u64 {
    HEAP.thread().blocks
}

#[cfg(not(feature = "heap"))]
fn allocations() -> u64 {
    0
}

fn measure(
    harness: &mut Harness,
    ops: usize,
    mut args: impl FnMut(usize) -> (&'static str, Value),
) -> Counted {
    let prepared: Vec<(&str, Vec<u8>)> = (0..ops)
        .map(|at| {
            let (function, value) = args(at);
            (function, value.encode())
        })
        .collect();
    let mut ns = Vec::with_capacity(ops);
    harness.stub.spent = std::time::Duration::ZERO;
    harness.stub.allocated = 0;
    let before = allocations();
    for (function, bytes) in &prepared {
        let at = Instant::now();
        if let Err(error) = harness.call(function, bytes) {
            fail(function, &error);
        }
        ns.push(at.elapsed().as_nanos() as f64);
    }
    let made = allocations() - before - harness.stub.allocated;
    ns.sort_by(f64::total_cmp);
    Counted {
        stub_ns: harness.stub.spent.as_nanos() as f64 / ops as f64,
        allocations: made as f64 / ops as f64,
        ns,
    }
}

fn report(kind: &str, name: &str, size: usize, counted: &Counted) {
    line(&[
        ("kind", quote(kind)),
        ("name", quote(name)),
        ("size", size.to_string()),
        ("p50", format!("{:.1}", percentile(&counted.ns, 0.5))),
        ("p95", format!("{:.1}", percentile(&counted.ns, 0.95))),
        ("stub", format!("{:.1}", counted.stub_ns)),
        ("allocations", format!("{:.2}", counted.allocations)),
    ]);
}

fn micro(harness: &mut Harness) {
    let each = |harness: &mut Harness,
                name: &str,
                size: usize,
                ops: usize,
                function: &'static str,
                args: Value| {
        measure(harness, ops / 10 + 5, |_| (function, args.clone()));
        let counted = measure(harness, ops, |_| (function, args.clone()));
        report("micro", name, size, &counted);
    };
    each(harness, "empty", 0, 3000, "micro:empty", object(&[]));
    for size in [0usize, 100, 4096, 114_688] {
        let id = harness.stub.insert("micro", object(&[("v", object(&[]))]));
        harness.op(
            "micro:write",
            &object(&[("id", text(&id)), ("size", number(size as f64))]),
        );
        let ops = if size > 10_000 { 300 } else { 3000 };
        each(
            harness,
            "read",
            size,
            ops,
            "micro:read",
            object(&[("id", text(&id))]),
        );
        each(
            harness,
            "write",
            size,
            ops,
            "micro:write",
            object(&[("id", text(&id)), ("size", number(size as f64))]),
        );
    }
    for awaits in [0, 1, 4, 16] {
        each(
            harness,
            "awaits",
            awaits,
            3000,
            "micro:awaits",
            object(&[("n", number(awaits as f64))]),
        );
    }
    let id = harness.stub.insert("micro", object(&[("v", number(1.0))]));
    for reads in [1, 4, 16] {
        each(
            harness,
            "reads",
            reads,
            3000,
            "micro:reads",
            object(&[("id", text(&id)), ("n", number(reads as f64))]),
        );
    }
}

fn workloads(harness: &mut Harness, sizes: [usize; 3]) {
    let [keystrokes, items, pages] = sizes;
    let letters = b"abcdefghijklmnopqrstuvwxyz";
    let note = Value::decode(&harness.op("notes:create", &object(&[])))
        .ok()
        .and_then(|value| match value {
            Value::String(id) => Some(id),
            _ => None,
        })
        .unwrap_or_else(|| fail("notes:create", "no id"));
    let counted = measure(harness, keystrokes, |at| {
        let letter = char::from(letters[at % 26]).to_string();
        (
            "notes:type",
            object(&[("id", text(&note)), ("text", text(&letter))]),
        )
    });
    report("workload", "text", keystrokes, &counted);
    let typed: String = (0..keystrokes)
        .map(|at| char::from(letters[at % 26]))
        .collect();
    let text_ok = matches!(
        harness.stub.row(&note),
        Some(Value::Object(row)) if matches!(row.get("body"), Some(Value::Object(body)) if body.get("text") == Some(&Value::String(typed)))
    );
    line(&memory_fields("after-text"));

    let list = Value::decode(&harness.op("notes:create", &object(&[])))
        .ok()
        .and_then(|value| match value {
            Value::String(id) => Some(id),
            _ => None,
        })
        .unwrap_or_else(|| fail("notes:create", "no id"));
    let counted = measure(harness, items, |n| {
        (
            "notes:append",
            object(&[("id", text(&list)), ("n", number(n as f64))]),
        )
    });
    report("workload", "items", items, &counted);
    line(&memory_fields("after-items"));

    for n in 0..50 {
        harness.op("notes:seed", &card(n));
    }
    let counted = measure(harness, pages, |_| {
        ("notes:page", object(&[("limit", number(50.0))]))
    });
    report("workload", "page", pages, &counted);
    let page = harness.op("notes:page", &object(&[("limit", number(50.0))]));
    line(&[
        ("kind", quote("checks")),
        ("text", text_ok.to_string()),
        (
            "page",
            (Value::decode(&page).ok() == Some(expected_page())).to_string(),
        ),
        ("heap", harness.engine.memory().bytes.to_string()),
    ]);
    line(&memory_fields("steady"));
}

fn bench(path: &Path, sizes: [usize; 3]) {
    let (mut harness, _, _) = Harness::open(path);
    line(&memory_fields("open"));
    micro(&mut harness);
    workloads(&mut harness, sizes);
}

/// Every coverage row's answer under QuickJS-ng, as `probes/node.mjs` prints V8's.
fn coverage(path: &Path) {
    let (mut harness, _, _) = Harness::open(path);
    let Ok(Value::Array(rows)) = Value::decode(&harness.op("meta:rows", &object(&[]))) else {
        fail("meta:rows", "no rows");
    };
    let clock = object(&[
        ("wall", number(harness.now.wall_ms)),
        ("mono", number(harness.now.mono_ms)),
    ]);
    for row in rows {
        let Value::Object(row) = row else { continue };
        let field = |name: &str| match row.get(name) {
            Some(Value::String(value)) => value.clone(),
            _ => String::new(),
        };
        let name = field("name");
        let function = format!("probe:{name}");
        let mut args = clock.clone();
        if name.starts_with("Math.random") {
            let first = harness.call(&function, &args.encode());
            if let (Ok(bytes), Value::Object(fields)) = (first, &mut args) {
                if let Ok(Value::String(draws)) = Value::decode(&bytes) {
                    fields.insert("draws", Value::String(unquote(&draws)));
                }
            }
        }
        let answer = match harness.call(&function, &args.encode()) {
            Ok(bytes) => match Value::decode(&bytes) {
                Ok(Value::String(answer)) => answer,
                other => format!("{other:?}"),
            },
            Err(thrown) => thrown,
        };
        line(&[
            ("group", quote(&field("group"))),
            ("name", quote(&name)),
            ("expect", quote(&field("expect"))),
            ("plan", quote(&field("plan"))),
            ("answer", quote(&answer)),
        ]);
    }
}

/// The JSON string literal `answer` wraps, unwrapped: a draw list carries no escapes.
fn unquote(answer: &str) -> String {
    answer
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(answer)
        .to_owned()
}

/// One handler run `count` times with `{ id, n }`, `id` a stored row: the profile of one op.
fn repeat(path: &Path, function: &str, count: usize, n: f64) {
    let (mut harness, _, _) = Harness::open(path);
    let id = harness.stub.insert("micro", object(&[("v", number(1.0))]));
    let args = object(&[("id", text(&id)), ("n", number(n))]).encode();
    let at = Instant::now();
    for _ in 0..count {
        if let Err(error) = harness.call(function, &args) {
            fail(function, &error);
        }
    }
    line(&[
        ("kind", quote("repeat")),
        ("function", quote(function)),
        (
            "ns",
            format!("{:.1}", at.elapsed().as_nanos() as f64 / count as f64),
        ),
    ]);
}

fn main() {
    let main_at = monotonic();
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map_or("", String::as_str);
    let path = Path::new(args.get(2).map_or("", String::as_str));
    let n = |at: usize, default: usize| {
        args.get(at)
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    };
    match mode {
        "cold" => cold(path, main_at),
        "launch" => launch(&args),
        "bench" => bench(path, [n(3, 2000), n(4, 4096), n(5, 200)]),
        "coverage" => coverage(path),
        "repeat" => repeat(
            path,
            args.get(3).map_or("micro:empty", String::as_str),
            n(4, 10_000),
            n(5, 0) as f64,
        ),
        _ => {
            eprintln!("usage: probe <cold|launch|bench|coverage> <pack> ...");
            std::process::exit(64);
        }
    }
}
