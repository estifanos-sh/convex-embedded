//! `refused <pack> <socket> [dir]`: the live `refused` check's `refusal` and `idle` stages
//! (`packages/embedded/bench/refused.ts`) in process, over the bench application's deployment
//! behind one sync socket (`heavy.rs`), its page answers broken as the check's tamper breaks them
//! (`rows`: the first changed row carried twice, which the store refuses). The device watches
//! `watch:window` over `ROWS` rows (the check's `refused:rows`, one indexed range of a run); armed, another client rewrites a row, so the store refuses the
//! page (docs/spec/queries/watches.yaml, `StoreRefused`); then the device writes `n` rows of its
//! own outside the page's reads, each pushed and answered. Gated at `n` and `10n` writes: the
//! refusal costs one whole read and reaches the watch, and the writes read the page no more
//! (Principle 3: nothing the page answers changed). Each read that goes out is printed with the
//! write it followed and the request it carried. Two orders: `answered`, each push's response
//! before its commit's transition, and `early`, the transition first, as Convex's sync worker may
//! send them (`Socket::early`).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "refused";
const ROWS: u32 = 20;
const WRITES: u32 = 20;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The page reads (`open` and `rerun`) the core sent so far, handed to the deployment.
fn reads(socket: &Socket) -> u64 {
    ["pull open", "pull rerun"]
        .iter()
        .map(|kind| socket.sent.get(*kind).copied().unwrap_or(0))
        .sum()
}

/// The page reads among `heard`, each as its request names it.
fn asked(heard: &[String]) -> Vec<String> {
    heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| frame["type"] == "ModifyQuerySet")
        .flat_map(|frame| {
            frame["modifications"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|change| {
            change["type"] == "Add"
                && matches!(
                    change["args"][0]["request"]["kind"].as_str(),
                    Some("open" | "rerun")
                )
        })
        .map(|change| {
            let mut request = change["args"][0]["request"].clone();
            if let Some(fields) = request.as_object_mut() {
                fields.remove("known");
            }
            request.to_string()
        })
        .collect()
}

struct Refused {
    /// Page reads from the tampered change to the refusal.
    to_refusal: u64,
    /// Refusals the watch was handed.
    refusals: u64,
    /// Page reads the device's own writes outside the page made.
    idle: u64,
    /// Each of those: the write it followed and its request.
    which: Vec<(u32, String)>,
    /// The runs of the device's subscriptions the writes invalidated, by kind.
    invalidated: BTreeMap<String, u64>,
    tampered: u64,
}

impl Refused {
    fn line(&self, writes: u32, early: bool) -> serde_json::Value {
        serde_json::json!({
            "order": if early { "early" } else { "answered" },
            "rows": ROWS,
            "writes": writes,
            "readsToRefusal": self.to_refusal,
            "refusals": self.refusals,
            "readsWhileIdle": self.idle,
            "reads": self
                .which
                .iter()
                .map(|(write, request)| serde_json::json!({ "after": write, "request": request }))
                .collect::<Vec<_>>(),
            "invalidated": self.invalidated,
            "tampered": self.tampered,
        })
    }
}

/// The refusals among the watch's publications so far.
fn refusals(driven: &mut Driven) -> u64 {
    driven
        .published
        .replace(Vec::new())
        .into_iter()
        .flatten()
        .filter(|publication| {
            publication.subscribers.contains(&1)
                && matches!(
                    publication.answer,
                    Some(CoreAnswer::Threw { .. } | CoreAnswer::Failed { .. })
                )
        })
        .count() as u64
}

fn refused(
    pack: &str,
    program: &str,
    dir: &Path,
    writes: u32,
    early: bool,
) -> Result<Refused, String> {
    let mut driven = Driven::opened(pack, &dir.join(format!("{writes}-{early}")), true, &|_| {
        Ok(())
    })?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Refused, String> {
        socket.answer(&mut driven)?;
        socket.early = early;
        let run = format!("{RUN}:{writes}:{early}");
        socket.write(
            "watch:seed",
            &serde_json::json!({ "run": run, "count": ROWS, "bytes": 8 }),
        )?;
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(
                CallKind::Query,
                "watch:window",
                &object(&[
                    ("run", Value::String(run.clone())),
                    ("lo", Value::Float64(0.0)),
                    ("hi", Value::Float64(f64::from(ROWS))),
                ]),
            ),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let shown = match driven.shown(1).map(Value::decode) {
            Some(Ok(Value::Array(rows))) => rows.len(),
            _ => 0,
        };
        if u32::try_from(shown).ok() != Some(ROWS) {
            return Err(format!("the watch shows {shown} of {ROWS} rows"));
        }

        driven.published = Some(Vec::new());
        socket.breaks = true;
        let before = reads(&socket);
        socket.write(
            "watch:bump",
            &serde_json::json!({ "run": run, "n": 0, "body": "tampered" }),
        )?;
        socket.moved(&mut driven)?;
        socket.answer(&mut driven)?;
        let to_refusal = reads(&socket) - before;
        let refused = refusals(&mut driven);

        let side = format!("{run}:side");
        let before = reads(&socket);
        let runs = socket.invalidated()?;
        let mut which = Vec::new();
        for n in 0..writes {
            socket.heard = Some(Vec::new());
            driven.call(
                CallKind::Mutation,
                "watch:seed",
                &object(&[
                    ("run", Value::String(side.clone())),
                    ("count", Value::Float64(1.0)),
                    ("bytes", Value::Float64(8.0)),
                    ("from", Value::Float64(f64::from(n))),
                ]),
            )?;
            socket.answer(&mut driven)?;
            let heard = socket.heard.take().unwrap_or_default();
            which.extend(asked(&heard).into_iter().map(|request| (n, request)));
        }
        let mut invalidated = BTreeMap::new();
        for (kind, ran) in socket.invalidated()? {
            let ran = ran - runs.get(&kind).copied().unwrap_or(0);
            if ran > 0 {
                invalidated.insert(kind, ran);
            }
        }
        Ok(Refused {
            to_refusal,
            invalidated,
            refusals: refused + refusals(&mut driven),
            idle: reads(&socket) - before,
            which,
            tampered: socket.tampered,
        })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale refused <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/refused"),
        std::path::PathBuf::from,
    );
    let measured = (|| -> Result<bool, String> {
        let n = u64::from(WRITES);
        let mut pass = true;
        for early in [false, true] {
            let small = refused(pack, program, &dir, WRITES, early)?;
            let large = refused(pack, program, &dir, 10 * WRITES, early)?;
            println!("refused {}", small.line(WRITES, early));
            println!("refused {}", large.line(10 * WRITES, early));
            let order = if early { "early" } else { "answered" };
            pass &= bench_trace::one(
                "core",
                &format!("refused read {order}"),
                "page reads from a tampered change to its refusal",
                n,
                small.to_refusal,
                large.to_refusal,
            );
            pass &= bench_trace::one(
                "core",
                &format!("refused reported {order}"),
                "refusals the watch was handed",
                n,
                small.refusals,
                large.refusals,
            );
            pass &= bench_trace::none(
                "core",
                &format!("refused idle {order}"),
                "page reads the device's own writes outside a refused page make",
                n,
                small.idle,
                large.idle,
            );
        }
        Ok(pass)
    })();
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("refused: {error}");
            ExitCode::FAILURE
        }
    }
}
