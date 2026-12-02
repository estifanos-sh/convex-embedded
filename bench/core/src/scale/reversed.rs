//! `reversed <pack> <socket> [dir]`: the `joined` check's `reversed` stage
//! (`packages/embedded/bench/joined.ts`) in process, against the bench application's deployment
//! behind one sync socket (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). The device holds
//! `nests:list` of a run and runs `joined:reversed`: two rows inserted and a revision of each, which
//! the deployment's run takes in the other order where another client flagged the run, a flag the
//! device does not hold. The record applies either way (docs/spec/mutations/revisions.yaml, Made).
//! Offline, `joined:counted` reads one revision of each row where the device held `joined:listed`,
//! which returns them whole, and none where it held no page returning them, its copies released
//! (docs/spec/mutations/revisions.yaml, Replicas).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// What the record settled with, and the revisions of each row the device read offline.
struct Kept {
    settled: Option<String>,
    counts: Option<Value>,
}

fn kept(
    pack: &str,
    program: &str,
    dir: &Path,
    flagged: bool,
    listed: bool,
) -> Result<Kept, String> {
    let run = format!("reversed-{}-{}", u8::from(flagged), u8::from(listed));
    let mut driven = Driven::opened(pack, &dir.join(&run), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Kept, String> {
        if flagged {
            socket.write("notes:flag", &serde_json::json!({ "run": run }))?;
        }
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let args = object(&[("run", Value::String(run.clone()))]);
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "nests:list", &args),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let from = object(&[
            ("run", Value::String(run.clone())),
            ("from", Value::Float64(100.0)),
        ]);
        if listed {
            driven.drive(vec![CoreInput::Watch {
                watch: 2,
                provider: 0,
                request: request(CallKind::Query, "joined:listed", &from),
                hosted: true,
            }])?;
            socket.answer(&mut driven)?;
        }
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "joined:reversed", &args),
        }])?;
        socket.answer(&mut driven)?;
        let settled = driven.settled(call).map(|answer| format!("{answer:?}"));
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let counts = driven.call(CallKind::Query, "joined:counted", &from)?;
        Ok(Kept { settled, counts })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale reversed <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/reversed"),
        std::path::PathBuf::from,
    );
    let counts = |each: f64| Value::Array(vec![Value::Float64(each), Value::Float64(each)]);
    let mut pass = true;
    for (flagged, listed) in [(false, true), (true, true), (false, false), (true, false)] {
        match kept(pack, program, &dir, flagged, listed) {
            Ok(kept) => {
                let expected = counts(if listed { 1.0 } else { 0.0 });
                let held = kept.counts.as_ref() == Some(&expected);
                pass &= held;
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": format!(
                            "a record's two revisions, taken in {} order by the deployment, {}",
                            if flagged { "the other" } else { "the same" },
                            if listed {
                                "kept offline under a held page returning them"
                            } else {
                                "released with no held page returning them"
                            }
                        ),
                        "settled": kept.settled.map(|settled| settled.chars().take(120).collect::<String>()),
                        "counts": kept.counts.map(|counts| format!("{counts:?}")),
                        "pass": held,
                    })
                );
            }
            Err(error) => {
                pass = false;
                eprintln!("reversed: {error}");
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
