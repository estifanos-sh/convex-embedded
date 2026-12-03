//! `parity <pack> <socket> [dir]`: the `parity` check's `collect` stage
//! (`packages/embedded/bench/ceiling.ts`) in process, against the bench application's deployment
//! behind one sync socket (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). The device
//! inserts a run's rows (`ceilings:fill`, 1,000 a call), each push applied, watches `ceilings:all`
//! hosted until the deployment's count lands and goes offline. Each push's answer names every row
//! by its digest's place, the device's print and the deployment's agreeing
//! (docs/spec/sync/push.yaml, Answered). The count returns no row, so each is
//! a withheld member and the device's own copies leave once applied (docs/spec/sync/pages.yaml,
//! Applied): while the watch is held, a call of the query offline answers its held result whole
//! (docs/spec/queries/watches.yaml, Unreturned); once the app drops it, a run reads the store,
//! which holds none of the rows (docs/spec/queries/watches.yaml, Shown), at 3,000 and 30,000 rows.
//!
//! Then the `patches` stage at `m`: plain Convex patches 4,000 rows in one mutation, an index range
//! each, so `ceilings:patch` of 4,000 less the check's 32 (`PARITY_EPSILON`) must apply on the
//! device, which holds the rows by a hosted watch of `ceilings:rows` and patches every one of them,
//! and on the deployment, each holding back past the handler only what the record's log spends:
//! the component's load once and its settle, the second load only where the record renders
//! (docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/fields/log.yaml, Deferred).
//!
//! Then the `fences` stage: `ceilings:fences` patches every row of a run of `borns`, a table with
//! collaborative fields, plainly, so the record's log bumps each row's fence
//! (docs/spec/fields/log.yaml, Fence) past the handler's own reads and writes. At 1,000 rows both
//! meters hold it back and the record applies; at 3,000 the device refuses it `limitExceeded` and
//! pushes nothing, where a meter that left the bumps out passed it to a log that crosses Convex's
//! index ranges past its handler, uncatchably.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The rows one `ceilings:fill` call inserts, as the check seeds them.
const BATCH: u32 = 1_000;
/// The `patches` stage at `m`: the rows plain Convex patches, and what the replicated op must.
const PATCHES: (u32, u32) = (4_000, 4_000 - 32);
/// The `fences` stage: the rows of a table with collaborative fields one record patches plainly,
/// and whether its log's bump of their fences fits the transaction with them.
const FENCES: [(u32, bool); 2] = [(1_000, true), (3_000, false)];

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The rows the pushes' answers named by their digest's place, what the hosted watch was handed,
/// and what a call answered offline with the watch held and once it was dropped.
struct Counted {
    placed: usize,
    online: Option<Value>,
    held: Option<Value>,
    dropped: Option<Value>,
}

/// The rows an answer names by their digests' places: each its `same` runs take, and each it
/// carries by its place with collaborative values (docs/spec/sync/push.yaml, Answered).
fn placed(value: &serde_json::Value) -> usize {
    match value {
        serde_json::Value::Object(fields) => fields
            .iter()
            .map(|(key, field)| match (key.as_str(), field) {
                ("same", serde_json::Value::Array(pages)) => pages
                    .iter()
                    .filter_map(serde_json::Value::as_array)
                    .flat_map(|runs| runs.iter().skip(1).step_by(2))
                    .filter_map(serde_json::Value::as_u64)
                    .map(|take| usize::try_from(take).unwrap_or(usize::MAX))
                    .sum(),
                ("at", serde_json::Value::Number(_)) => 1,
                _ => placed(field),
            })
            .sum(),
        serde_json::Value::Array(items) => items.iter().map(placed).sum(),
        _ => 0,
    }
}

fn counted(pack: &str, program: &str, dir: &Path, rows: u32) -> Result<Counted, String> {
    let run = format!("parity-{rows}");
    let mut driven = Driven::opened(pack, &dir.join(&run), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Counted, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let fill = object(&[
            ("run", Value::String(run.clone())),
            ("rows", Value::Float64(f64::from(BATCH))),
            ("bytes", Value::Float64(0.0)),
            ("last", Value::Float64(0.0)),
            ("dry", Value::Boolean(false)),
        ]);
        socket.heard = Some(Vec::new());
        for _ in 0..rows / BATCH {
            let call = driven.next_call();
            driven.drive(vec![CoreInput::Call {
                call,
                request: request(CallKind::Mutation, "ceilings:fill", &fill),
            }])?;
            socket.answer(&mut driven)?;
        }
        let placed = socket
            .heard
            .take()
            .unwrap_or_default()
            .iter()
            .filter(|frame| frame.contains("\"MutationResponse\""))
            .filter_map(|frame| serde_json::from_str(frame).ok())
            .map(|frame| placed(&frame))
            .sum();
        let args = object(&[("run", Value::String(run.clone()))]);
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "ceilings:all", &args),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let online = driven.shown(1).and_then(|bytes| Value::decode(bytes).ok());
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let held = driven.call(CallKind::Query, "ceilings:all", &args)?;
        driven.drive(vec![CoreInput::Unwatch { watch: 1 }])?;
        socket.answer(&mut driven)?;
        let dropped = driven.call(CallKind::Query, "ceilings:all", &args)?;
        Ok(Counted {
            placed,
            online,
            held,
            dropped,
        })
    })();
    socket.close();
    ran
}

/// The `patches` stage's push: what the device's run answered, the record's outcome as the
/// deployment answered it, and the index ranges its push transaction spent.
struct Patched {
    device: Result<Option<Value>, String>,
    pushed: bool,
    refused: Option<String>,
    ranges: Option<u64>,
}

/// One stage's push of a plain write of `count` rows: the run its rows are filled by, `rows` at a
/// time, the query a hosted watch holds them by, and the mutation that writes them.
struct Stage {
    run: String,
    fill: (&'static str, Value),
    watch: &'static str,
    write: &'static str,
    rows: u32,
    count: u32,
}

impl Stage {
    fn patches() -> Self {
        let (rows, count) = PATCHES;
        let run = format!("patches-{rows}");
        Self {
            fill: (
                "ceilings:fill",
                object(&[
                    ("run", Value::String(run.clone())),
                    ("rows", Value::Float64(f64::from(BATCH))),
                    ("bytes", Value::Float64(0.0)),
                    ("last", Value::Float64(0.0)),
                    ("dry", Value::Boolean(false)),
                ]),
            ),
            run,
            watch: "ceilings:rows",
            write: "ceilings:patch",
            rows,
            count,
        }
    }

    fn fences(rows: u32) -> Self {
        let run = format!("fences-{rows}");
        Self {
            fill: (
                "ceilings:bare",
                object(&[
                    ("run", Value::String(run.clone())),
                    ("rows", Value::Float64(f64::from(BATCH))),
                ]),
            ),
            run,
            watch: "ceilings:fenced",
            write: "ceilings:fences",
            rows,
            count: rows,
        }
    }
}

fn patched(pack: &str, program: &str, dir: &Path, stage: &Stage) -> Result<Patched, String> {
    let mut driven = Driven::opened(pack, &dir.join(&stage.run), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Patched, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let (fill, filled) = &stage.fill;
        for _ in 0..stage.rows / BATCH {
            let call = driven.next_call();
            driven.drive(vec![CoreInput::Call {
                call,
                request: request(CallKind::Mutation, fill, filled),
            }])?;
            socket.answer(&mut driven)?;
        }
        let args = object(&[
            ("run", Value::String(stage.run.clone())),
            ("count", Value::Float64(f64::from(stage.count))),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, stage.watch, &args),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        socket.heard = Some(Vec::new());
        let device = driven.call(CallKind::Mutation, stage.write, &args);
        socket.answer(&mut driven)?;
        let response = socket
            .heard
            .take()
            .unwrap_or_default()
            .iter()
            .filter_map(|frame| serde_json::from_str::<serde_json::Value>(frame).ok())
            .find(|frame| frame["type"] == "MutationResponse");
        let text = response
            .as_ref()
            .map_or_else(String::new, ToString::to_string);
        let refused = text
            .find("Too many")
            .or_else(|| text.find("rejected"))
            .or_else(|| text.find("Server Error"))
            .map(|at| text[at..].chars().take(80).collect());
        Ok(Patched {
            device,
            pushed: response.is_some(),
            refused,
            ranges: response.and_then(|frame| frame["spent"]["ranges"].as_u64()),
        })
    })();
    socket.close();
    ran
}

fn shown(device: &Result<Option<Value>, String>) -> String {
    match device {
        Ok(value) => format!("{value:?}"),
        Err(error) => error.clone(),
    }
}

/// The `fences` stage at each of `FENCES`: whether every size held as it should.
fn fences(pack: &str, program: &str, dir: &Path) -> bool {
    let mut pass = true;
    for (rows, fits) in FENCES {
        match patched(pack, program, dir, &Stage::fences(rows)) {
            Ok(patched) => {
                let held = if fits {
                    matches!(&patched.device, Ok(Some(Value::Float64(n))) if (*n - f64::from(rows)).abs() < f64::EPSILON)
                        && patched.pushed
                        && patched.refused.is_none()
                } else {
                    matches!(&patched.device, Err(text) if text.contains("Too many"))
                        && !patched.pushed
                };
                pass &= held;
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": if fits {
                            format!("a plain patch of {rows} rows with collaborative fields applies, its log bumping each row's fence")
                        } else {
                            format!("a plain patch of {rows} rows with collaborative fields is refused limitExceeded on the device for the fences its log bumps, pushing nothing")
                        },
                        "device": shown(&patched.device),
                        "pushed": patched.pushed,
                        "refused": patched.refused,
                        "ranges": patched.ranges,
                        "pass": held,
                    })
                );
            }
            Err(error) => {
                pass = false;
                eprintln!("parity fences {rows}: {error}");
            }
        }
    }
    pass
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale parity <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/parity"),
        std::path::PathBuf::from,
    );
    let mut pass = true;
    for rows in [3_000, 30_000] {
        match counted(pack, program, &dir, rows) {
            Ok(counted) => {
                let whole = Some(Value::Float64(f64::from(rows)));
                let kept = counted.placed == rows as usize
                    && counted.online == whole
                    && counted.held == whole;
                let released = counted.dropped == Some(Value::Float64(0.0));
                pass &= kept && released;
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": format!(
                            "a collect of {rows} rows the device wrote, each answered by its digest's place, whole online and offline while held, none once dropped"
                        ),
                        "placed": counted.placed,
                        "online": counted.online.map(|value| format!("{value:?}")),
                        "held": counted.held.map(|value| format!("{value:?}")),
                        "dropped": counted.dropped.map(|value| format!("{value:?}")),
                        "pass": kept && released,
                    })
                );
            }
            Err(error) => {
                pass = false;
                eprintln!("parity: {error}");
            }
        }
    }
    match patched(pack, program, &dir, &Stage::patches()) {
        Ok(patched) => {
            let (rows, count) = PATCHES;
            let applied = matches!(&patched.device, Ok(Some(Value::Float64(n))) if (*n - f64::from(count)).abs() < f64::EPSILON)
                && patched.refused.is_none();
            pass &= applied;
            println!(
                "gate {}",
                serde_json::json!({
                    "gate": format!(
                        "a patch of {count} rows applies where plain Convex patches {rows} in one mutation"
                    ),
                    "device": shown(&patched.device),
                    "refused": patched.refused,
                    "ranges": patched.ranges,
                    "pass": applied,
                })
            );
        }
        Err(error) => {
            pass = false;
            eprintln!("parity patches: {error}");
        }
    }
    pass &= fences(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
