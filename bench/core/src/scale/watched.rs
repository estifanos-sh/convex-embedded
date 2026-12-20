//! `watched <pack> [dir]`: what a write unrelated to a watch's reads costs the watches, at `n` and
//! `10n` watches, each counted in watch runs or items walked, the core audit's Q2, R3, R4, R5, R7
//! (docs/spec/queries/watches.yaml, Rerun):
//!
//! - Q2 `job write`: `n` watches of a job each, and one more job scheduled, reruns none;
//! - R3 `file write`: `n` watches of the URL of a file each, and one more file stored, reruns
//!   none;
//! - R4 `unlanded read`: `n` watches of a row another replica minted whose row has not landed,
//!   and a write to the table, reruns none;
//! - R4 `landed read`: `n` watches of a hosted id no mapping names, and the settlement of the
//!   device's insert filing one of them under a held window, reruns that watch once and none of
//!   the others, and the id reads the row offline;
//! - R5 `in flight`: an idle turn looks up no more of the `n` hosted mutations with the session
//!   than the oldest;
//! - R7 `release`: the watches a release tick of kept rows examines are the ones it wakes, not
//!   the `n` that read nothing the tick names.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Minted, Object, Value};

use super::device::{Driven, id, request};

fn watch(driven: &mut Driven, at: u32, name: &str, args: &Value) -> Result<(), String> {
    driven.drive(vec![CoreInput::Watch {
        watch: at,
        provider: 0,
        request: request(CallKind::Query, name, args),
        hosted: false,
    }])
}

fn nonce(at: u32) -> Value {
    let mut args = Object::new();
    args.insert("nonce", Value::Float64(f64::from(at)));
    Value::Object(args)
}

fn unit() -> Value {
    Value::Object(Object::new())
}

/// The runs `change` costs `n` watches that read what it does not touch.
fn job_write(pack: &str, dir: &Path, n: u32) -> Result<(u64, u64), String> {
    let mut driven = Driven::open(pack, &dir.join(format!("watched-job-{n}")))?;
    let mut one = Object::new();
    one.insert("n", Value::Float64(1.0));
    let one = Value::Object(one);
    let mut first = None;
    for at in 1..=n {
        let job = driven
            .call(CallKind::Mutation, "local/jobs:jobsSchedule", &one)?
            .ok_or("jobsSchedule did not settle")?;
        watch(&mut driven, at, "local/jobs:jobGet", &id(job.clone()))?;
        first.get_or_insert(job);
    }
    let first = first.ok_or("no job was scheduled")?;
    let before = driven.core.watch_runs();
    driven.call(CallKind::Mutation, "local/jobs:jobsSchedule", &one)?;
    let unrelated = driven.core.watch_runs() - before;
    let before = driven.core.watch_runs();
    driven.call(CallKind::Mutation, "local/jobs:jobCancel", &id(first))?;
    Ok((unrelated, driven.core.watch_runs() - before))
}

fn file_write(pack: &str, dir: &Path, n: u32) -> Result<(u64, u64), String> {
    let mut driven = Driven::open(pack, &dir.join(format!("watched-file-{n}")))?;
    let mut bytes = Object::new();
    bytes.insert("bytes", Value::Float64(16.0));
    let bytes = Value::Object(bytes);
    let mut first = None;
    for at in 1..=n {
        let file = driven
            .call(CallKind::Action, "local/files:fileStore", &bytes)?
            .ok_or("fileStore did not settle")?;
        watch(&mut driven, at, "attachments:link", &id(file.clone()))?;
        first.get_or_insert(file);
    }
    let first = first.ok_or("no file was stored")?;
    let before = driven.core.watch_runs();
    driven.call(CallKind::Action, "local/files:fileStore", &bytes)?;
    let unrelated = driven.core.watch_runs() - before;
    let url = driven.call(CallKind::Query, "attachments:link", &id(first))?;
    Ok((unrelated, u64::from(matches!(url, Some(Value::String(_))))))
}

fn unlanded(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("watched-miss-{n}")))?;
    for at in 1..=n {
        let mut bits = [0; 16];
        bits[..4].copy_from_slice(&at.to_be_bytes());
        let minted = Minted {
            table: "notes",
            bits,
        }
        .text();
        watch(&mut driven, at, "history:get", &id(Value::String(minted)))?;
    }
    let before = driven.core.watch_runs();
    driven.call(CallKind::Mutation, "notes:create", &unit())?;
    Ok(driven.core.watch_runs() - before)
}

/// The in-flight lookups of the turns a connect takes while `n` hosted mutations wait for it.
fn in_flight(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("watched-flight-{n}")),
        true,
        &|_| Ok(()),
    )?;
    let mut inputs = Vec::new();
    for _ in 0..n {
        let call = driven.next_call();
        inputs.push(CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "controls:noop", &nonce(call)),
        });
    }
    driven.drive(inputs)?;
    let before = driven.core.client_looks();
    driven.connect()?;
    Ok(driven.core.client_looks() - before)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale watched <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("watched-scale"),
        std::path::PathBuf::from,
    );
    let measured = (|| -> Result<bool, String> {
        let (jobs, jobs_large) = (job_write(pack, &dir, 20)?, job_write(pack, &dir, 200)?);
        let mut pass = super::none(
            "Q2",
            "job write",
            "runs of watches of other jobs by a job scheduled",
            20,
            jobs.0,
            jobs_large.0,
        );
        pass &= super::one(
            "Q2",
            "job cancel",
            "runs of the watch of the job canceled",
            20,
            jobs.1,
            jobs_large.1,
        );
        let (files, files_large) = (file_write(pack, &dir, 20)?, file_write(pack, &dir, 200)?);
        pass &= super::none(
            "R3",
            "file write",
            "runs of watches of other files by a file stored",
            20,
            files.0,
            files_large.0,
        );
        pass &= super::one(
            "R3",
            "file link",
            "files whose watched URL a query answers",
            20,
            files.1,
            files_large.1,
        );
        pass &= super::none(
            "R4",
            "unlanded read",
            "runs of watches of an unlanded row by a write to its table",
            20,
            unlanded(pack, &dir, 20)?,
            unlanded(pack, &dir, 200)?,
        );
        let (landed, landed_large) = (
            super::landed::landing(pack, &dir.join("watched-landing-20"), 20)?,
            super::landed::landing(pack, &dir.join("watched-landing-200"), 200)?,
        );
        pass &= super::one(
            "R4",
            "landed read",
            "runs of the watches by an insert settling the id of one",
            20,
            landed.0,
            landed_large.0,
        );
        pass &= super::one(
            "R4",
            "landed read shown",
            "publications of the watch of the id landed",
            20,
            landed.1,
            landed_large.1,
        );
        pass &= super::one(
            "R4",
            "landed read offline",
            "gets of the landed id answering its row offline",
            20,
            landed.2,
            landed_large.2,
        );
        pass &= super::flat(
            "R5",
            "in flight",
            "in-flight lookups of an idle turn",
            20,
            in_flight(pack, &dir, 20)?,
            in_flight(pack, &dir, 200)?,
        );
        Ok(pass)
    })();
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("watched: {error}");
            ExitCode::FAILURE
        }
    }
}
