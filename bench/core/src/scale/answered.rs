//! `answered <pack> <socket> [dir]`: one call of `n` pushes, then `10n`, each a keystroke typed
//! offline into the plain text of one note (`notes:edit`), held on a hosted watch, answered by the
//! bench application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`)
//! once the device comes online. Each push's held verdicts are answered in the commit that settles
//! it (docs/spec/fields/log.yaml, Prepared); the views those commits and the call's answer render
//! are counted, as renders and their values' bytes (`storage::HELD_SHOWN`). A commit renders only
//! a view its verdicts moved, the call's answer each other once, so the bytes the call renders
//! grow with the text, never with the text times the pushes: linear in `n`, never quadratic. So
//! do the entries the driver's store passes copy to take themselves back should their commit fail
//! (`remote::SNAPSHOT`, docs/spec/storage/durability.md, Cached), as entries and as the bytes of
//! the chunk answers and row values they hold: each pass copies only what it first changes.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use bench_trace::linear;
use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const N: u64 = 20;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// A note another client creates, held whole on the device's hosted watch with its first page
/// pulled: its id.
fn held(driven: &mut Driven, socket: &mut Socket) -> Result<String, String> {
    socket.answer(driven)?;
    let created = socket.write("notes:create", &serde_json::json!({}))?;
    let id = created
        .as_str()
        .ok_or_else(|| format!("notes:create answered {created}"))?
        .to_owned();
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(
            CallKind::Query,
            "notes:whole",
            &object(&[("id", Value::String(id.clone()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    Ok(id)
}

/// What one call of `pushes` keystrokes rendered once the device came online: the views and their
/// bytes, the pushes still queued, and every failure the core stated.
struct Answered {
    renders: u64,
    bytes: u64,
    passes: u64,
    copied: u64,
    chunked: u64,
    queued: Option<bool>,
    failures: Vec<String>,
}

fn answered(pack: &str, program: &str, dir: &Path, pushes: u64) -> Result<Answered, String> {
    let mut driven = Driven::opened(pack, &dir.join(pushes.to_string()), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Answered, String> {
        let id = held(&mut driven, &mut socket)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        for _ in 0..pushes {
            driven.call(
                CallKind::Mutation,
                "notes:edit",
                &object(&[
                    ("id", Value::String(id.clone())),
                    ("pos", Value::Float64(0.0)),
                    ("remove", Value::Float64(0.0)),
                    ("text", Value::String("z".to_owned())),
                    ("plain", Value::Boolean(true)),
                ]),
            )?;
        }
        driven.heard = Some(Vec::new());
        let renders = storage::HELD_SHOWN[0].load(Ordering::Relaxed);
        let bytes = storage::HELD_SHOWN[1].load(Ordering::Relaxed);
        let passes = remote::SNAPSHOT[0].load(Ordering::Relaxed);
        let copied = remote::SNAPSHOT[1].load(Ordering::Relaxed);
        let chunked = remote::SNAPSHOT[2].load(Ordering::Relaxed);
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let mut queued = None;
        let mut failures = Vec::new();
        for effect in driven.heard.take().into_iter().flatten() {
            if let CoreEffect::Status { status } = effect {
                queued = Some(status.queued);
                failures.extend(status.failure.map(|failure| failure.message));
            }
        }
        Ok(Answered {
            renders: storage::HELD_SHOWN[0].load(Ordering::Relaxed) - renders,
            bytes: storage::HELD_SHOWN[1].load(Ordering::Relaxed) - bytes,
            passes: remote::SNAPSHOT[0].load(Ordering::Relaxed) - passes,
            copied: remote::SNAPSHOT[1].load(Ordering::Relaxed) - copied,
            chunked: remote::SNAPSHOT[2].load(Ordering::Relaxed) - chunked,
            queued,
            failures,
        })
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale answered <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/answered"),
        std::path::PathBuf::from,
    );
    let sizes = [N, 10 * N].map(|pushes| answered(pack, program, &dir, pushes));
    std::fs::remove_dir_all(&dir).ok();
    let [Ok(small), Ok(large)] = sizes else {
        for error in sizes.into_iter().filter_map(Result::err) {
            eprintln!("answered: {error}");
        }
        return ExitCode::FAILURE;
    };
    for (pushes, answered) in [(N, &small), (10 * N, &large)] {
        println!(
            "answered {}",
            serde_json::json!({
                "pushes": pushes,
                "renders": answered.renders,
                "bytes": answered.bytes,
                "passes": answered.passes,
                "copied": answered.copied,
                "chunked": answered.chunked,
                "queued": answered.queued,
                "failures": answered.failures,
            })
        );
    }
    let settled = [&small, &large]
        .iter()
        .all(|answered| answered.queued == Some(false) && answered.failures.is_empty());
    let pass = linear(
        "core answered pushes",
        "held views one call of pushes to one field renders",
        "bytes",
        N,
        small.bytes,
        large.bytes,
    ) & linear(
        "core answered snapshot",
        "held state entries the driver's store passes copy for one call of pushes to one field",
        "entries",
        N,
        small.copied,
        large.copied,
    ) & linear(
        "core answered snapshot bytes",
        "bytes of the chunk answers and row values the holdings the driver's store passes copied held, for one call of pushes to one field",
        "bytes",
        N,
        small.chunked,
        large.chunked,
    ) && settled;
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
