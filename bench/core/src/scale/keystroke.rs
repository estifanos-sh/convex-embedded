//! `keystroke <pack> <socket> [seeds] [dir]`: the `kinds-typed` check's keystroke in process, over
//! the real kernel and driver and the bench application's deployment (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`). The device holds the run's `kinds` row on a hosted
//! watch and runs `kinds:edit` (`bench/linear/convex/kinds.ts`) with drawn kinds and numbers while
//! another client runs it hosted, each of its commits handed to the core's session unasked as
//! Convex's sync worker hands it, so a page of the row can land before the field's chunks do, and
//! the deployment's frames handed one at a time, a whole exchange, or not yet, as a socket's
//! messages arrive apart. Each edit reads the row and writes back the
//! item `_id`s it read: every one the device's own run read stays writable
//! (docs/spec/fields/kinds.yaml, Opaque), so no keystroke is refused `invalid argument`.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The kinds an edit draws, `bench/checks.ts`'s `KINDS` but the two that name the run's notes.
const KINDS: [&str; 9] = [
    "text", "rich", "list", "tree", "map", "set", "count", "cell", "doc",
];
/// The steps a seed draws.
const STEPS: u32 = 240;

/// xorshift64*: the history a seed draws.
struct Draw(u64);

impl Draw {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, bound: u32) -> u32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let drawn = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33;
        u32::try_from(drawn % u64::from(bound.max(1))).unwrap_or(0)
    }

    fn kind(&mut self) -> &'static str {
        let at = self.below(u32::try_from(KINDS.len()).unwrap_or(u32::MAX));
        KINDS.get(at as usize).copied().unwrap_or("text")
    }

    fn params(&mut self) -> [u32; 4] {
        [
            self.below(999_999),
            self.below(999_999),
            self.below(999_999),
            self.below(999_999),
        ]
    }
}

fn args(run: &str, kind: &str, params: [u32; 4]) -> Value {
    let mut object = Object::new();
    object.insert("run", Value::String(run.to_owned()));
    object.insert("kind", Value::String(kind.to_owned()));
    object.insert(
        "params",
        Value::Array(
            params
                .iter()
                .map(|n| Value::Float64(f64::from(*n)))
                .collect(),
        ),
    );
    Value::Object(object)
}

/// One seed's counts: the device's edits, those refused naming an `_id`, the first such refusal,
/// those the deployment runs (docs/spec/fields/base.yaml, Trailing), each of which must return
/// once answered, the other client's edits, and any other failure of the device's.
#[derive(Default)]
struct Counted {
    edits: u32,
    refused: u32,
    forwarded: u32,
    first: Option<String>,
    hosted: u32,
    failed: Vec<String>,
}

impl Counted {
    fn answered(&mut self, kind: &str, answer: CoreAnswer) {
        let failure = match answer {
            CoreAnswer::Returned { .. } => return,
            CoreAnswer::Threw { failure } => {
                format!(
                    "threw {} {}",
                    failure.code.as_deref().unwrap_or("-"),
                    failure.message
                )
            }
            CoreAnswer::Failed { failure } => {
                format!(
                    "failed {} {}",
                    failure.code.as_deref().unwrap_or("-"),
                    failure.message
                )
            }
            _ => "no return".to_owned(),
        };
        if failure.contains("does not hold") {
            self.refused += 1;
            self.first
                .get_or_insert_with(|| format!("{kind}: {failure}"));
        } else {
            self.failed.push(format!("{kind}: {failure}"));
        }
    }
}

fn seeded(pack: &str, program: &str, dir: &Path, seed: u64) -> Result<Counted, String> {
    let mut driven = Driven::opened(pack, &dir.join(format!("{seed}")), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let run = format!("keystroke-{seed}");
    let ran = (|| -> Result<Counted, String> {
        let mut counted = Counted::default();
        let mut draw = Draw::new(seed);
        let mut forwarded = Vec::new();
        socket.answer(&mut driven)?;
        socket.write("kinds:seed", &serde_json::json!({ "run": run }))?;
        let mut get = Object::new();
        get.insert("run", Value::String(run.clone()));
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "kinds:get", &Value::Object(get)),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        for _ in 0..STEPS {
            match draw.below(8) {
                0..=2 => {
                    let kind = draw.kind();
                    let edited = args(&run, kind, draw.params());
                    counted.edits += 1;
                    let call = driven.next_call();
                    driven.drive(vec![CoreInput::Call {
                        call,
                        request: request(CallKind::Mutation, "kinds:edit", &edited),
                    }])?;
                    match driven.settled(call) {
                        None => {
                            counted.forwarded += 1;
                            forwarded.push(call);
                        }
                        Some(answer) => counted.answered(kind, answer),
                    }
                }
                3 | 4 => {
                    let kind = draw.kind();
                    let params = draw.params();
                    socket.write(
                        "kinds:edit",
                        &serde_json::json!({ "run": run, "kind": kind, "params": params }),
                    )?;
                    counted.hosted += 1;
                    socket.moved(&mut driven)?;
                }
                5 => {
                    socket.step(&mut driven)?;
                }
                6 => {
                    socket.framed(&mut driven)?;
                }
                _ => {
                    socket.answer(&mut driven)?;
                }
            }
        }
        socket.answer(&mut driven)?;
        for call in forwarded {
            match driven.settled(call) {
                Some(answer) => counted.answered("forwarded", answer),
                None => counted.failed.push(format!("call {call} never settled")),
            }
        }
        Ok(counted)
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale keystroke <pack> <socket.mjs> [seeds] [dir]");
        return ExitCode::FAILURE;
    };
    let seeds: u64 = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(8);
    let dir = args.get(3).map_or_else(
        || std::env::temp_dir().join("device-harness/keystroke"),
        std::path::PathBuf::from,
    );
    let mut pass = true;
    let (mut edits, mut refused, mut forwarded, mut hosted) = (0, 0, 0, 0);
    for seed in 1..=seeds {
        let line = match seeded(pack, program, &dir, seed) {
            Ok(counted) => {
                edits += counted.edits;
                refused += counted.refused;
                forwarded += counted.forwarded;
                hosted += counted.hosted;
                pass &= counted.refused == 0 && counted.failed.is_empty();
                serde_json::json!({
                    "seed": seed,
                    "edits": counted.edits,
                    "refused": counted.refused,
                    "first": counted.first,
                    "forwarded": counted.forwarded,
                    "hosted": counted.hosted,
                    "failed": counted.failed.iter().take(3).collect::<Vec<_>>(),
                })
            }
            Err(error) => {
                pass = false;
                serde_json::json!({ "seed": seed, "error": error })
            }
        };
        println!("{line}");
    }
    std::fs::remove_dir_all(&dir).ok();
    let line = serde_json::json!({
        "gate": "every item _id a device's own run read of a held row stays writable",
        "seeds": seeds,
        "edits": edits,
        "refused": refused,
        "forwarded": forwarded,
        "hosted": hosted,
        "pass": pass,
    });
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
