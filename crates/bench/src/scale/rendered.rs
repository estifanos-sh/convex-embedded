//! `rendered <pack> [dir]`: how many times a keystroke into a row's collaborative title renders a
//! collaborative field, at `n` and `10n` keystrokes, the core driven as a host drives it over the
//! bench application's pack with a deployment that never answers. The sheet's title is written by
//! `structured:retitle` a scalar at a time while three watches read its row: `snapshot` (its
//! title and body, as an editor), `outline` (its body alone, from the whole row) and `listing`
//! (its title, as a list of documents). A keystroke moves one field's version, so it renders
//! that field once, whoever reads it (docs/spec/storage/fields/cost.md, Rendered).
//!
//! Each reader's share is printed beside the gate: the renders, allocations, store operations and
//! wall time per keystroke with no watch open, and with each watch alone.

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{request, Driven};
use crate::HEAP;

const RUN: &str = "r";

const WATCHES: [&str; 3] = [
    "structured:snapshot",
    "structured:outline",
    "structured:listing",
];

fn run_args() -> Value {
    let mut args = Object::new();
    args.insert("run", Value::String(RUN.to_owned()));
    Value::Object(args)
}

fn retitle(at: u32) -> Value {
    let mut args = Object::new();
    args.insert("run", Value::String(RUN.to_owned()));
    args.insert("at", Value::Float64(f64::from(at)));
    args.insert("text", Value::String("a".to_owned()));
    Value::Object(args)
}

/// What `keystrokes` keystrokes cost together.
struct Typed {
    renders: u64,
    blocks: u64,
    bytes: u64,
    operations: u64,
    micros: u128,
}

/// Types `keystrokes` scalars into a new sheet's title with `watches` open, after one keystroke
/// that warms them.
fn typed(pack: &str, dir: &Path, watches: &[&str], keystrokes: u32) -> Result<Typed, String> {
    let mut driven = Driven::open(pack, dir)?;
    let mut create = Object::new();
    create.insert("run", Value::String(RUN.to_owned()));
    create.insert("name", Value::String("sheet".to_owned()));
    driven.call(
        CallKind::Mutation,
        "structured:create",
        &Value::Object(create),
    )?;
    let inputs = (1..)
        .zip(watches)
        .map(|(watch, name)| CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, name, &run_args()),
            hosted: false,
        })
        .collect();
    driven.drive(inputs)?;
    driven.call(CallKind::Mutation, "structured:retitle", &retitle(0))?;
    let renders = driven.core.field_renders();
    let operations = driven.core.store_operations();
    let started = Instant::now();
    let (usage, typed) = HEAP.measure(|| {
        for at in 1..=keystrokes {
            driven.call(CallKind::Mutation, "structured:retitle", &retitle(at))?;
        }
        Ok::<(), String>(())
    });
    let micros = started.elapsed().as_micros();
    typed?;
    Ok(Typed {
        renders: driven.core.field_renders() - renders,
        blocks: usage.blocks,
        bytes: usage.allocated,
        operations: driven.core.store_operations() - operations,
        micros,
    })
}

fn per(total: u64, keystrokes: u32) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "counts stay far below 2^52")]
    let per = total as f64 / f64::from(keystrokes);
    per
}

fn share(pack: &str, dir: &Path, label: &str, watches: &[&str], n: u32) -> Result<(), String> {
    let typed = typed(pack, &dir.join(label), watches, n)?;
    println!(
        "rendered {label}: {:.2} renders, {:.0} blocks, {:.0} bytes, {:.1} store operations, {:.1} us per keystroke over {n}",
        per(typed.renders, n),
        per(typed.blocks, n),
        per(typed.bytes, n),
        per(typed.operations, n),
        per(u64::try_from(typed.micros).unwrap_or(u64::MAX), n),
    );
    Ok(())
}

fn gates(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 30;
    share(pack, dir, "no watch", &[], n)?;
    for name in WATCHES {
        share(pack, dir, name, &[name], n)?;
    }
    share(pack, dir, "every watch", &WATCHES, n)?;
    let small = typed(pack, &dir.join("gate-n"), &WATCHES, n)?.renders;
    let large = typed(pack, &dir.join("gate-10n"), &WATCHES, 10 * n)?.renders;
    let pass = small == u64::from(n) && large == u64::from(10 * n);
    println!(
        "{}",
        super::gate(
            "Rendered",
            "renders per keystroke",
            "renders",
            (u64::from(n), u64::from(10 * n)),
            (small, large),
            "= keystrokes",
            pass,
        )
    );
    Ok(pass)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale rendered <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("rendered-harness"),
        std::path::PathBuf::from,
    );
    match gates(pack, &dir) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
