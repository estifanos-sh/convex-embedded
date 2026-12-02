//! `parts <pack> <socket> [dir]`: the `seeds` check's rewrites and the `behind-limit` check's log
//! (`packages/embedded/bench/seeds.ts`, `packages/embedded/bench/behind.ts`) in process, over the
//! deployment's own code (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). Online, a
//! writer rewrites a list of 12 items of 8,000 numbers whole (`parts:rewrite`) `n` times, each
//! push answered before the next, its log row near a Convex document's bytes; at 4 and 7
//! rewrites, the second after another device held the row and rewrote it twice offline, which
//! returns once the writer is done; at 100 rewrites, the `pinned` case's: another device held the
//! row, rewrote it once and settled, then went silent through every rewrite, and rewrites it once
//! more on its return. Judged: every rewrite settles applied, the deployment's row shows the last
//! one (docs/spec/fields/log.yaml, Tail), no settle job fails, the returning device's records
//! settle applied or refused `limitExceeded`, and the driver never ends (principles.NoLoss).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const ITEMS: usize = 12;
const WIDTH: usize = 8_000;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn rewrite(run: &str, count: usize, width: usize, fill: usize) -> Value {
    #[expect(clippy::cast_precision_loss, reason = "the bench's counts are small")]
    let number = |n: usize| Value::Float64(n as f64);
    object(&[
        ("run", Value::String(run.to_owned())),
        ("count", number(count)),
        ("width", number(width)),
        ("fill", number(fill)),
    ])
}

/// The first number of the first item the deployment's row of `run` shows, read over a
/// connection of its own.
fn first(socket: &mut Socket, run: &str) -> Result<Option<f64>, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "parts:get", "args": [{ "run": run }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let value = &transition["modifications"][0]["value"];
    if value.is_null() {
        return Err(format!("parts:get answered {transition}"));
    }
    Ok(value["doc"]["items"][0]["n"][0].as_f64())
}

/// The failures the core's status named.
fn failures(driven: &mut Driven) -> Vec<String> {
    driven
        .heard
        .take()
        .into_iter()
        .flatten()
        .filter_map(|effect| match effect {
            CoreEffect::Status { status } => status.failure.map(|failure| failure.message),
            _ => None,
        })
        .collect()
}

/// A device holding the run's row on a hosted watch, its first connection's page pulled.
fn holder(pack: &str, socket: &mut Socket, path: &Path, run: &str) -> Result<Driven, String> {
    let mut driven = Driven::opened(pack, path, true, &|_| Ok(()))?;
    driven.heard = Some(Vec::new());
    socket.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(
            CallKind::Query,
            "parts:get",
            &object(&[("run", Value::String(run.to_owned()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    // The first connection pulls no page for a watch added on it; the next one does.
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(&mut driven)?;
    Ok(driven)
}

/// Where the other device stands while the writer rewrites.
#[derive(Clone, Copy, Debug)]
enum Other {
    /// No other device.
    Alone,
    /// Offline from the start, two rewrites unsent.
    Behind,
    /// Its one rewrite settled before it went silent, none unsent.
    Pinned,
}

struct Parts {
    rewrites: usize,
    other: Other,
    shown: Option<f64>,
    /// What the row shows once the device behind returned: its last rewrite applied, or the
    /// writer's where the deployment refused it.
    returned: Option<f64>,
    failures: Vec<String>,
}

impl Parts {
    #[expect(clippy::cast_precision_loss, reason = "the bench's counts are small")]
    fn pass(&self) -> bool {
        self.shown == Some((self.rewrites - 1) as f64) && self.failures.is_empty()
    }
}

fn parts(
    pack: &str,
    program: &str,
    dir: &Path,
    rewrites: usize,
    other: Other,
) -> Result<Parts, String> {
    let run = format!("r:parts:{rewrites}");
    let mut socket = Socket::open(program)?;
    socket.write("parts:seed", &serde_json::json!({ "run": run }))?;
    let ran = (|| -> Result<Parts, String> {
        let mut failed = Vec::new();
        let mut returning = None;
        if !matches!(other, Other::Alone) {
            let mut device = holder(
                pack,
                &mut socket,
                &dir.join(format!("other-{rewrites}")),
                &run,
            )?;
            if matches!(other, Other::Pinned) {
                device
                    .call(CallKind::Mutation, "parts:rewrite", &rewrite(&run, 1, 1, 1))?
                    .ok_or("parts:rewrite did not settle")?;
                socket.answer(&mut device)?;
            }
            device.drive(vec![CoreInput::Network { online: false }])?;
            socket.answer(&mut device)?;
            if matches!(other, Other::Behind) {
                for fill in 1..=2 {
                    device.call(
                        CallKind::Mutation,
                        "parts:rewrite",
                        &rewrite(&run, 1, 1, fill),
                    )?;
                }
            }
            returning = Some(device);
        }
        let mut writer = holder(
            pack,
            &mut socket,
            &dir.join(format!("writer-{rewrites}")),
            &run,
        )?;
        if matches!(other, Other::Behind) {
            writer
                .call(CallKind::Mutation, "parts:rewrite", &rewrite(&run, 1, 1, 3))?
                .ok_or("parts:rewrite did not settle")?;
            socket.answer(&mut writer)?;
        }
        for fill in 0..rewrites {
            writer
                .call(
                    CallKind::Mutation,
                    "parts:rewrite",
                    &rewrite(&run, ITEMS, WIDTH, fill),
                )?
                .ok_or("parts:rewrite did not settle")?;
            socket.answer(&mut writer)?;
        }
        failed.extend(failures(&mut writer));
        let shown = first(&mut socket, &run)?;
        if let Some(mut device) = returning {
            if matches!(other, Other::Pinned) {
                device.call(CallKind::Mutation, "parts:rewrite", &rewrite(&run, 1, 1, 2))?;
            }
            device.drive(vec![CoreInput::Network { online: true }])?;
            socket.answer(&mut device)?;
            failed.extend(
                failures(&mut device)
                    .into_iter()
                    .map(|failure| format!("returning: {failure}")),
            );
        }
        let returned = if matches!(other, Other::Alone) {
            None
        } else {
            first(&mut socket, &run)?
        };
        Ok(Parts {
            rewrites,
            other,
            shown,
            returned,
            failures: failed,
        })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale parts <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/parts"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    for (rewrites, other) in [(4, Other::Alone), (7, Other::Behind), (100, Other::Pinned)] {
        match parts(pack, program, &dir, rewrites, other) {
            Ok(parts) => {
                println!(
                    "parts {}",
                    serde_json::json!({
                        "rewrites": parts.rewrites,
                        "other": format!("{:?}", parts.other),
                        "shown": parts.shown,
                        "returned": parts.returned,
                        "failures": parts.failures,
                    })
                );
                if !parts.pass() {
                    red.push(rewrites);
                }
            }
            Err(error) => {
                eprintln!("parts {rewrites}: {error}");
                red.push(rewrites);
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a list of 12 items of 8,000 numbers rewritten whole 4, 7 and 100 times shows the last rewrite on the deployment, a device behind it or silent through it returning",
            "red": red,
            "pass": red.is_empty(),
        })
    );
    if red.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
