//! `interpreted <pack> <socket> [rounds] [dir]`: where one operation's work goes between the
//! application's handler, the runtime's shim, the crossings between QuickJS and Rust and the
//! store, for the AOT spike. Five operations, interleaved round by round over the bench
//! application (`bench/linear/convex`): a point query (`cards:one` over 1,000 cards), a paginated
//! query (`papers:page`, 25 of 200 blocks), a keystroke (`papers:type`), a held field's fold
//! (`notes:whole` over a note typed 300 times) on an offline device, and a push settle (an online
//! keystroke into a held note, `notes:edit`, answered by the deployment in process, `heavy.rs`).
//!
//! Each measured turn runs inside its own `measured_*` function, so callgrind collects one
//! operation alone (`--toggle-collect='*measured_point*'`). With the `tally` feature each line
//! also carries the bytecode instructions QuickJS dispatched by file and the values and bytes the
//! codec carried (`runtime::tally`). Wall time per round is the footnote.

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::answered::held;
use super::device::{Driven, request};
use super::heavy::Socket;

const WARM: u32 = 5;
const CARDS: u32 = 1_000;
const BLOCKS: usize = 200;
const TYPED: u32 = 300;

fn object(entries: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// One call run to idle, its answer required to return.
fn called(driven: &mut Driven, kind: CallKind, name: &str, args: &Value) -> Result<(), String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(kind, name, args),
    }])?;
    match driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => Ok(()),
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
            Err(format!("{name}: {}", failure.message))
        }
        _ => Err(format!("{name} did not settle")),
    }
}

#[inline(never)]
fn measured_point(driven: &mut Driven, args: &Value) -> Result<(), String> {
    called(driven, CallKind::Query, "cards:one", args)
}

#[inline(never)]
fn measured_page(driven: &mut Driven, args: &Value) -> Result<(), String> {
    called(driven, CallKind::Query, "papers:page", args)
}

#[inline(never)]
fn measured_keystroke(driven: &mut Driven, args: &Value) -> Result<(), String> {
    called(driven, CallKind::Mutation, "papers:type", args)
}

#[inline(never)]
fn measured_fold(driven: &mut Driven, args: &Value) -> Result<(), String> {
    called(driven, CallKind::Query, "notes:whole", args)
}

/// The push of the keystroke `typed` queued and the deployment's answer, settled.
#[inline(never)]
fn measured_settle(driven: &mut Driven, socket: &mut Socket) -> Result<(), String> {
    socket.answer(driven).map(|_| ())
}

/// The offline device's rows: the cards, a paper's blocks and a typed note; the ids it reads.
struct Local {
    driven: Driven,
    point: Value,
    page: Value,
    block: String,
    typed: String,
    fold: Value,
}

fn local(pack: &str, dir: &Path) -> Result<Local, String> {
    let mut driven = Driven::open(pack, dir)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    for n in 0..CARDS {
        called(
            &mut driven,
            CallKind::Mutation,
            "cards:seed",
            &object(vec![("n", Value::Float64(f64::from(n)))]),
        )?;
    }
    let paper = driven
        .call(
            CallKind::Mutation,
            "papers:create",
            &object(vec![("run", text("aot"))]),
        )?
        .ok_or("papers:create did not settle")?;
    let texts = (0..BLOCKS)
        .map(|at| text(&format!("block {at} of the paper, a line of prose")))
        .collect();
    let ids = driven
        .call(
            CallKind::Mutation,
            "papers:seed",
            &object(vec![
                ("paper", paper.clone()),
                ("texts", Value::Array(texts)),
            ]),
        )?
        .ok_or("papers:seed did not settle")?;
    let Value::Array(ids) = ids else {
        return Err("papers:seed answered no ids".to_owned());
    };
    let Some(Value::String(block)) = ids.first().cloned() else {
        return Err("papers:seed answered no block".to_owned());
    };
    let note = driven
        .call(CallKind::Mutation, "notes:create", &object(Vec::new()))?
        .ok_or("notes:create did not settle")?;
    for at in 0..TYPED {
        called(
            &mut driven,
            CallKind::Mutation,
            "notes:edit",
            &object(vec![
                ("id", note.clone()),
                ("pos", Value::Float64(f64::from(at))),
                ("remove", Value::Float64(0.0)),
                ("text", text("a")),
            ]),
        )?;
    }
    let mut cursor = Object::new();
    cursor.insert("numItems", Value::Float64(25.0));
    cursor.insert("cursor", Value::Null);
    Ok(Local {
        driven,
        point: object(vec![("n", Value::Float64(f64::from(CARDS / 2)))]),
        page: object(vec![
            ("paper", paper),
            ("paginationOpts", Value::Object(cursor)),
        ]),
        block,
        typed: "block 0 of the paper, a line of prose".to_owned(),
        fold: object(vec![("id", note)]),
    })
}

/// The next keystroke into the paper's first block: one character appended.
fn keystroke(local: &mut Local) -> Value {
    let base = local.typed.clone();
    local.typed.push('z');
    object(vec![
        ("id", text(&local.block)),
        ("text", text(&local.typed)),
        ("base", text(&base)),
    ])
}

fn edit(id: &str) -> Value {
    object(vec![
        ("id", text(id)),
        ("pos", Value::Float64(0.0)),
        ("remove", Value::Float64(0.0)),
        ("text", text("z")),
    ])
}

/// The online device's keystroke into its held note, run and settled locally, its push not yet
/// answered.
fn typed(driven: &mut Driven, id: &str) -> Result<(), String> {
    called(driven, CallKind::Mutation, "notes:edit", &edit(id))
}

#[derive(Default)]
struct Timed {
    rounds: Vec<Duration>,
}

impl Timed {
    fn median_micros(&self) -> f64 {
        let mut sorted = self.rounds.clone();
        sorted.sort();
        sorted
            .get(sorted.len() / 2)
            .map_or(0.0, |median| median.as_secs_f64() * 1e6)
    }

    fn spread(&self) -> (f64, f64) {
        let mut sorted = self.rounds.clone();
        sorted.sort();
        let at = |q: usize| {
            sorted
                .get(sorted.len() * q / 100)
                .map_or(0.0, |d| d.as_secs_f64() * 1e6)
        };
        (at(10), at(90))
    }
}

#[cfg(feature = "tally")]
#[derive(Default)]
struct Tallied {
    ops: std::collections::BTreeMap<String, u64>,
    functions: std::collections::BTreeMap<String, u64>,
    built: u64,
    built_bytes: u64,
    encoded: u64,
    encoded_bytes: u64,
}

#[cfg(feature = "tally")]
impl Tallied {
    fn add(&mut self, tally: runtime::tally::Tally) {
        for (file, count) in tally.ops {
            *self.ops.entry(file).or_default() += count;
        }
        for (function, count) in tally.functions {
            *self.functions.entry(function).or_default() += count;
        }
        self.built += tally.built;
        self.built_bytes += tally.built_bytes;
        self.encoded += tally.encoded;
        self.encoded_bytes += tally.encoded_bytes;
    }

    fn json(&self, rounds: u32) -> serde_json::Value {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a round's counts are far below 2^52"
        )]
        let per = |n: u64| n as f64 / f64::from(rounds);
        serde_json::json!({
            "ops": self.ops.iter().map(|(file, n)| (file.clone(), serde_json::json!(per(*n)))).collect::<serde_json::Map<_, _>>(),
            "functions": self.functions.iter().map(|(function, n)| (function.clone(), serde_json::json!(per(*n)))).collect::<serde_json::Map<_, _>>(),
            "built": per(self.built),
            "built bytes": per(self.built_bytes),
            "encoded": per(self.encoded),
            "encoded bytes": per(self.encoded_bytes),
        })
    }
}

/// One operation's measured rounds.
#[derive(Default)]
struct Measured {
    timed: Timed,
    #[cfg(feature = "tally")]
    tallied: Tallied,
}

impl Measured {
    fn round(&mut self, work: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        #[cfg(feature = "tally")]
        drop(runtime::tally::taken());
        let started = Instant::now();
        work()?;
        self.timed.rounds.push(started.elapsed());
        #[cfg(feature = "tally")]
        self.tallied.add(runtime::tally::taken());
        Ok(())
    }

    fn json(&self, name: &str, rounds: u32) -> serde_json::Value {
        let (p10, p90) = self.timed.spread();
        #[cfg_attr(
            not(feature = "tally"),
            expect(unused_mut, reason = "the tally adds to it")
        )]
        let mut line = serde_json::json!({
            "op": name,
            "rounds": rounds,
            "median µs": self.timed.median_micros(),
            "p10 µs": p10,
            "p90 µs": p90,
        });
        #[cfg(feature = "tally")]
        if let Some(map) = line.as_object_mut() {
            map.insert("tally".to_owned(), self.tallied.json(rounds));
        }
        line
    }
}

fn measured(pack: &str, program: &str, dir: &Path, rounds: u32) -> Result<(), String> {
    let mut local = local(pack, &dir.join("local"))?;
    // `-` names no deployment: the push settle is left out, as on a host that cannot spawn one.
    let mut online = if program == "-" {
        None
    } else {
        let mut driven = Driven::opened(pack, &dir.join("online"), true, &|_| Ok(()))?;
        let mut socket = Socket::open(program)?;
        let note = held(&mut driven, &mut socket)?;
        Some((driven, socket, note))
    };
    let mut all: [(&str, Measured); 5] = Default::default();
    for (slot, name) in all
        .iter_mut()
        .zip(["point", "page", "keystroke", "fold", "settle"])
    {
        slot.0 = name;
    }
    let ran = (|| -> Result<(), String> {
        for round in 0..WARM + rounds {
            let keep = round >= WARM;
            let [point, page, key, fold, settle] = &mut all;
            let run = |m: &mut Measured, work: &mut dyn FnMut() -> Result<(), String>| {
                if keep { m.round(&mut *work) } else { work() }
            };
            let args = local.point.clone();
            run(&mut point.1, &mut || {
                measured_point(&mut local.driven, &args)
            })?;
            let args = local.page.clone();
            run(&mut page.1, &mut || measured_page(&mut local.driven, &args))?;
            let args = keystroke(&mut local);
            run(&mut key.1, &mut || {
                measured_keystroke(&mut local.driven, &args)
            })?;
            let args = local.fold.clone();
            run(&mut fold.1, &mut || measured_fold(&mut local.driven, &args))?;
            if let Some((driven, socket, note)) = online.as_mut() {
                typed(driven, note)?;
                run(&mut settle.1, &mut || measured_settle(driven, socket))?;
            }
        }
        Ok(())
    })();
    if let Some((_, socket, _)) = online.take() {
        socket.close();
    }
    ran?;
    for (name, measured) in &all {
        if !measured.timed.rounds.is_empty() {
            println!("interpreted {}", measured.json(name, rounds));
        }
    }
    Ok(())
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale interpreted <pack> <socket.mjs> [rounds] [dir]");
        return ExitCode::FAILURE;
    };
    let rounds = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(50);
    let dir = args.get(3).map_or_else(
        || std::env::temp_dir().join("device-harness/interpreted"),
        std::path::PathBuf::from,
    );
    std::fs::remove_dir_all(&dir).ok();
    let ran = measured(pack, program, &dir, rounds);
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("interpreted: {error}");
            ExitCode::FAILURE
        }
    }
}
