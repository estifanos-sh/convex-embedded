//! `spread <pack> <socket> [dir]`: the `spread` product check's first device
//! (`packages/embedded/bench/spread.ts`) over the real kernel and driver and the bench
//! application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! A block and its child seeded, a child placed by a device action (`local/spreads:place`) as the
//! notes demo places an image, a keystroke into every row, then another online, a second place
//! and a keystroke offline, sent together once the network returns: every record lands, none is
//! refused, the queue ends, and the deployment holds each row's text and the parent's children
//! (docs/spec/fields/log.yaml, Unlanded; docs/spec/fields/merge.yaml, Assigned).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// Each row's text the deployment holds at the end, in the rows' order.
const TEXTS: [&str; 4] = ["abc", "abc", "abc", "c"];
/// The children the parent's list names at the end: one seeded, two placed.
const CHILDREN: usize = 3;

fn run_args(run: &str) -> Value {
    let mut object = Object::new();
    object.insert("run", Value::String(run.to_owned()));
    Value::Object(object)
}

fn typed(driven: &mut Driven, run: &str, text: &str, stamp: u32) -> Result<(), String> {
    let mut args = Object::new();
    args.insert("run", Value::String(run.to_owned()));
    args.insert("text", Value::String(text.to_owned()));
    args.insert("stamp", Value::Float64(f64::from(stamp)));
    driven.call(CallKind::Mutation, "spreads:spread", &Value::Object(args))?;
    Ok(())
}

fn placed(driven: &mut Driven, run: &str) -> Result<(), String> {
    driven.call(CallKind::Action, "local/spreads:place", &run_args(run))?;
    Ok(())
}

#[derive(Default)]
struct Spread {
    texts: Vec<String>,
    children: usize,
    queued: Option<bool>,
    refused: usize,
    failures: Vec<String>,
}

impl Spread {
    fn pass(&self) -> bool {
        self.queued == Some(false)
            && self.failures.is_empty()
            && self.refused == 0
            && self.texts == TEXTS
            && self.children == CHILDREN
    }
}

/// Each row's text and the parent's children as the deployment holds them, read over a
/// connection of its own.
fn held(socket: &mut Socket, run: &str) -> Result<(Vec<String>, usize), String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "spreads:rows", "args": [{ "run": run }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let rows = transition["modifications"][0]["value"]
        .as_array()
        .ok_or_else(|| format!("spreads:rows answered {transition}"))?;
    let texts = rows
        .iter()
        .map(|row| row["content"]["text"].as_str().unwrap_or("").to_owned())
        .collect();
    let children = rows
        .first()
        .and_then(|row| row["children"]["blocks"].as_array())
        .map_or(0, Vec::len);
    Ok((texts, children))
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    /// The seed, the first place and the first keystroke commit before any of their pushes is
    /// answered, as the check's calls follow one another while the network is up.
    piled: bool,
    /// The keystroke before the cut is answered before the network drops, not left on the wire.
    answered: bool,
}

const CASES: [Case; 4] = [
    Case {
        name: "answered",
        piled: false,
        answered: true,
    },
    Case {
        name: "cut",
        piled: false,
        answered: false,
    },
    Case {
        name: "piled answered",
        piled: true,
        answered: true,
    },
    Case {
        name: "piled cut",
        piled: true,
        answered: false,
    },
];

fn drove(driven: &mut Driven, socket: &mut Socket, run: &str, case: Case) -> Result<(), String> {
    socket.heard = Some(Vec::new());
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(CallKind::Query, "spreads:rows", &run_args(run)),
        hosted: true,
    }])?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    let mut seed = Object::new();
    seed.insert("run", Value::String(run.to_owned()));
    seed.insert("n", Value::Float64(1.0));
    driven.call(CallKind::Mutation, "spreads:seed", &Value::Object(seed))?;
    if !case.piled {
        socket.answer(driven)?;
    }
    placed(driven, run)?;
    if !case.piled {
        socket.answer(driven)?;
    }
    typed(driven, run, "a", 1)?;
    socket.answer(driven)?;
    typed(driven, run, "b", 2)?;
    if case.answered {
        socket.answer(driven)?;
    } else {
        driven.wire.clear();
    }
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    placed(driven, run)?;
    typed(driven, run, "c", 3)?;
    driven.heard = Some(Vec::new());
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    Ok(())
}

fn spread(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Spread, String> {
    let mut driven = Driven::opened(pack, &dir.join(case.name.replace(' ', "-")), true, &|_| {
        Ok(())
    })?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Spread, String> {
        socket.answer(&mut driven)?;
        let run = "spread";
        drove(&mut driven, &mut socket, run, case)?;
        let mut spread = Spread {
            refused: socket
                .heard
                .take()
                .into_iter()
                .flatten()
                .map(|frame| frame.matches(r#""outcome":"rejected""#).count())
                .sum(),
            ..Spread::default()
        };
        for effect in driven.heard.take().into_iter().flatten() {
            if let CoreEffect::Status { status } = effect {
                spread.queued = Some(status.queued);
                spread
                    .failures
                    .extend(status.failure.map(|failure| failure.message));
            }
        }
        (spread.texts, spread.children) = held(&mut socket, run)?;
        Ok(spread)
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale spread <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/spread"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    for case in CASES {
        let pass = match spread(pack, program, &dir, case) {
            Ok(spread) => {
                println!(
                    "spread {}",
                    serde_json::json!({
                        "case": case.name,
                        "texts": spread.texts,
                        "children": spread.children,
                        "queued": spread.queued,
                        "refused": spread.refused,
                        "failures": spread.failures,
                    })
                );
                spread.pass()
            }
            Err(error) => {
                eprintln!("spread {}: {error}", case.name);
                false
            }
        };
        if !pass {
            red.push(case.name);
        }
    }
    let pass = red.is_empty();
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a child placed offline by a device action into a held list beside keystrokes lands: no record refused, every row's text and the parent's children on the deployment",
            "red": red,
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
