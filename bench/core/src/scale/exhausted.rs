//! `exhausted <pack> [dir]`: a mutation whose handler holds more than Convex's function memory
//! limit (docs/spec/runtime/engine.yaml, Memory; docs/spec/runtime/limits/transactions.yaml,
//! Memory). A device calls `titles:exhaust`, which inserts a title and then holds `mib` strings of
//! 1 MiB, at 8 MiB and at 200 MiB, then one that catches a 200 MiB buffer's refusal and asks for
//! 1 GiB, then seeds a title. Judged: the 8 MiB run returns and its title
//! lands; the 200 MiB run answers `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's text and
//! its title never lands, and so for the caught one; the seed after them returns, the device's process alive throughout.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};

/// Convex's own words for a run past its memory limit (`OutOfMemoryError`, convex-backend
/// `crates/isolate/src/termination.rs`).
const CONVEX: &str = "JavaScript execution ran out of memory (maximum memory usage: 64 MB)";

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The runs of the titles the device holds.
fn runs(driven: &mut Driven) -> Result<Vec<String>, String> {
    let listed = driven
        .call(
            CallKind::Query,
            "titles:list",
            &Value::Object(Object::new()),
        )?
        .ok_or("titles:list did not settle")?;
    Ok(listed
        .as_array()
        .ok_or("titles:list held no array")?
        .iter()
        .filter_map(|row| row.get("run").and_then(Value::as_str).map(str::to_owned))
        .collect())
}

/// `titles:exhaust` holding `mib` MiB: its answer in words, and whether it is the typed refusal
/// with Convex's text.
fn exhaust(
    driven: &mut Driven,
    run: &str,
    mib: u32,
    caught: bool,
) -> Result<(String, bool), String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            "titles:exhaust",
            &object(&[
                ("run", Value::String(run.to_owned())),
                ("n", Value::Float64(f64::from(mib))),
                ("mib", Value::Float64(f64::from(mib))),
                ("caught", Value::Boolean(caught)),
            ]),
        ),
    }])?;
    Ok(match driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => ("returned".to_owned(), false),
        Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => {
            let data = failure.data.as_ref();
            let field = |key: &str| data.and_then(|data| data.get(key)).and_then(Value::as_str);
            let code = failure.code.as_deref().or_else(|| field("code"));
            let refusal = failure.refusal.as_deref().or_else(|| field("refusal"));
            (
                format!(
                    "{} {}: {}",
                    code.unwrap_or("uncoded"),
                    refusal.unwrap_or(""),
                    failure.message.chars().take(200).collect::<String>()
                ),
                code == Some("EMBEDDED_INADMISSIBLE")
                    && refusal == Some("limitExceeded")
                    && failure.message.contains(CONVEX),
            )
        }
        Some(_) => ("answered".to_owned(), false),
        None => ("unanswered".to_owned(), false),
    })
}

fn exhausted(pack: &str, dir: &Path) -> Result<bool, String> {
    let (mut driven, root) =
        Driven::prepared(pack, None, &dir.join("exhausted"), false, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    driven.drive(vec![CoreInput::Jobs { local: true }])?;
    let (within, _) = exhaust(&mut driven, "within", 8, false)?;
    let (over, refused) = exhaust(&mut driven, "past", 200, false)?;
    let (again, recaught) = exhaust(&mut driven, "caught", 200, true)?;
    let after = driven
        .call(
            CallKind::Mutation,
            "titles:seed",
            &object(&[
                ("run", Value::String("after".to_owned())),
                ("n", Value::Float64(0.0)),
                ("title", Value::String("after".to_owned())),
            ]),
        )
        .map_or_else(|error| error, |_| "returned".to_owned());
    let held = runs(&mut driven)?;
    let landed = |run: &str| held.iter().any(|held| held == run);
    println!(
        "exhausted: 8 MiB answered {within}, landed {}; 200 MiB answered {over}, landed {}; 200 MiB caught then 1 GiB answered {again}, landed {}; the seed after answered {after}, landed {}",
        landed("within"),
        landed("past"),
        landed("caught"),
        landed("after")
    );
    let pass = within == "returned"
        && landed("within")
        && refused
        && !landed("past")
        && recaught
        && !landed("caught")
        && after == "returned"
        && landed("after");
    println!(
        "{}",
        bench_trace::gate(
            "exhausted: a run past Convex's function memory limit".to_owned(),
            "typed limitExceeded with Convex's text, nothing landed, the next run whole",
            "runs",
            (1, 1),
            (u64::from(pass), u64::from(pass)),
            "= 1",
            pass
        )
    );
    Ok(pass)
}

/// `exhausted <pack> [dir]`.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale exhausted <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("exhausted-scale"),
        std::path::PathBuf::from,
    );
    let measured = exhausted(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("exhausted: {error}");
            ExitCode::FAILURE
        }
    }
}
