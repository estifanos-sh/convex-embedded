//! `owed <pack> [dir]`: a scheduled job's settle the platform fails once ends nothing and loses
//! nothing (docs/spec/storage/end.md, Failed; docs/spec/runtime/kernel.yaml, Leased). A device
//! holds two rows under one key, so the job `local/jobs:jobsOverwrite` schedules at once throws
//! at its `unique` read and its lease is settled `failed` by a write of its own. The gate first
//! counts the transactions the job's turns begin, then fails each of them once, a fresh device a
//! transaction: at every one the store stands, and the job reads `failed` or, where the failure
//! refused the call that schedules it, was never scheduled.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use binding::{CallKind, CoreAnswer, CoreInput};
use storage::{EmbeddedStore, Order, ScheduledState, Walk};

use super::device::{Driven, now, request, watch_args};
use super::driver::SIGNED_OUT;

const RUN: &str = "owed";

/// What one device's job came to.
struct Thrown {
    /// The transactions the call that schedules the job, and the job's own turns, began.
    began: u64,
    /// Whether the failure the gate armed was taken.
    failed: bool,
    /// Whether the call that schedules the job answered.
    called: bool,
    /// Whether the store stood: no turn answered that it had failed.
    stood: bool,
    states: Vec<ScheduledState>,
}

fn arm(armed: Option<(u64, u64)>) -> Option<(u64, u64)> {
    std::mem::replace(
        &mut *storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        armed,
    )
}

/// A device whose scheduled job throws, the transaction `armed` skips to failed once.
fn thrown(pack: &str, dir: &Path, armed: Option<(u64, u64)>) -> Result<Thrown, String> {
    let path = dir.join("owed-job");
    let mut driven = Driven::open(pack, &path)?;
    let row = watch_args(RUN, &[("from", 0.0), ("count", 1.0), ("bytes", 8.0)]);
    driven.call(CallKind::Mutation, "local/shapes:insert", &row)?;
    driven.call(CallKind::Mutation, "local/shapes:insert", &row)?;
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
    Ok(Thrown {
        began,
        failed,
        called,
        stood,
        states: jobs.into_iter().map(|job| job.state).collect(),
    })
}

fn laws(pack: &str, dir: &Path) -> Result<bool, String> {
    let clean = thrown(pack, dir, None)?;
    if !matches!(clean.states.as_slice(), [ScheduledState::Failed]) || !clean.called {
        return Err("the job no failure touched did not read failed".to_owned());
    }
    let (mut ended, mut unsettled, mut untaken) = (0, 0, 0);
    for skip in 0..clean.began {
        let one = thrown(pack, dir, Some((skip, 1)))?;
        let settled = match one.states.as_slice() {
            [ScheduledState::Failed] => true,
            [] => !one.called,
            _ => false,
        };
        println!(
            "owed: transaction {skip} of {} failed once: taken {}, called {}, the store stood {}, jobs {}, settled {settled}",
            clean.began,
            one.failed,
            one.called,
            one.stood,
            one.states.len(),
        );
        ended += u64::from(!one.stood);
        unsettled += u64::from(one.stood && !settled);
        untaken += u64::from(!one.failed);
    }
    let lost = ended + unsettled + untaken;
    println!(
        "{}",
        super::gate(
            "owed: a throwing job's turns, each transaction failed once",
            "lost",
            "devices",
            (clean.began, clean.began),
            (lost, lost),
            "= 0",
            lost == 0
        )
    );
    println!(
        "owed: of {} transactions failed once, a device each: the store ended at {ended}, the job read neither failed nor unscheduled at {unsettled}, the failure was not taken at {untaken}",
        clean.began
    );
    Ok(lost == 0)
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
