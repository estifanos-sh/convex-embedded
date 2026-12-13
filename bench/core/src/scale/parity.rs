//! `parity <pack> <socket> [dir] [stage]`: every stage, or the one named. The `parity` check's
//! `collect` stage (`packages/embedded/bench/ceiling.ts`) in process, against the bench application's deployment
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
//! collaborative fields, plainly, so the record's log inserts each row's fence
//! (docs/spec/fields/log.yaml, Fence) past the handler's own reads and writes. A fence reads
//! nothing, so the record spends no range past plain Convex's but the log's own: at 1,000 and at
//! 3,000 rows, which plain Convex patches in one mutation, both meters hold its fences back and the
//! record applies.
//!
//! Then the `kept` stage: one row of `borns` patched plainly by 10, 100 and 1,000 records in turn,
//! each applied and every job it scheduled run, keeps one fence (docs/spec/fields/log.yaml, Fence).
//!
//! Then the `hot` stage: the same with the deployment's scheduler held until the last record
//! applied, so the jobs the records scheduled are due at once, as Convex runs them concurrently:
//! the row keeps one fence and no job conflicts with another, each pass reading only the fence its
//! own record's commit superseded (docs/spec/fields/log.yaml, Fence), each retire only the receipts
//! its acknowledgement passed past the one before it (docs/spec/mutations/admission.yaml, Retired).
//!
//! Then the `same` stage: one row of `borns` patched plainly to one tag by 10 and 100 records in
//! turn: the first changes it, and Convex writes none of the rest, so the row's one fence and one
//! pass are the first record's (docs/spec/fields/log.yaml, Fence).
//!
//! Then the `twice` stage: the application's own mutation calling `ceilings:fences` twice, two
//! hosted runs each with a call of the log, run by 10 and 100 transactions in turn with the
//! deployment's scheduler held: each transaction fences the row once and starts one pass, and no
//! pass conflicts with another (docs/spec/fields/log.yaml, Fence).
//!
//! Then the `straddle` stage: a writer's call files 10, then 1,000 receipts in one document while
//! its acknowledgement stands halfway through it, a flip halves the document around its last
//! record, and the device acknowledges every record: the retire its settle schedules leaves no
//! receipt, each part of the halving filed under the document's own last counter, and a resend
//! past the acknowledgement finds its own receipt in every part (docs/spec/mutations/admission.yaml,
//! Retired, Resend).
//!
//! Then the `ends` stage: `ceilings:ends`, whose last call is a `rev.create` taking its checkpoint
//! from the join, pushed at the ceiling the device's dry runs find, applies.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The rows one `ceilings:fill` call inserts, as the check seeds them.
const BATCH: u32 = 1_000;
/// The `patches` stage at `m`: the rows plain Convex patches, and what the replicated op must.
const PATCHES: (u32, u32) = (4_000, 4_000 - 32);
/// The `fences` stage: the rows of a table with collaborative fields one record patches plainly.
const FENCES: [u32; 2] = [1_000, 3_000];
/// The `kept` stage: how many records in turn patch one row of `borns` plainly.
const KEPT: [u32; 3] = [10, 100, 1_000];
/// The `same` and `twice` stages: how many records or transactions in turn write one row.
const TURNS: [u32; 2] = [10, 100];
/// The `straddle` stage: the receipts one call files in one document.
const STRADDLE: [u32; 2] = [10, 1_000];

/// How a `kept`-shaped stage writes its row: each record a new tag (`Kept`), the same with the
/// scheduler held (`Hot`), each record one tag (`Same`), or each transaction two hosted runs
/// (`Twice`), its scheduler held.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Kept,
    Hot,
    Same,
    Twice,
}

impl Turn {
    fn name(self) -> &'static str {
        match self {
            Self::Kept => "kept",
            Self::Hot => "hot",
            Self::Same => "same",
            Self::Twice => "twice",
        }
    }

    fn held(self) -> bool {
        matches!(self, Self::Hot | Self::Twice)
    }
    /// One record's write of the stage's row, or one transaction's (`Twice`): whether it applied.
    fn write(
        self,
        driven: &mut Driven,
        socket: &mut Socket,
        args: &Value,
        put: &Value,
        run: &str,
    ) -> bool {
        match self {
            Self::Kept | Self::Hot => matches!(
                driven.call(CallKind::Mutation, "ceilings:fences", args),
                Ok(Some(Value::Float64(n))) if (n - 1.0).abs() < f64::EPSILON
            ),
            Self::Same => matches!(
                driven.call(CallKind::Mutation, "borns:put", put),
                Ok(Some(Value::Null))
            ),
            Self::Twice => socket
                .write("raw:twice", &serde_json::json!({ "run": run, "count": 1 }))
                .is_ok(),
        }
    }
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The rows the pushes' answers named by their digest's place, what the hosted watch was handed,
/// and what a call answered offline with the watch held and once unsubscribed (dormant:
/// `docs/spec/sync/pages.yaml, Held, Closed`).
struct Counted {
    placed: usize,
    online: Option<Value>,
    held: Option<Value>,
    dormant: Option<Value>,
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
        let dormant = driven.call(CallKind::Query, "ceilings:all", &args)?;
        Ok(Counted {
            placed,
            online,
            held,
            dormant,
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

/// The `fences` stage at each of `FENCES`: whether every size applied.
fn fences(pack: &str, program: &str, dir: &Path) -> bool {
    let mut pass = true;
    for rows in FENCES {
        match patched(pack, program, dir, &Stage::fences(rows)) {
            Ok(patched) => {
                let held = matches!(&patched.device, Ok(Some(Value::Float64(n))) if (*n - f64::from(rows)).abs() < f64::EPSILON)
                    && patched.pushed
                    && patched.refused.is_none();
                pass &= held;
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": format!("a plain patch of {rows} rows with collaborative fields applies, its log inserting each row's fence"),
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

/// What the `kept` and `hot` stages count: the records applied, the fences the row keeps, the
/// pass steps run and those that conflicted with an earlier job released with them, and the other
/// released jobs that conflicted, by name.
struct Kept {
    applied: u32,
    fences: u64,
    passes: u64,
    conflicted: u64,
    others: BTreeMap<String, u64>,
    /// The retire steps run, the documents they read and wrote, and the receipt documents the
    /// writer's records left.
    retires: u64,
    retired: (u64, u64),
    receipts: u64,
    /// The documents every job the records scheduled read and wrote, all told.
    jobs: (u64, u64),
}

/// The fences row `run` keeps once `records` records in turn patched it plainly, each applied and
/// every job it scheduled run: after its record where not `held`, else all at once after the last.
fn kept(pack: &str, program: &str, dir: &Path, records: u32, turn: Turn) -> Result<Kept, String> {
    let held = turn.held();
    let run = format!("{}-{records}", turn.name());
    let mut driven = Driven::opened(pack, &dir.join(&run), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Kept, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "ceilings:bare",
                &object(&[
                    ("run", Value::String(run.clone())),
                    ("rows", Value::Float64(1.0)),
                ]),
            ),
        }])?;
        socket.answer(&mut driven)?;
        let args = object(&[
            ("run", Value::String(run.clone())),
            ("count", Value::Float64(1.0)),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "ceilings:fenced", &args),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let before_ran = socket.ran()?;
        let passes = before_ran.get("steps:pass").copied().unwrap_or(0);
        let retires = before_ran.get("steps:retire").copied().unwrap_or(0);
        let before = socket.conflicted()?;
        let (_, read, written) = socket.jobs()?;
        let (retire_read, retire_written) = socket.spent("steps:retire")?;
        if held {
            socket.hold()?;
        }
        let row = match driven.call(CallKind::Query, "ceilings:fenced", &args)? {
            Some(Value::Array(rows)) => rows.first().and_then(|row| row.get("_id")).cloned(),
            _ => None,
        }
        .ok_or("parity: the run's row unread")?;
        let put = object(&[
            ("id", row),
            ("field", Value::String("tag".to_owned())),
            ("value", Value::String("same".to_owned())),
        ]);
        let mut applied = 0;
        for _ in 0..records {
            let wrote = turn.write(&mut driven, &mut socket, &args, &put, &run);
            if wrote {
                applied += 1;
            }
            socket.answer(&mut driven)?;
        }
        if held {
            socket.release(&mut driven)?;
        }
        let mut others = socket.conflicted()?;
        for (name, runs) in &before {
            if let Some(after) = others.get_mut(name) {
                *after = after.saturating_sub(*runs);
            }
        }
        others.retain(|_, runs| *runs > 0);
        let (_, reads, writes) = socket.jobs()?;
        let (retire_reads, retire_writes) = socket.spent("steps:retire")?;
        let ran = socket.ran()?;
        Ok(Kept {
            applied,
            fences: socket.documents("fieldFences")?,
            passes: ran
                .get("steps:pass")
                .copied()
                .unwrap_or(0)
                .saturating_sub(passes),
            retires: ran
                .get("steps:retire")
                .copied()
                .unwrap_or(0)
                .saturating_sub(retires),
            retired: (
                retire_reads.saturating_sub(retire_read),
                retire_writes.saturating_sub(retire_written),
            ),
            receipts: socket.documents("receipts")?,
            conflicted: others.remove("steps:pass").unwrap_or(0),
            others,
            jobs: (reads.saturating_sub(read), writes.saturating_sub(written)),
        })
    })();
    socket.close();
    ran
}

/// What the `straddle` stage at `records` receipts came to: the receipt documents after the call,
/// after the flip and after the retire, the counters past the acknowledgement a resend found its
/// own receipt for, and the retire steps and the documents they read and wrote.
struct Straddled {
    filed: u64,
    halved: u64,
    found: u64,
    left: u64,
    retires: u64,
    retired: (u64, u64),
}

fn straddled(program: &str, records: u32) -> Result<Straddled, String> {
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Straddled, String> {
        let writer = format!("straddle-{records}");
        let acked = records / 2;
        socket.write(
            "straddle:file",
            &serde_json::json!({ "writer": writer, "records": records, "acked": acked }),
        )?;
        let filed = socket.documents("receipts")?;
        socket.write(
            "straddle:flip",
            &serde_json::json!({ "writer": writer, "counter": records - 1 }),
        )?;
        let halved = socket.documents("receipts")?;
        let found = socket
            .write(
                "straddle:found",
                &serde_json::json!({ "writer": writer, "records": records, "acked": acked }),
            )?
            .as_u64()
            .ok_or("parity straddle: found answered no count")?;
        socket.write(
            "straddle:ack",
            &serde_json::json!({ "writer": writer, "acked": records - 1 }),
        )?;
        Ok(Straddled {
            filed,
            halved,
            found,
            left: socket.documents("receipts")?,
            retires: socket.ran()?.get("steps:retire").copied().unwrap_or(0),
            retired: socket.spent("steps:retire")?,
        })
    })();
    socket.close();
    ran
}

/// The `straddle` stage's gate at each of its sizes: no receipt left once the retire ran, and every
/// counter past the acknowledgement found.
fn straddles(program: &str) -> bool {
    let mut pass = true;
    for records in STRADDLE {
        match straddled(program, records) {
            Ok(straddled) => {
                let whole =
                    straddled.left == 0 && straddled.found == u64::from(records - 1 - records / 2);
                pass &= whole;
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": format!(
                            "a flip halving a document of {records} receipts its acknowledgement straddles leaves none once the device acknowledges them all (docs/spec/mutations/admission.yaml, Retired)"
                        ),
                        "filed": straddled.filed,
                        "halved": straddled.halved,
                        "found": straddled.found,
                        "left": straddled.left,
                        "retires": straddled.retires,
                        "retired": { "read": straddled.retired.0, "written": straddled.retired.1 },
                        "pass": whole,
                    })
                );
            }
            Err(error) => {
                pass = false;
                eprintln!("parity straddle {records}: {error}");
            }
        }
    }
    pass
}

/// What a run of `ceilings:ends` of `reads` reads came to: `fits`, `limit`, or the failure.
fn ended(
    driven: &mut Driven,
    socket: &mut Socket,
    run: &str,
    reads: u32,
    dry: bool,
) -> Result<String, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            "ceilings:ends",
            &object(&[
                ("run", Value::String(run.to_owned())),
                ("reads", Value::Float64(f64::from(reads))),
                ("dry", Value::Boolean(dry)),
            ]),
        ),
    }])?;
    socket.answer(driven)?;
    Ok(match driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => "fits".to_owned(),
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
            let text = failure.message;
            if text.contains(&format!("fits {reads} ")) {
                "fits".to_owned()
            } else if text.contains("Too many") || text.contains("limitExceeded") {
                "limit".to_owned()
            } else {
                text.chars().take(200).collect()
            }
        }
        _ => "unsettled".to_owned(),
    })
}

/// The `ends` stage: the device's ceiling of `ceilings:ends`, whose last call is a `rev.create`
/// taking its checkpoint from the join, found by its dry runs while a watch holds the row, and
/// what the record pushed at it came to: its run past the dry run's end plainly patches the row,
/// so the fence its log inserts is the one term the dry runs leave out.
fn ends(pack: &str, program: &str, dir: &Path) -> Result<(u32, String, Option<String>), String> {
    let run = "ends".to_owned();
    let mut driven = Driven::opened(pack, &dir.join(&run), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<(u32, String, Option<String>), String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "nests:seed",
                &object(&[
                    ("run", Value::String(run.clone())),
                    ("from", Value::Float64(0.0)),
                    ("count", Value::Float64(1.0)),
                    ("body", Value::String("a".to_owned())),
                ]),
            ),
        }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(
                CallKind::Query,
                "nests:list",
                &object(&[("run", Value::String(run.clone()))]),
            ),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let (mut fewest, mut most) = (0, 4_096);
        while most - fewest > 1 {
            let middle = u32::midpoint(fewest, most);
            match ended(&mut driven, &mut socket, &run, middle, true)?.as_str() {
                "fits" => fewest = middle,
                "limit" => most = middle,
                other => return Err(format!("a dry run of {middle} reads answered {other}")),
            }
        }
        socket.heard = Some(Vec::new());
        let device = ended(&mut driven, &mut socket, &run, fewest, false)?;
        let refused = socket
            .heard
            .take()
            .unwrap_or_default()
            .iter()
            .filter_map(|frame| serde_json::from_str::<serde_json::Value>(frame).ok())
            .find(|frame| frame["type"] == "MutationResponse")
            .map(|frame| frame.to_string())
            .and_then(|text| {
                text.find("Too many")
                    .or_else(|| text.find("rejected"))
                    .or_else(|| text.find("Server Error"))
                    .map(|at| text[at..].chars().take(120).collect())
            });
        Ok((fewest, device, refused))
    })();
    socket.close();
    ran
}

/// The `ends` stage's gate: the record run at its dry runs' ceiling applies, on the device and in
/// the deployment.
fn ending(pack: &str, program: &str, dir: &Path) -> bool {
    match ends(pack, program, dir) {
        Ok((ceiling, device, refused)) => {
            let held = device == "fits" && refused.is_none();
            println!(
                "gate {}",
                serde_json::json!({
                    "gate": "ceilings:ends run at its dry runs' ceiling applies: a last call taking its checkpoint from the join, then a plain patch whose fence costs no range",
                    "ceiling": ceiling,
                    "device": device,
                    "refused": refused,
                    "pass": held,
                })
            );
            held
        }
        Err(error) => {
            eprintln!("parity ends: {error}");
            false
        }
    }
}

/// A `kept`-shaped stage at each of its sizes: whether the row kept one fence however many records
/// wrote it, each that changed it (all but `Same`'s first) or each transaction (`Twice`) passing
/// once, and, with their jobs due at once, no job conflicted with another.
fn keeps(pack: &str, program: &str, dir: &Path, turn: Turn) -> bool {
    let mut pass = true;
    let sizes: &[u32] = if matches!(turn, Turn::Same | Turn::Twice) {
        &TURNS
    } else {
        &KEPT
    };
    for &records in sizes {
        match kept(pack, program, dir, records, turn) {
            Ok(kept) => {
                let passes = match turn {
                    Turn::Same => kept.passes == 1,
                    Turn::Twice => kept.passes == u64::from(records),
                    Turn::Kept | Turn::Hot => true,
                };
                let whole = kept.applied == records
                    && kept.fences == 1
                    && passes
                    && kept.conflicted == 0
                    && kept.others.is_empty();
                pass &= whole;
                let gate = match turn {
                    Turn::Kept => {
                        format!("a row {records} records patch plainly in turn keeps one fence")
                    }
                    Turn::Hot => format!(
                        "a row {records} records patch plainly in turn keeps one fence, their jobs due at once conflicting with none"
                    ),
                    Turn::Same => format!(
                        "a row {records} records patch plainly to one tag in turn is fenced and passed by the first alone"
                    ),
                    Turn::Twice => format!(
                        "a row {records} transactions each fence in two hosted runs keeps one fence, each transaction passing once, conflicting with none"
                    ),
                };
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": format!("{gate} (docs/spec/fields/log.yaml, Fence)"),
                        "applied": kept.applied,
                        "fences": kept.fences,
                        "passes": kept.passes,
                        "conflicted": kept.conflicted,
                        "others": kept.others,
                        "retires": kept.retires,
                        "retired": { "read": kept.retired.0, "written": kept.retired.1 },
                        "receipts": kept.receipts,
                        "jobs": { "read": kept.jobs.0, "written": kept.jobs.1 },
                        "pass": whole,
                    })
                );
            }
            Err(error) => {
                pass = false;
                eprintln!("parity {} {records}: {error}", turn.name());
            }
        }
    }
    pass
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!(
            "usage: bench-core scale parity <pack> <socket.mjs> [dir] [collect|patches|fences|kept|hot|same|twice|straddle|ends]"
        );
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/parity"),
        std::path::PathBuf::from,
    );
    let only = args.get(3).map(String::as_str);
    let wants = |stage: &str| only.is_none_or(|only| only == stage);
    let mut pass = true;
    for rows in [3_000, 30_000].into_iter().filter(|_| wants("collect")) {
        match counted(pack, program, &dir, rows) {
            Ok(counted) => {
                let whole = Some(Value::Float64(f64::from(rows)));
                let kept = counted.placed == rows as usize
                    && counted.online == whole
                    && counted.held == whole
                    && counted.dormant == whole;
                pass &= kept;
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": format!(
                            "a collect of {rows} rows the device wrote, each answered by its digest's place, whole online, offline while held, and once unsubscribed dormant (docs/spec/sync/pages.yaml, Held, Closed)"
                        ),
                        "placed": counted.placed,
                        "online": counted.online.map(|value| format!("{value:?}")),
                        "held": counted.held.map(|value| format!("{value:?}")),
                        "dormant": counted.dormant.map(|value| format!("{value:?}")),
                        "pass": kept,
                    })
                );
            }
            Err(error) => {
                pass = false;
                eprintln!("parity: {error}");
            }
        }
    }
    match (wants("patches"))
        .then(|| patched(pack, program, &dir, &Stage::patches()))
        .transpose()
    {
        Ok(None) => {}
        Ok(Some(patched)) => {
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
    if wants("fences") {
        pass &= fences(pack, program, &dir);
    }
    for turn in [Turn::Kept, Turn::Hot, Turn::Same, Turn::Twice] {
        if wants(turn.name()) {
            pass &= keeps(pack, program, &dir, turn);
        }
    }
    if wants("straddle") {
        pass &= straddles(program);
    }
    if wants("ends") {
        pass &= ending(pack, program, &dir);
    }
    std::fs::remove_dir_all(&dir).ok();
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
