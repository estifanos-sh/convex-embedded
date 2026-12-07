//! S13 (docs/spec/mutations/nested.yaml, Rollback): `rolls` cycles of a caught nested throw
//! followed by a write of the caller's, counted in the bytes the run holds at its peak, which
//! may grow by under a byte a cycle: a rewound outermost call leaves no undo log behind.

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use value::{Object, Value};

use super::device::Driven;
use crate::HEAP;

fn called(driven: &mut Driven, name: &str, args: Object) -> Result<(), String> {
    driven
        .call(CallKind::Mutation, name, &Value::Object(args))?
        .map(|_| ())
        .ok_or_else(|| format!("{name} did not settle"))
}

fn peak(pack: &str, dir: &Path, cycles: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("rolled-{cycles}")))?;
    let mut args = Object::new();
    args.insert("run", Value::String("rolled".to_owned()));
    args.insert("from", Value::Float64(0.0));
    args.insert("count", Value::Float64(1.0));
    args.insert("body", Value::String("a".to_owned()));
    called(&mut driven, "nests:seed", args)?;
    let mut args = Object::new();
    args.insert("run", Value::String("rolled".to_owned()));
    args.insert("cycles", Value::Float64(f64::from(cycles)));
    let (usage, ran) = HEAP.measure(|| called(&mut driven, "nests:rolls", args));
    ran?;
    Ok(usage.peak)
}

pub(super) fn run(pack: &str, dir: &Path) -> Result<bool, String> {
    // Each cycle's nested call spends its module's context in the index ranges the device meters
    // for its replay (docs/spec/runtime/limits/transactions.yaml, Guarded), tens a cycle: 50
    // cycles stay under Convex's 4,096.
    let calls = 5;
    let (small, large) = (peak(pack, dir, calls)?, peak(pack, dir, 10 * calls)?);
    let pass = large.saturating_sub(small) <= u64::from(9 * calls);
    println!(
        "{}",
        super::gate(
            "S13",
            "rewound undo",
            "peak bytes held",
            (u64::from(calls), u64::from(10 * calls)),
            (small, large),
            "<= 1 B a cycle",
            pass,
        )
    );
    Ok(pass)
}

/// The gate alone: `rolled <pack> [dir]`.
pub(super) fn run_alone(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale rolled <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("rolled-scale"),
        std::path::PathBuf::from,
    );
    let ran = run(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("rolled: {error}");
            ExitCode::FAILURE
        }
    }
}
