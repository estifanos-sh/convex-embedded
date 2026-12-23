//! `sessioned <pack> <socket> [dir]`: Alice creates a note and calls the bench application's
//! `notes:sessioned` on it, which asks Convex Auth's `getSession` with an argument its validator
//! refuses and sets the note's `run` to her user and whether that call was served. Her device runs
//! it first, answering her own session, then the deployment as her push carries it: each refuses
//! the call, as plain Convex's does (docs/spec/sync/auth/partitions.yaml, Principal).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::{World, object};

/// The `run` the device's run returned and the one the deployment's run left on the note.
fn measured(pack: &str, program: &str, dir: &Path) -> Result<[Option<String>; 2], String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let note = world.call(0, CallKind::Mutation, "notes:create", &object(&[]))?;
    let device = match world.call(
        0,
        CallKind::Mutation,
        "notes:sessioned",
        &object(&[("id", note)]),
    )? {
        Value::String(run) => Some(run),
        _ => None,
    };
    let deployment = world
        .socket
        .rows("notes")?
        .first()
        .and_then(|row| row["run"].as_str().map(str::to_owned));
    world.socket.close();
    Ok([device, deployment])
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale sessioned <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || {
            std::env::temp_dir()
                .join("device-harness")
                .join("sessioned")
        },
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let [device, deployment] = match measured {
        Ok(runs) => runs,
        Err(error) => {
            eprintln!("sessioned: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "sessioned {}",
        serde_json::json!({ "device": device, "deployment": deployment })
    );
    let passes = [("device", &device), ("deployment", &deployment)].map(|(side, run)| {
        bench_trace::exact(
            "core session shape",
            &format!("{side} runs of notes:sessioned other than Alice's refusing the call"),
            "runs",
            u64::from(run.as_deref() != Some("alice refused")),
            0,
        )
    });
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
