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

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The rows one `ceilings:fill` call inserts, as the check seeds them.
const BATCH: u32 = 1_000;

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
    std::fs::remove_dir_all(&dir).ok();
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
