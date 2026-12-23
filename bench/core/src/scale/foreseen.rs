//! `foreseen <pack> <socket> [dir]`: records whose reads near Convex's limit of a transaction's bytes
//! read, over the bench application's deployment in process (`heavy.rs`). Each reads more rows than
//! the one before, then has a nested call write a large row. A device runs them offline and the
//! deployment replays what the device accepted once it comes back: it refuses none of them, since
//! the device's meter foresees all their push reads (docs/spec/runtime/dispatch.yaml, Foreseen).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::answered::held;
use super::device::Driven;
use super::heavy::Socket;

/// The bytes of a row a record reads, and of the row its nested call writes.
const PAD: u32 = 100_000;
const TARGET: u32 = 800_000;
/// The records, the rows the first reads, and the rows each reads past the one before: the last
/// reads 16 MB, which leaves its nested call no room under Convex's 16 MiB.
const CALLS: u32 = 16;
const FIRST: u32 = 100;
const STEP: u32 = 4;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn number(n: u32) -> Value {
    Value::Float64(f64::from(n))
}

/// Rows of `bytes` each, `count` of them, a few a call.
fn pads(driven: &mut Driven, run: &str, count: u32, bytes: u32) -> Result<(), String> {
    let each = (4_000_000 / bytes).max(1);
    for from in (0..count).step_by(each as usize) {
        driven.call(
            CallKind::Mutation,
            "nests:pads",
            &object(&[
                ("run", Value::String(run.to_owned())),
                ("from", number(from)),
                ("count", number(each.min(count - from))),
                ("bytes", number(bytes)),
            ]),
        )?;
    }
    Ok(())
}

/// Each record the device accepted, and whether the deployment ran it: one it did not run it
/// refused for the bytes it read. Any other end, and records all on one side of the limit, are the
/// harness's own failure.
fn foreseen(pack: &str, program: &str, dir: &Path) -> Result<Vec<(u32, bool)>, String> {
    let mut driven = Driven::opened(pack, &dir.join("foreseen"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Vec<(u32, bool)>, String> {
        held(&mut driven, &mut socket)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        pads(&mut driven, "pad", FIRST + STEP * CALLS, PAD)?;
        pads(&mut driven, "target", CALLS, TARGET)?;
        let mut accepted = Vec::new();
        for n in 0..CALLS {
            let ran = driven.call(
                CallKind::Mutation,
                "nests:nears",
                &object(&[("n", number(n)), ("reads", number(FIRST + STEP * n))]),
            );
            match ran {
                Ok(Some(Value::String(id))) => accepted.push((n, id)),
                Ok(_) => return Err(format!("nests:nears {n} did not run offline")),
                Err(refusal) if refusal.contains("Too many bytes read") => {}
                Err(refusal) => return Err(format!("nests:nears {n}: {refusal}")),
            }
        }
        if accepted.is_empty() || accepted.len() == CALLS as usize {
            return Err(format!(
                "the device accepted {} of {CALLS} records, which do not straddle the limit",
                accepted.len()
            ));
        }
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let rows = socket.rows("parents")?;
        let rejected = socket.rejected()?;
        accepted
            .into_iter()
            .map(|(n, id)| {
                let ran = rows
                    .iter()
                    .any(|row| row["run"] == "neared" && row["n"].as_f64() == Some(f64::from(n)));
                let refusal = rejected.iter().find(|refusal| {
                    refusal["inserts"]
                        .as_array()
                        .is_some_and(|inserts| inserts.iter().any(|insert| *insert == id))
                });
                match (ran, refusal) {
                    (true, None) => Ok((n, true)),
                    (false, Some(refusal))
                        if refusal["code"] == "EMBEDDED_INADMISSIBLE"
                            && refusal["reason"]
                                .as_str()
                                .is_some_and(|reason| reason.contains("Too many bytes read")) =>
                    {
                        Ok((n, false))
                    }
                    (ran, refusal) => Err(format!(
                        "nests:nears {n}: ran {ran}, refused {}",
                        refusal.map_or_else(|| "never".to_owned(), ToString::to_string)
                    )),
                }
            })
            .collect()
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale foreseen <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args
        .get(2)
        .map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )
        .join(format!("foreseen-{}", std::process::id()));
    let ran = std::fs::create_dir_all(dir.parent().unwrap_or(&dir))
        .and_then(|()| std::fs::create_dir(&dir))
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let ran = foreseen(pack, program, &dir);
            std::fs::remove_dir_all(&dir).ok();
            ran
        });
    let accepted = match ran {
        Ok(ran) => ran,
        Err(error) => {
            eprintln!("foreseen: {error}");
            return ExitCode::FAILURE;
        }
    };
    let refused: Vec<_> = accepted
        .iter()
        .filter(|(_, ran)| !ran)
        .map(|(n, _)| n.to_string())
        .collect();
    println!(
        "foreseen: of {CALLS} records the device accepted {}, and of those the deployment refused [{}]",
        accepted.len(),
        refused.join(" ")
    );
    let lost = refused.len() as u64;
    println!(
        "{}",
        bench_trace::gate(
            "foreseen: records near Convex's limit of bytes read",
            "accepted by the device and refused by the deployment",
            "records",
            (1, 1),
            (lost, lost),
            "= 0",
            lost == 0,
        )
    );
    if lost == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
