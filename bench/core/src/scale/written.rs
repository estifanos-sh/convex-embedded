//! `written <pack> <socket> [dir]`: the `ceiling` check's `bytes` and `rows` stages
//! (`packages/embedded/bench/ceiling.ts`) in process, over the bench application's deployment
//! behind one sync socket (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`), whose store
//! fails a write past Convex's documents or bytes written as Convex does (convex-backend
//! `database/src/writes.rs` `Writes::update`). For each shape `ceilings:fill` is searched by dry
//! runs between a write within every limit and one past Convex's documents or bytes written
//! (docs/spec/runtime/limits/transactions.yaml, Predicted): the largest the device runs must be
//! within Convex's limit, the write a page under it, pushed, must be applied by the deployment, and
//! the write a page over it must be refused on the device `limitExceeded`, writing nothing. The
//! largest, run hosted as another client runs it, must be refused by the deployment
//! `EMBEDDED_INADMISSIBLE` `limitExceeded`. Then the `parity` check's `patches` op: a record
//! patching the rows of a run plain Convex patches whole in one transaction, which the
//! deployment's replay must apply. Then a nested call an application hands `transactionLimits`:
//! its start spends inside them, as Convex sets a call's limits before its context runs, so a call
//! handed as many index ranges as its handler reads is refused on the device `limitExceeded`, and
//! one handed room past its start applies.

use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Outcome, TickEvent};
use value::{Limits, Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// One write's size: `rows` rows of `bytes` characters, the last of `last`.
#[derive(Clone, Copy)]
struct Size {
    rows: u32,
    bytes: u32,
    last: u32,
}

impl Size {
    /// The bytes and documents plain Convex's run of the write writes, each row's body string
    /// counted as Convex sizes a document of it, besides what its other fields add.
    fn written(self) -> (u64, u64) {
        let body = |chars: u32| u64::from(chars) + 128;
        let rows = u64::from(self.rows);
        let bytes = rows.saturating_sub(1) * body(self.bytes) + body(self.last);
        (rows, bytes)
    }
}

/// The `parity` check's `patches` op at its `m` (`packages/embedded/bench/ceiling.ts`, `PARITY`):
/// the rows the run holds, the most plain Convex patches in one transaction, and the patches the
/// replicated record makes, that less its epsilon (`PARITY_EPSILON`), the loads a push's calls make
/// past a plain mutation's.
struct Patched {
    rows: u32,
    patched: u32,
}

const PATCHED: Patched = Patched {
    rows: 4_000,
    patched: 3_968,
};

/// A family of writes ordered by one number between `low` and `high`: `high` past one of
/// Convex's write limits, `low` within all of them. Where a write's ids fall among the
/// deployment's pages of 32 moves its cost by one page, which `page` covers.
struct Shape {
    name: &'static str,
    low: u32,
    high: u32,
    page: u32,
    at: fn(u32) -> Size,
}

/// One row past Convex's documents written.
#[expect(
    clippy::cast_possible_truncation,
    reason = "Convex's documents written fit a u32"
)]
const PAST_ROWS: u32 = Limits::DOCUMENTS_WRITTEN as u32 + 1;

/// `bytes` grows the last of seventeen rows of a million characters, past Convex's 16 MiB written
/// within the last; `rows` adds empty rows up to one past Convex's 16,000 documents written.
const SHAPES: [Shape; 2] = [
    Shape {
        name: "bytes",
        low: 0,
        high: 1_000_000,
        page: 4096,
        at: |last| Size {
            rows: 17,
            bytes: 1_000_000,
            last,
        },
    },
    Shape {
        name: "rows",
        low: 1,
        high: PAST_ROWS,
        page: 2,
        at: |rows| Size {
            rows,
            bytes: 0,
            last: 0,
        },
    },
];

fn text(held: &str) -> Value {
    Value::String(held.to_owned())
}

fn number(n: u32) -> Value {
    Value::Float64(f64::from(n))
}

/// What a step met: the run fit, a limit refused it, or anything else, as the check names them.
#[derive(Clone, PartialEq, Eq)]
enum Met {
    Fits,
    Limit,
    Other(String),
}

impl Met {
    fn told(&self) -> String {
        match self {
            Self::Fits => "fits".to_owned(),
            Self::Limit => "limit".to_owned(),
            Self::Other(said) => said.clone(),
        }
    }
}

struct Written {
    driven: Driven,
    socket: Socket,
    runs: u32,
    steps: Vec<serde_json::Value>,
}

impl Written {
    fn tried(&mut self, size: Size, dry: bool) -> Result<Met, String> {
        self.runs += 1;
        let args = Value::Object({
            let mut object = Object::new();
            object.insert("run", text(&format!("written-{}", self.runs)));
            object.insert("rows", number(size.rows));
            object.insert("bytes", number(size.bytes));
            object.insert("last", number(size.last));
            object.insert("dry", Value::Boolean(dry));
            object
        });
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "ceilings:fill", &args),
        }])?;
        self.socket.answer(&mut self.driven)?;
        let met = match self.driven.settled(call) {
            Some(CoreAnswer::Returned { .. }) => Met::Fits,
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                let said = format!(
                    "{} {:?} {:?}",
                    failure.message, failure.refusal, failure.data
                );
                if dry && said.contains("fits") {
                    Met::Fits
                } else if said.contains("Too many") || said.contains("limitExceeded") {
                    Met::Limit
                } else {
                    Met::Other(said.chars().take(200).collect())
                }
            }
            other => return Err(format!("ceilings:fill answered {other:?}")),
        };
        let (documents, bytes) = size.written();
        self.steps.push(serde_json::json!({
            "rows": size.rows,
            "last": size.last,
            "dry": dry,
            "documents": documents,
            "bytes": bytes,
            "met": met.told(),
        }));
        Ok(met)
    }

    /// How the deployment settled the last `ceilings:fill` the device pushed, once replication
    /// went idle.
    fn pushed(&mut self, size: Size) -> Result<String, String> {
        let ran = self.tried(size, false)?;
        if ran != Met::Fits {
            return Ok(format!("device: {}", ran.told()));
        }
        self.settle("ceilings:fill")
    }

    /// The device's run of `name` with `args`, and, where it ran, how the deployment settled its
    /// push once replication went idle.
    fn sent(&mut self, name: &str, args: &Value) -> Result<String, String> {
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, name, args),
        }])?;
        self.socket.answer(&mut self.driven)?;
        match self.driven.settled(call) {
            Some(CoreAnswer::Returned { .. }) => self.settle(name),
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => Ok(format!(
                "device: {} {:?}",
                failure.message.chars().take(160).collect::<String>(),
                failure.refusal
            )),
            other => Err(format!("{name} answered {other:?}")),
        }
    }

    /// How the deployment settled the last push of `name`, once replication went idle.
    fn settle(&mut self, name: &str) -> Result<String, String> {
        self.socket.answer(&mut self.driven)?;
        let heard = self.driven.heard.as_mut().map_or_default(std::mem::take);
        let settled = heard
            .iter()
            .filter_map(|effect| match effect {
                CoreEffect::Tick { tick } => Some(&tick.events),
                _ => None,
            })
            .flatten()
            .filter_map(|event| match event {
                TickEvent::Settlement { settlement } => Some(settlement),
                _ => None,
            })
            .rfind(|settlement| settlement.function_name == name);
        Ok(match settled {
            Some(settlement) if settlement.outcome == Outcome::Applied => "applied".to_owned(),
            Some(settlement) => format!(
                "rejected {} {}",
                settlement.code.as_deref().unwrap_or_default(),
                settlement.refusal.as_deref().unwrap_or_default()
            ),
            None => "unsettled".to_owned(),
        })
    }

    /// The shape's ceiling on the device, the deployment's settling of the write a page under it
    /// and the device's of the write a page over it; the failures each names.
    fn shape(&mut self, shape: &Shape, failures: &mut Vec<String>) -> Result<(), String> {
        let [mut low, mut high] = [shape.low, shape.high];
        if self.tried((shape.at)(low), true)? != Met::Fits {
            failures.push(format!(
                "{}: the device refused the smallest write",
                shape.name
            ));
            return Ok(());
        }
        if self.tried((shape.at)(high), true)? == Met::Fits {
            failures.push(format!(
                "{}: the device ran the largest write, past every limit",
                shape.name
            ));
            low = high;
        }
        while high - low > 1 {
            let middle = u32::midpoint(low, high);
            match self.tried((shape.at)(middle), true)? {
                Met::Fits => low = middle,
                Met::Limit => high = middle,
                Met::Other(said) => {
                    failures.push(format!("{}: a dry run threw {said}", shape.name));
                    break;
                }
            }
        }
        let (documents, bytes) = (shape.at)(low).written();
        let under = self.pushed((shape.at)(low.saturating_sub(shape.page)))?;
        let over = self.tried((shape.at)(low + shape.page), false)?;
        println!(
            "written {}: the device's ceiling {low} ({documents} documents, {bytes} bytes of rows, Convex's limits {} and {}), a page under it pushed {under}, a page over it {}",
            shape.name,
            Limits::DOCUMENTS_WRITTEN,
            Limits::BYTES_WRITTEN,
            over.told(),
        );
        if under != "applied" {
            failures.push(format!(
                "{}: the device ran {}, which the deployment {under}",
                shape.name,
                low.saturating_sub(shape.page)
            ));
        }
        if over != Met::Limit {
            failures.push(format!(
                "{}: past the device's ceiling the device answered {}",
                shape.name,
                over.told()
            ));
        }
        let hosted = self.hosted((shape.at)(shape.high))?;
        println!(
            "written {}: the deployment's hosted run of the largest write {hosted}",
            shape.name
        );
        if hosted != "EMBEDDED_INADMISSIBLE limitExceeded" {
            failures.push(format!(
                "{}: the deployment's hosted run of the largest write {hosted}",
                shape.name
            ));
        }
        Ok(())
    }

    /// The `parity` check's `patches` op at `PATCHED` (`packages/embedded/bench/ceiling.ts`): the
    /// run's rows the device inserted, each pushed and applied, then patched by one record, which the
    /// deployment's replay must apply as plain Convex's run of the same patches applies, reading what
    /// plain reads, each row's interval, besides what its loads and settle spend
    /// (docs/spec/runtime/limits/transactions.yaml, Replay).
    fn patches(&mut self, failures: &mut Vec<String>) -> Result<(), String> {
        let run = "written-patched";
        for from in (0..PATCHED.rows).step_by(1_000) {
            let rows = (PATCHED.rows - from).min(1_000);
            let args = Value::Object({
                let mut object = Object::new();
                object.insert("run", text(run));
                object.insert("rows", number(rows));
                object.insert("bytes", number(0));
                object.insert("last", number(0));
                object.insert("dry", Value::Boolean(false));
                object
            });
            let seeded = self.sent("ceilings:fill", &args)?;
            if seeded != "applied" {
                return Err(format!("patches: seeding {rows} rows {seeded}"));
            }
        }
        let args = Value::Object({
            let mut object = Object::new();
            object.insert("run", text(run));
            object.insert("count", number(PATCHED.patched));
            object
        });
        let patched = self.sent("ceilings:patch", &args)?;
        println!(
            "written patches: {} of {} rows patched by one record, plain Convex's run of {} applying, {patched}",
            PATCHED.patched, PATCHED.rows, PATCHED.rows
        );
        if patched != "applied" {
            failures.push(format!(
                "patches: the device's record of {} patches, which plain Convex applies, {patched}",
                PATCHED.patched
            ));
        }
        Ok(())
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded: `ceilings:narrow`'s nested call
    /// reading `NARROWED` index ranges, handed as many, which its start leaves too few, is refused
    /// on the device `limitExceeded`, writing nothing; handed `NARROWED` past a load and an eighth of
    /// Convex's index ranges, more than the module's start reads, its record applies.
    fn narrowed(&mut self, failures: &mut Vec<String>) -> Result<(), String> {
        const NARROWED: u32 = 10;
        let args = |ranges: u32| {
            Value::Object({
                let mut object = Object::new();
                object.insert("run", text("written-narrowed"));
                object.insert("reads", number(NARROWED));
                object.insert("ranges", number(ranges));
                object
            })
        };
        let tight = self.sent("ceilings:narrow", &args(NARROWED))?;
        let room = NARROWED
            + u32::try_from(Limits::LOAD_INDEX_RANGES + Limits::INDEX_RANGES / 8)
                .map_err(|error| error.to_string())?;
        let roomy = self.sent("ceilings:narrow", &args(room))?;
        println!(
            "written narrowed: {NARROWED} reads handed {NARROWED} index ranges, {tight}; handed {room}, {roomy}"
        );
        if !(tight.starts_with("device:") && tight.contains("limitExceeded")) {
            failures.push(format!(
                "narrowed: a nested call handed {NARROWED} index ranges reading {NARROWED}, which plain Convex refuses as its start spends inside them, {tight}"
            ));
        }
        if roomy != "applied" {
            failures.push(format!(
                "narrowed: a nested call handed {room} index ranges reading {NARROWED}, {roomy}"
            ));
        }
        Ok(())
    }

    /// How the deployment answers `size` run as another client runs it, hosted: past one of
    /// Convex's write limits, refused typed, naming the limit
    /// (docs/spec/runtime/limits/transactions.yaml, Convex).
    fn hosted(&mut self, size: Size) -> Result<String, String> {
        self.runs += 1;
        let response = self.socket.respond(
            "ceilings:fill",
            &serde_json::json!({
                "run": format!("written-{}", self.runs),
                "rows": size.rows,
                "bytes": size.bytes,
                "last": size.last,
                "dry": false,
            }),
        )?;
        if response["success"] == true {
            return Ok("applied".to_owned());
        }
        let data = &response["errorData"];
        Ok(match (data["code"].as_str(), data["refusal"].as_str()) {
            (Some(code), Some(refusal)) => format!("{code} {refusal}"),
            _ => format!(
                "failed untyped: {}",
                response["result"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(200)
                    .collect::<String>()
            ),
        })
    }
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale written <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/written"),
        std::path::PathBuf::from,
    );
    let mut failures = Vec::new();
    let ran = (|| -> Result<Written, String> {
        let driven = Driven::opened(pack, &dir.join("written"), true, &|_| Ok(()))?;
        let socket = Socket::open(program)?;
        let mut written = Written {
            driven,
            socket,
            runs: 0,
            steps: Vec::new(),
        };
        written.driven.heard = Some(Vec::new());
        written.socket.answer(&mut written.driven)?;
        written
            .driven
            .drive(vec![CoreInput::Network { online: true }])?;
        written.socket.answer(&mut written.driven)?;
        Ok(written)
    })();
    let (verdict, steps) = match ran {
        Ok(mut written) => {
            let searched = SHAPES
                .iter()
                .try_for_each(|shape| written.shape(shape, &mut failures))
                .and_then(|()| written.patches(&mut failures))
                .and_then(|()| written.narrowed(&mut failures));
            let steps = std::mem::take(&mut written.steps);
            written.socket.close();
            (searched, steps)
        }
        Err(error) => (Err(error), Vec::new()),
    };
    std::fs::remove_dir_all(&dir).ok();
    for step in &steps {
        println!("written {step}");
    }
    if let Err(error) = &verdict {
        failures.push(error.clone());
    }
    let pass = failures.is_empty();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "the ceiling check's bytes and rows ceilings searched over the deployment's own code: the device refuses past Convex's documents and bytes written, and the deployment applies a page under",
            "steps": steps.len(),
            "failures": failures,
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
