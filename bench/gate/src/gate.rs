//! The compatibility gate's runner (`packages/embedded/bench/compat`): the engine over the stub core, driven by
//! JSON lines on stdin and answering JSON lines on stdout. Values cross as Convex JSON.
//!
//! In: `{"indexes": {"table.index": ["field", ...]}}` declares index fields; `{"insert":
//! {"table", "value"}}` seeds a row; `{"run": {"name", "kind", "args", "trace"}}` runs a function
//! to its end; `{"fetched": {"answer"} | {"error"}}` answers a fetch the run awaits.
//! Out: `{"fetch": request}` while a run awaits a fetch, then `{"settled": {...}}` with the run's
//! outcome, its logged lines and, when asked, its port calls.
#![expect(
    clippy::exit,
    reason = "a harness that cannot open its pack ends with the code its caller reads"
)]

use std::io::BufRead;
use std::path::Path;

use runtime::{ENGINE, Effect, Engine, Kind, Now, Run, RunId};
use serde_json::{Value as Json, json};
use storage::query::FieldPath;
use value::Value;

use stub::{Parked, Settled, Stub, Traced};

mod stub;

/// The effects (`port.ts`, `Effect`).
const FETCH: u32 = 0;
const SLEEP: u32 = 1;
const CALL: u32 = 2;
const SCHEDULE: u32 = 3;

/// The clock and seed a run reads, unless the gate names its own.
const WALL_MS: f64 = 1_792_238_400_000.0;
/// How long before a run the engine opened, on both clocks.
const OPENED_MS: f64 = 1234.5;
const SEED: [u8; 16] = *b"sixteen seed bit";

fn fail(what: &str, error: &str) -> ! {
    println!(
        "{}",
        json!({ "kind": "error", "what": what, "error": error })
    );
    std::process::exit(2);
}

/// The engine over its stub core.
struct Harness {
    engine: Engine,
    stub: Stub,
    runs: u64,
    now: Now,
    seed: [u8; 16],
}

impl Harness {
    /// The engine over the installed pack whose manifest is `path`, its `icu` section the file
    /// `icu`, which no pack's directory holds.
    fn open(path: &Path, icu: &str) -> Self {
        let (folder, root) = path.to_str().map_or_else(
            || fail("pack", "the manifest's path is not UTF-8"),
            |root| pack::Folder::of(root).unwrap_or_else(|error| fail("pack", &error.to_string())),
        );
        let section = pack::Section::new("icu", runtime::ICU, 0)
            .unwrap_or_else(|| fail("pack", "no icu section"));
        let folder = folder.with(section.file(), icu);
        let pack = pack::Installed::open(std::rc::Rc::new(folder), &root, &ENGINE)
            .unwrap_or_else(|error| fail("pack", &error.to_string()));
        let now = Now {
            wall_ms: WALL_MS - OPENED_MS,
            mono_ms: 0.0,
        };
        let engine =
            Engine::open(pack, now, SEED).unwrap_or_else(|error| fail("open", &error.to_string()));
        let mut stub = Stub::new(WALL_MS);
        stub.indexes.insert(
            "cards.by_n".to_owned(),
            vec![FieldPath::decode("n").unwrap_or_else(|refused| fail("index", &refused.message))],
        );
        Self {
            engine,
            stub,
            runs: 0,
            now: Now {
                wall_ms: WALL_MS,
                mono_ms: OPENED_MS,
            },
            seed: SEED,
        }
    }

    /// Runs `function` until it settles or awaits an effect.
    fn start(&mut self, function: &str, kind: Kind, args: &[u8]) -> Result<RunId, String> {
        self.runs += 1;
        self.stub.frames = vec![matches!(kind, Kind::Query).then_some(false)];
        let id = RunId(self.runs);
        let run = Run {
            id,
            function,
            kind,
            args,
            seed: self.seed,
            now: self.now,
            bounded: true,
        };
        self.engine
            .run(&mut self.stub, run)
            .map_err(|error| error.to_string())?;
        Ok(id)
    }

    /// Takes how `run` settled, if it has.
    fn settled(&mut self, run: RunId) -> Option<Settled> {
        let at = self
            .stub
            .settled
            .iter()
            .position(|(held, _)| *held == run)?;
        Some(self.stub.settled.swap_remove(at).1)
    }
}

fn convex(value: &Value) -> Json {
    let mut out = String::new();
    storage::json::write(value, &mut out);
    serde_json::from_str(&out).unwrap_or(Json::Null)
}

fn value(json: &Json) -> Value {
    storage::json::value(&json.to_string()).unwrap_or(Value::Null)
}

fn field<'v>(value: &'v Value, name: &str) -> Option<&'v Value> {
    match value {
        Value::Object(object) => object.get(name),
        _ => None,
    }
}

fn kind(name: &str) -> Kind {
    match name {
        "mutation" => Kind::Mutation,
        "action" => Kind::Action,
        _ => Kind::Query,
    }
}

/// Writes `line`, the line separators JSON leaves raw escaped, since a line reader splits there.
fn emit(out: &mut impl std::io::Write, line: &Json) {
    let text = line
        .to_string()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    writeln!(out, "{text}").ok();
    out.flush().ok();
}

fn settled_json(settled: &Settled) -> Json {
    match settled {
        Settled::Returned(value) => json!({ "outcome": "returned", "value": convex(value) }),
        Settled::Threw {
            name,
            message,
            data,
        } => json!({
            "outcome": "threw",
            "name": name,
            "message": message,
            "data": data.as_ref().map(convex),
        }),
        Settled::Exceeded(message) => json!({ "outcome": "exceeded", "message": message }),
    }
}

fn traced_json(traced: &[Traced]) -> Json {
    Json::Array(
        traced
            .iter()
            .map(|call| {
                json!({
                    "verb": call.verb,
                    "op": call.op,
                    "argument": convex(&call.argument),
                    "answer": match &call.answer {
                        Ok(value) => json!({ "value": convex(value) }),
                        Err(message) => json!({ "error": message }),
                    },
                })
            })
            .collect(),
    )
}

/// Serves the gate's lines until stdin ends, over the pack whose manifest is `path` and the ICU data
/// file `icu` it names.
pub(crate) fn serve(path: &Path, icu: &str) {
    let mut harness = Harness::open(path, icu);
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    let mut out = std::io::stdout().lock();
    while let Some(Ok(text)) = lines.next() {
        let Ok(command) = serde_json::from_str::<Json>(&text) else {
            fail("gate", "a line that is not JSON");
        };
        if let Some(indexes) = command.get("indexes").and_then(Json::as_object) {
            for (name, fields) in indexes {
                let fields = fields.as_array().map_or_default(|fields| {
                    fields
                        .iter()
                        .filter_map(Json::as_str)
                        .filter_map(|path| FieldPath::decode(path).ok())
                        .collect()
                });
                harness.stub.indexes.insert(name.clone(), fields);
            }
        } else if let Some(insert) = command.get("insert") {
            let table = insert
                .get("table")
                .and_then(Json::as_str)
                .unwrap_or_default();
            let id = harness
                .stub
                .insert(table, value(insert.get("value").unwrap_or(&Json::Null)));
            emit(&mut out, &json!({ "inserted": id }));
        } else if let Some(run) = command.get("run") {
            let answer = execute(&mut harness, run, &mut lines, &mut out);
            emit(&mut out, &json!({ "settled": answer }));
        }
    }
}

#[expect(clippy::too_many_lines, reason = "one effect loop, a case an effect")]
fn execute(
    harness: &mut Harness,
    run: &Json,
    lines: &mut impl Iterator<Item = std::io::Result<String>>,
    out: &mut impl std::io::Write,
) -> Json {
    let name = run.get("name").and_then(Json::as_str).unwrap_or_default();
    let kind = kind(run.get("kind").and_then(Json::as_str).unwrap_or_default());
    let args = value(run.get("args").unwrap_or(&json!({}))).encode();
    if let Some(wall) = run.get("wall").and_then(Json::as_f64) {
        harness.now.wall_ms = wall;
        harness.stub.now_ms = wall;
    }
    harness.stub.logs.clear();
    name.clone_into(&mut harness.stub.function);
    harness.stub.trace = run
        .get("trace")
        .and_then(Json::as_bool)
        .filter(|trace| *trace)
        .map(|_| Vec::new());
    let top = match harness.start(name, kind, &args) {
        Ok(top) => top,
        Err(error) => return json!({ "outcome": "engine", "message": error }),
    };
    let mut nested: Vec<(RunId, Effect)> = Vec::new();
    let settled = loop {
        let mut at = 0;
        while at < nested.len() {
            let (child, effect) = nested[at];
            if let Some(settled) = harness.settled(child) {
                nested.swap_remove(at);
                let answer = match settled {
                    Settled::Returned(value) => Ok(value.encode()),
                    Settled::Threw { message, .. } | Settled::Exceeded(message) => Err(message),
                };
                complete(harness, effect, answer.as_deref().map_err(String::as_str));
            } else {
                at += 1;
            }
        }
        if let Some(settled) = harness.settled(top) {
            break settled;
        }
        let Some(waiting) = next(&mut harness.stub.waiting) else {
            break Settled::Threw {
                name: "Error".to_owned(),
                message: "the run neither settled nor awaits an effect".to_owned(),
                data: None,
            };
        };
        match waiting.op {
            CALL => {
                let name = field(&waiting.argument, "name").and_then(|name| match name {
                    Value::String(name) => Some(name.clone()),
                    _ => None,
                });
                let call_kind = match field(&waiting.argument, "kind") {
                    Some(Value::String(kind)) => self::kind(kind),
                    _ => Kind::Query,
                };
                let args = field(&waiting.argument, "args")
                    .cloned()
                    .unwrap_or(Value::Null)
                    .encode();
                match name.map(|name| harness.start(&name, call_kind, &args)) {
                    Some(Ok(child)) => nested.push((child, waiting.effect)),
                    Some(Err(error)) => complete(harness, waiting.effect, Err(&error)),
                    None => complete(harness, waiting.effect, Err("a call names no function")),
                }
            }
            SLEEP => {
                if let Some(Value::Float64(until)) = field(&waiting.argument, "until")
                    && *until > harness.now.wall_ms
                {
                    harness.now.mono_ms += *until - harness.now.wall_ms;
                    harness.now.wall_ms = *until;
                }
                complete(harness, waiting.effect, Ok(&Value::Null.encode()));
            }
            FETCH => {
                emit(out, &json!({ "fetch": convex(&waiting.argument) }));
                let reply = lines
                    .next()
                    .and_then(Result::ok)
                    .and_then(|line| serde_json::from_str::<Json>(&line).ok())
                    .and_then(|line| line.get("fetched").cloned())
                    .unwrap_or(Json::Null);
                if let Some(answer) = reply.get("answer") {
                    complete(harness, waiting.effect, Ok(&value(answer).encode()));
                } else {
                    let error = reply
                        .get("error")
                        .and_then(Json::as_str)
                        .unwrap_or("the fetch failed")
                        .to_owned();
                    complete(harness, waiting.effect, Err(&error));
                }
            }
            SCHEDULE => complete(
                harness,
                waiting.effect,
                Ok(&Value::String("job".to_owned()).encode()),
            ),
            _ => complete(harness, waiting.effect, Ok(&Value::Null.encode())),
        }
    };
    let mut answer = settled_json(&settled);
    answer["logs"] = json!(harness.stub.logs);
    if let Some(trace) = harness.stub.trace.take() {
        answer["trace"] = traced_json(&trace);
    }
    answer
}

/// The effect to complete next: any but a timer, in the order awaited, else the timer due first.
fn next(waiting: &mut Vec<Parked>) -> Option<Parked> {
    if let Some(at) = waiting.iter().position(|held| held.op != SLEEP) {
        return Some(waiting.remove(at));
    }
    let until = |held: &Parked| match field(&held.argument, "until") {
        Some(Value::Float64(until)) => *until,
        _ => 0.0,
    };
    let at =
        (0..waiting.len()).min_by(|&a, &b| until(&waiting[a]).total_cmp(&until(&waiting[b])))?;
    Some(waiting.remove(at))
}

fn complete(harness: &mut Harness, effect: Effect, answer: Result<&[u8], &str>) {
    let now = harness.now;
    if let Err(error) = harness.engine.complete(
        &mut harness.stub,
        now,
        effect,
        answer.map_err(|message| runtime::Rejected {
            name: None,
            code: None,
            refusal: None,
            message,
            data: None,
        }),
    ) {
        fail("complete", &error.to_string());
    }
}
