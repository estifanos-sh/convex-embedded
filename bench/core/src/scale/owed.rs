//! `owed <pack> [dir]`: a scheduled job's turns the platform fails once end nothing and lose
//! nothing (docs/spec/storage/end.md, Failed; docs/spec/runtime/kernel.yaml, Leased). The job
//! `local/jobs:jobsOverwrite` schedules at once overwrites the one row under its key: where a
//! device holds two it throws at its `unique` read and is settled `failed` with that error, and
//! where it holds one it commits. The gate first counts the transactions the job's turns begin,
//! then fails each of them once, a fresh device a transaction: at every one the store stands, and
//! the job reads as the job no failure touched reads, its state and its error both, the run a
//! failed read ended run again; or, where the failure refused the call that schedules it, was
//! never scheduled.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use binding::{CallKind, CoreAnswer, CoreInput};
use storage::{EmbeddedStore, Order, ScheduledState, Walk};

use super::device::{Driven, now, request, watch_args};
use super::driver::SIGNED_OUT;

const RUN: &str = "owed";

/// What one device's job came to.
struct Device {
    /// The transactions the call that schedules the job, and the job's own turns, began.
    began: u64,
    /// Whether the failure the gate armed was taken.
    failed: bool,
    /// Whether the call that schedules the job answered.
    called: bool,
    /// Whether the store stood: no turn answered that it had failed.
    stood: bool,
    jobs: Vec<(ScheduledState, Option<String>)>,
}

fn arm(armed: Option<(u64, u64)>) -> Option<(u64, u64)> {
    std::mem::replace(
        &mut *storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        armed,
    )
}

/// A device of `rows` rows under the job's key, the transaction `armed` skips to failed once.
fn device(
    pack: &str,
    dir: &Path,
    rows: usize,
    armed: Option<(u64, u64)>,
) -> Result<Device, String> {
    let path = dir.join("owed-job");
    let mut driven = Driven::open(pack, &path)?;
    let row = watch_args(RUN, &[("from", 0.0), ("count", 1.0), ("bytes", 8.0)]);
    for _ in 0..rows {
        driven.call(CallKind::Mutation, "local/shapes:insert", &row)?;
    }
    let before = storage::TRANSACTIONS.load(Ordering::Relaxed);
    arm(armed);
    let call = driven.next_call();
    let stood = driven
        .drive(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "local/jobs:jobsOverwrite",
                &watch_args(RUN, &[("n", 0.0)]),
            ),
        }])
        .is_ok();
    let failed = arm(None).is_none();
    let began = storage::TRANSACTIONS.load(Ordering::Relaxed) - before;
    let called = matches!(driven.settled(call), Some(CoreAnswer::Returned { .. }));
    let step = driven.step + 1;
    drop(driven);
    let db = path.join("device.db").to_string_lossy().into_owned();
    let store = EmbeddedStore::open(&db, "", SIGNED_OUT, [9; 32], crate::KEY, now(step))
        .map_err(|error| error.to_string())?;
    let jobs = store
        .schedule()
        .page(&Walk {
            created: true,
            order: Order::Asc,
            time: None,
            id: None,
            inclusive: true,
            limit: 8,
        })
        .map_err(|error| error.to_string())?;
    Ok(Device {
        began,
        failed,
        called,
        stood,
        jobs: jobs.into_iter().map(|job| (job.state, job.error)).collect(),
    })
}

/// The job of a device of `rows` rows, which reads `settled` where no failure touches it.
fn law(pack: &str, dir: &Path, rows: usize, settled: ScheduledState) -> Result<bool, String> {
    let name = if settled == ScheduledState::Failed {
        "throwing"
    } else {
        "committing"
    };
    let clean = device(pack, dir, rows, None)?;
    if !matches!(clean.jobs.as_slice(), [(state, _)] if *state == settled) || !clean.called {
        return Err(format!("the {name} job no failure touched read otherwise"));
    }
    let (mut ended, mut unsettled, mut untaken) = (0, 0, 0);
    for skip in 0..clean.began {
        let one = device(pack, dir, rows, Some((skip, 1)))?;
        let settled = if one.jobs.is_empty() {
            !one.called
        } else {
            one.jobs == clean.jobs
        };
        println!(
            "owed: a {name} job, transaction {skip} of {} failed once: taken {}, called {}, the store stood {}, jobs {}, settled {settled}",
            clean.began,
            one.failed,
            one.called,
            one.stood,
            one.jobs.len(),
        );
        ended += u64::from(!one.stood);
        unsettled += u64::from(one.stood && !settled);
        untaken += u64::from(!one.failed);
    }
    let lost = ended + unsettled + untaken;
    println!(
        "{}",
        super::gate(
            format!("owed: a {name} job's turns, each transaction failed once"),
            "lost",
            "devices",
            (clean.began, clean.began),
            (lost, lost),
            "= 0",
            lost == 0
        )
    );
    println!(
        "owed: a {name} job, of {} transactions failed once, a device each: the store ended at {ended}, the job read neither as the untouched job nor unscheduled at {unsettled}, the failure was not taken at {untaken}",
        clean.began
    );
    Ok(lost == 0)
}

fn laws(pack: &str, dir: &Path) -> Result<bool, String> {
    let thrown = law(pack, dir, 2, ScheduledState::Failed)?;
    let committed = law(pack, dir, 1, ScheduledState::Complete)?;
    Ok(thrown && committed)
}

/// `owed <pack> [dir]`: the owed laws alone.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale owed <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("owed-scale"),
        std::path::PathBuf::from,
    );
    let measured = laws(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("owed: {error}");
            ExitCode::FAILURE
        }
    }
}
