//! `caught <pack> [dir]`: a mutation whose handler catches a read the platform failed commits
//! nothing (docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/end.md, Failed). A device
//! seeds a title, then calls `titles:caught`, which patches the title's run and catches what the
//! patch throws, each transaction of that call's turn failed once, a fresh device a transaction.
//! Judged at every device whose store stood: the call answers `returned` only where the patch
//! landed; a run the failure reached ends as that failure, its row as it was.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};

fn arm(armed: Option<(u64, u64)>) -> Option<(u64, u64)> {
    std::mem::replace(
        &mut *storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        armed,
    )
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The one title's id and run, as the device's `titles:list` reads it.
fn title(driven: &mut Driven) -> Result<(Value, String), String> {
    let listed = driven
        .call(
            CallKind::Query,
            "titles:list",
            &Value::Object(Object::new()),
        )?
        .ok_or("titles:list did not settle")?;
    let [row] = listed.as_array().ok_or("titles:list held no array")? else {
        return Err("titles:list did not hold one title".to_owned());
    };
    let id = row.get("_id").ok_or("a title without an id")?.clone();
    let run = row
        .get("run")
        .and_then(Value::as_str)
        .ok_or("a title without a run")?;
    Ok((id, run.to_owned()))
}

/// What one device's call came to.
struct Called {
    began: u64,
    taken: bool,
    stood: bool,
    /// The call's answer: `returned`, or the code it failed with.
    answer: String,
    /// Whether the patch landed: the title's run reads the call's.
    patched: bool,
}

fn called(pack: &str, dir: &Path, armed: Option<u64>) -> Result<Called, String> {
    let (mut driven, root) = Driven::prepared(pack, None, &dir.join("caught"), false, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    driven.drive(vec![CoreInput::Jobs { local: true }])?;
    driven.call(
        CallKind::Mutation,
        "titles:seed",
        &object(&[
            ("run", Value::String("before".to_owned())),
            ("n", Value::Float64(0.0)),
            ("title", Value::String("caught".to_owned())),
        ]),
    )?;
    let (id, _) = title(&mut driven)?;
    let call = driven.next_call();
    let before = storage::TRANSACTIONS.load(Ordering::Relaxed);
    arm(armed.map(|skip| (skip, 1)));
    let turned = driven.once(vec![CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            "titles:caught",
            &object(&[("id", id), ("run", Value::String("after".to_owned()))]),
        ),
    }]);
    let began = storage::TRANSACTIONS.load(Ordering::Relaxed) - before;
    let taken = arm(None).is_none();
    let stood = turned.is_ok() && driven.drive(Vec::new()).is_ok();
    let answer = match driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => "returned".to_owned(),
        Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => {
            failure.code.unwrap_or_else(|| "uncoded".to_owned())
        }
        Some(_) => "answered".to_owned(),
        None => "unanswered".to_owned(),
    };
    let patched = stood && title(&mut driven)?.1 == "after";
    Ok(Called {
        began,
        taken,
        stood,
        answer,
        patched,
    })
}

fn caught(pack: &str, dir: &Path) -> Result<bool, String> {
    let clean = called(pack, dir, None)?;
    if !clean.stood || clean.answer != "returned" || !clean.patched {
        return Err(format!(
            "the call no failure touched answered {} and patched {}",
            clean.answer, clean.patched
        ));
    }
    let (mut stood, mut committed) = (0u64, 0u64);
    for skip in 0..clean.began {
        let one = called(pack, dir, Some(skip))?;
        let wrong = one.stood && one.answer == "returned" && !one.patched;
        println!(
            "caught: transaction {skip} of {} of the call's turn failed once: taken {}, the store stood {}, answered {}, patched {}, returned past the failure {wrong}",
            clean.began, one.taken, one.stood, one.answer, one.patched
        );
        stood += u64::from(one.taken && one.stood);
        committed += u64::from(wrong);
    }
    println!(
        "{}",
        super::gate(
            "caught: a mutation whose handler caught a failed read".to_owned(),
            "returned unpatched",
            "devices",
            (stood, stood),
            (committed, committed),
            "= 0",
            committed == 0
        )
    );
    Ok(committed == 0)
}

/// `caught <pack> [dir]`.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale caught <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("caught-scale"),
        std::path::PathBuf::from,
    );
    let measured = caught(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("caught: {error}");
            ExitCode::FAILURE
        }
    }
}
