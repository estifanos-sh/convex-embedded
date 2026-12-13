//! `owed <pack> [dir]`: a scheduled job's turns the platform fails once end nothing and lose
//! nothing (docs/spec/storage/end.md, Failed; docs/spec/runtime/kernel.yaml, Leased). A mutation
//! schedules one job at once: `local/shapes:overwrite`, which throws at its `unique` read where the
//! device holds two rows under its key and is settled `failed` with that error;
//! `local/shapes:insert`, which commits one row a run; or the action `local/jobs:jobAct`, which
//! inserts a row and then reads it. The gate first counts the transactions the job's turns begin,
//! then fails each of them once, a fresh device a transaction. A mutation's job reads as the job no
//! failure touched reads, its state, its error and its table's rows, the run a failed read ended
//! run again, so the committing job wrote once; an action's job settles `failed` at its first
//! failure and is never owed, its row written once at most. Then, for every transaction that owed
//! the committing job, the turn that runs it again has each of its transactions failed once: a
//! failure the job's second run takes ends the store, and the turn it ended runs the job no more,
//! so the table holds no row and the job is not complete; a failure another step takes, the
//! expiry's among them, is that step's first, so the store stands and the job runs once, complete
//! with its one row. Either way the host's relaunch over that store, told to run its jobs, reads
//! the job complete and its one row (docs/spec/runtime/kernel.yaml, Broken, Leased). Then an
//! instance that ends under the core while the job's run is owed: the reopened instance runs it
//! once. Last, a host's mutation after a sign-out's read failed once (docs/spec/storage/end.md,
//! Failed): the turn after takes a second sign-out and the mutation, each of its transactions
//! failed once. The sign-out's admission landed in the turn it failed, so a failure before the
//! call's own first transaction is another input's first: the turn traces it and serves on, and the
//! call returns with its row. A failure the call outlives is handed on: the turn that took it owes
//! another and a turn traces the failed read, and the host's next open, calling again, writes one
//! more row (docs/spec/runtime/kernel.yaml, Broken, Owes).

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use storage::{EmbeddedStore, Order, ScheduledState, Walk};
use value::{Object, Value};

use super::device::{Driven, Host, now, remote_options, request, watch_args};
use super::driver::SIGNED_OUT;

const RUN: &str = "owed";
const INSERT: &str = "local/shapes:insert";

/// The arguments of the mutation that inserts one row under the job's key.
fn row() -> Value {
    watch_args(RUN, &[("from", 0.0), ("count", 1.0), ("bytes", 8.0)])
}

/// A job, by the mutation that schedules it at once and the rows under its key before.
struct Case {
    name: &'static str,
    schedules: &'static str,
    rows: usize,
}

const THROWS: Case = Case {
    name: "throwing",
    schedules: "local/jobs:jobsOverwrite",
    rows: 2,
};
const COMMITS: Case = Case {
    name: "committing",
    schedules: "local/jobs:jobsInsert",
    rows: 0,
};
const ACTS: Case = Case {
    name: "action",
    schedules: "local/jobs:jobsAct",
    rows: 0,
};

/// What one device's job came to.
struct Device {
    /// The transactions the turns the gate counted began.
    began: u64,
    /// Whether the failure the gate armed was taken.
    failed: bool,
    /// Whether the call that schedules the job answered.
    called: bool,
    /// Whether the store stood: no turn answered that it had failed.
    stood: bool,
    /// The times the core owed the job's run again.
    owed: u64,
    read: Read,
}

/// What a store reads once its core is gone: its jobs, and the rows the job's table holds.
struct Read {
    jobs: Vec<(ScheduledState, Option<String>)>,
    rows: i64,
}

impl Read {
    fn complete(&self) -> bool {
        matches!(self.jobs.as_slice(), [(ScheduledState::Complete, _)])
    }

    /// Its jobs' states, as Convex names them.
    fn states(&self) -> String {
        let named: Vec<&str> = self
            .jobs
            .iter()
            .map(|(state, _)| match state {
                ScheduledState::Pending => "pending",
                ScheduledState::InProgress { .. } => "inProgress",
                ScheduledState::Complete => "success",
                ScheduledState::Canceled => "canceled",
                ScheduledState::Failed => "failed",
            })
            .collect();
        named.join(", ")
    }
}

fn arm(armed: Option<(u64, u64)>) -> Option<(u64, u64)> {
    std::mem::replace(
        &mut *storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        armed,
    )
}

/// A device over a store at `path` and the root it installed, which runs its jobs.
struct Started {
    driven: Driven,
    path: PathBuf,
    root: String,
}

/// A device holding `case`'s rows, and the call that schedules its job.
fn start(
    pack: &str,
    dir: &Path,
    case: &Case,
) -> Result<(Started, u32, CoreInput<'static>), String> {
    let path = dir.join("owed-job");
    let (mut driven, root) = Driven::prepared(pack, None, &path, false, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root.clone(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let options = remote_options(&root)?;
    let call = driven.next_call();
    driven.drive(vec![
        CoreInput::Jobs { local: true },
        CoreInput::Start { call, options },
    ])?;
    for _ in 0..case.rows {
        driven.call(CallKind::Mutation, INSERT, &row())?;
    }
    kernel::OWED.store(0, Ordering::Relaxed);
    let call = driven.next_call();
    let input = CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            case.schedules,
            &watch_args(RUN, &[("n", 0.0)]),
        ),
    };
    Ok((Started { driven, path, root }, call, input))
}

/// A store the device's core left, and the host that core ran on.
struct Left {
    host: Host,
    path: PathBuf,
    root: String,
    step: u32,
    seed: u8,
}

/// What a host's relaunch does over the store before the store is read.
enum Relaunch {
    Idle,
    /// It tells the core to run its jobs.
    Jobs,
    /// It calls the mutation that inserts one row.
    Insert,
}

/// What the store `left` holds reads as, by a core its host opens over it, as a host's relaunch
/// opens it, after what `relaunch` does: the rows under the job's key that core reads, and the
/// store's jobs once it is gone too.
fn read(left: Left, relaunch: &Relaunch) -> Result<(Left, Read), String> {
    let Left {
        host,
        path,
        root,
        step,
        seed,
    } = left;
    let db = path.join("device.db").to_string_lossy().into_owned();
    let mut fresh = Driven::after(host, &db, false, seed, step + 2)?;
    if let Some(failure) = fresh.install(root.clone(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    match relaunch {
        Relaunch::Idle => {}
        Relaunch::Jobs => {
            let options = remote_options(&root)?;
            let call = fresh.next_call();
            fresh.drive(vec![
                CoreInput::Jobs { local: true },
                CoreInput::Start { call, options },
            ])?;
        }
        Relaunch::Insert => {
            fresh.call(CallKind::Mutation, INSERT, &row())?;
        }
    }
    let rows = rows(&mut fresh)?;
    let step = fresh.step + 8;
    let host = fresh.ended();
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
    let left = Left {
        host,
        path,
        root,
        step,
        seed: seed + 1,
    };
    let jobs = jobs.into_iter().map(|job| (job.state, job.error)).collect();
    Ok((left, Read { jobs, rows }))
}

/// The rows under the job's key, as `driven`'s core reads them.
fn rows(driven: &mut Driven) -> Result<i64, String> {
    let mut paged = Object::new();
    paged.insert("numItems", Value::Float64(8.0));
    paged.insert("cursor", Value::Null);
    let mut args = Object::new();
    args.insert("run", Value::String(RUN.to_owned()));
    args.insert("paginationOpts", Value::Object(paged));
    let page = driven
        .call(CallKind::Query, "local/shapes:page", &Value::Object(args))?
        .ok_or("the rows' page did not settle")?;
    let held = page
        .get("page")
        .and_then(Value::as_array)
        .ok_or("the rows' page held no page")?;
    Ok(i64::try_from(held.len()).unwrap_or(i64::MAX))
}

/// The store `started`'s core leaves as a host's crash ends it.
fn left(started: Started) -> Left {
    let Started { driven, path, root } = started;
    let step = driven.step;
    driven.core.crash();
    Left {
        host: driven.ended(),
        path,
        root,
        step,
        seed: 8,
    }
}

/// What the device's store holds once its core is gone, read by a core never told to run jobs,
/// and the store that core left.
fn held(
    started: Started,
    call: u32,
    (began, failed, stood): (u64, bool, bool),
) -> Result<(Device, Left), String> {
    let Started {
        mut driven,
        path,
        root,
    } = started;
    let called = matches!(driven.settled(call), Some(CoreAnswer::Returned { .. }));
    let owed = kernel::OWED.load(Ordering::Relaxed);
    let (left, read) = read(left(Started { driven, path, root }), &Relaunch::Idle)?;
    let device = Device {
        began,
        failed,
        called,
        stood,
        owed,
        read,
    };
    Ok((device, left))
}

/// A device whose job is `case`'s, the transaction `armed` skips to failed once.
fn device(
    pack: &str,
    dir: &Path,
    case: &Case,
    armed: Option<(u64, u64)>,
) -> Result<Device, String> {
    let (mut started, call, input) = start(pack, dir, case)?;
    let before = storage::TRANSACTIONS.load(Ordering::Relaxed);
    arm(armed);
    let stood = started.driven.drive(vec![input]).is_ok();
    let failed = arm(None).is_none();
    let began = storage::TRANSACTIONS.load(Ordering::Relaxed) - before;
    Ok(held(started, call, (began, failed, stood))?.0)
}

/// A device whose committing job the transaction `skip` failed once is owed its run again, and
/// the call that scheduled it.
fn owing(pack: &str, dir: &Path, skip: u64) -> Result<(Started, u32), String> {
    let (mut started, call, input) = start(pack, dir, &COMMITS)?;
    let driven = &mut started.driven;
    arm(Some((skip, 1)));
    let mut busy = driven.once(vec![input])?;
    while busy && kernel::OWED.load(Ordering::Relaxed) == 0 {
        busy = driven.once(Vec::new())?;
    }
    arm(None);
    if !busy || kernel::OWED.load(Ordering::Relaxed) != 1 {
        return Err(format!("transaction {skip} did not owe the job's run"));
    }
    Ok((started, call))
}

/// A device whose committing job the transaction `skip` failed once owed, the turn that runs the
/// job again then failed once at the transaction `armed` skips to: `began` counts that turn's.
/// Beside it, what its store reads once the host relaunched over it and ran its jobs.
fn again(pack: &str, dir: &Path, skip: u64, armed: Option<u64>) -> Result<(Device, Read), String> {
    let (mut started, call) = owing(pack, dir, skip)?;
    let driven = &mut started.driven;
    let before = storage::TRANSACTIONS.load(Ordering::Relaxed);
    arm(armed.map(|skip| (skip, 1)));
    let turned = driven.once(Vec::new());
    let began = storage::TRANSACTIONS.load(Ordering::Relaxed) - before;
    let failed = arm(None).is_none();
    let stood = turned.is_ok() && driven.drive(Vec::new()).is_ok();
    let (device, left) = held(started, call, (began, failed, stood))?;
    let (_, relaunched) = read(left, &Relaunch::Jobs)?;
    Ok((device, relaunched))
}

/// A device whose committing job the transaction `skip` failed once owed, its instance then
/// ended under the core as a failed sync ends it, before the turn that would run the job again.
fn unopened(pack: &str, dir: &Path, skip: u64) -> Result<Device, String> {
    let (mut started, call) = owing(pack, dir, skip)?;
    started.driven.core.unsynced();
    let before = storage::TRANSACTIONS.load(Ordering::Relaxed);
    let stood = started.driven.drive(Vec::new()).is_ok();
    let began = storage::TRANSACTIONS.load(Ordering::Relaxed) - before;
    Ok(held(started, call, (began, true, stood))?.0)
}

fn lost(name: &str, began: u64, lost: u64) -> bool {
    println!(
        "{}",
        super::gate(
            format!("owed: {name}, each transaction failed once"),
            "lost",
            "devices",
            (began, began),
            (lost, lost),
            "= 0",
            lost == 0
        )
    );
    lost == 0
}

/// A mutation's job, which reads `settled` and leaves `wrote` rows more where no failure touches
/// it: whether it reads so with each transaction failed once, and the transactions that owed it.
fn law(
    pack: &str,
    dir: &Path,
    case: &Case,
    settled: ScheduledState,
    wrote: i64,
) -> Result<(bool, Vec<u64>), String> {
    let name = case.name;
    let clean = device(pack, dir, case, None)?;
    let before = clean.read.rows - wrote;
    if !matches!(clean.read.jobs.as_slice(), [(state, _)] if *state == settled)
        || !clean.called
        || usize::try_from(before) != Ok(case.rows)
        || clean.owed != 0
    {
        return Err(format!("the {name} job no failure touched read otherwise"));
    }
    let (mut ended, mut unsettled, mut untaken) = (0, 0, 0);
    let mut owed = Vec::new();
    for skip in 0..clean.began {
        let one = device(pack, dir, case, Some((skip, 1)))?;
        let settled = if one.read.jobs.is_empty() {
            !one.called && one.read.rows == before
        } else {
            one.read.jobs == clean.read.jobs && one.read.rows == clean.read.rows
        };
        println!(
            "owed: a {name} job, transaction {skip} of {} failed once: taken {}, called {}, the store stood {}, jobs {}, rows {}, owed again {}, settled {settled}",
            clean.began,
            one.failed,
            one.called,
            one.stood,
            one.read.jobs.len(),
            one.read.rows,
            one.owed,
        );
        ended += u64::from(!one.stood);
        unsettled += u64::from(one.stood && !settled);
        untaken += u64::from(!one.failed);
        if one.owed != 0 {
            owed.push(skip);
        }
    }
    let held = lost(
        &format!("a {name} job's turns"),
        clean.began,
        ended + unsettled + untaken,
    );
    println!(
        "owed: a {name} job, of {} transactions failed once, a device each: the store ended at {ended}, the job read neither as the untouched job, its {} rows beside it, nor unscheduled at {unsettled}, the failure was not taken at {untaken}, the job's run was owed again at [{}]",
        clean.began,
        clean.read.rows,
        owed.iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok((held, owed))
}

/// An action's job settles `failed` at its first failure: it is never owed, and its run, which
/// writes a row before it reads, is never run twice.
fn acted(pack: &str, dir: &Path) -> Result<bool, String> {
    let clean = device(pack, dir, &ACTS, None)?;
    if !clean.read.complete() || !clean.called || clean.read.rows != 1 || clean.owed != 0 {
        return Err("the action job no failure touched read otherwise".to_owned());
    }
    let (mut ended, mut unsettled, mut untaken, mut failed) = (0, 0, 0, 0u64);
    for skip in 0..clean.began {
        let one = device(pack, dir, &ACTS, Some((skip, 1)))?;
        let settled = one.owed == 0
            && match one.read.jobs.as_slice() {
                [] => !one.called && one.read.rows == 0,
                [(ScheduledState::Complete, _)] => one.read.rows == 1,
                [(ScheduledState::Failed, _)] => {
                    failed += 1;
                    one.read.rows <= 1
                }
                _ => false,
            };
        println!(
            "owed: an action job, transaction {skip} of {} failed once: taken {}, called {}, the store stood {}, jobs [{}], rows {}, owed again {}, settled {settled}",
            clean.began,
            one.failed,
            one.called,
            one.stood,
            one.read.states(),
            one.read.rows,
            one.owed,
        );
        ended += u64::from(!one.stood);
        unsettled += u64::from(one.stood && !settled);
        untaken += u64::from(!one.failed);
    }
    let held = lost(
        "an action job's turns",
        clean.began,
        ended + unsettled + untaken,
    );
    println!(
        "owed: an action job, of {} transactions failed once, a device each: the store ended at {ended}, the job read neither complete with its row, failed with a row at most, nor unscheduled, or was owed again, at {unsettled}, the failure was not taken at {untaken}, the job settled failed at {failed}",
        clean.began
    );
    if failed == 0 {
        return Err("no failed transaction was the action job's own".to_owned());
    }
    Ok(held)
}

/// The committing job, owed again at each of `owed`'s transactions: the turn that runs it again,
/// each of its transactions failed once, and the host's relaunch after it.
fn twice(pack: &str, dir: &Path, owed: &[u64]) -> Result<bool, String> {
    let (mut devices, mut unkept, mut unrun, mut reran) = (0, 0, 0, 0u64);
    for &skip in owed {
        let (clean, relaunched) = again(pack, dir, skip, None)?;
        if !clean.stood
            || !clean.read.complete()
            || clean.read.rows != 1
            || clean.owed != 1
            || !relaunched.complete()
            || relaunched.rows != 1
        {
            return Err(format!(
                "the job transaction {skip} owed did not commit once in the turn after"
            ));
        }
        for armed in 0..clean.began {
            let (one, relaunched) = again(pack, dir, skip, Some(armed))?;
            let second = one.owed == 2;
            // docs/spec/runtime/kernel.yaml, Broken: only the job's own second failure is the
            // store's; another step's is its first, and the job runs once beside it.
            let kept = if second {
                one.failed && !one.stood && one.read.rows == 0 && !one.read.complete()
            } else {
                one.failed && one.stood && one.read.rows == 1 && one.read.complete()
            };
            let ran = relaunched.rows == 1 && relaunched.complete();
            println!(
                "owed: the job transaction {skip} owed, transaction {armed} of {} of the turn after failed once: taken {}, the store stood {}, the job's second run took it {second}, jobs [{}], rows {}, kept {kept}; relaunched: jobs [{}], rows {}, ran once {ran}",
                clean.began,
                one.failed,
                one.stood,
                one.read.states(),
                one.read.rows,
                relaunched.states(),
                relaunched.rows,
            );
            devices += 1;
            unkept += u64::from(!kept);
            unrun += u64::from(!ran);
            reran += u64::from(second);
        }
    }
    let kept = lost(
        "a committing job owed again, the turn that runs it again",
        devices,
        unkept,
    );
    let ran = lost(
        "a committing job owed again, the relaunch after the turn that ended its store",
        devices,
        unrun,
    );
    println!(
        "owed: of {devices} transactions of the turn after a job was owed, failed once, a device each: the job's second run took the failure at {reran}, another step at {}; the store read otherwise than ended after the job's second failure, or than standing with the job complete and its one row after another step's, at {unkept}; the relaunch read other than the job complete and its one row at {unrun}",
        devices - reran
    );
    if reran == 0 || reran == devices {
        return Err(
            "the failed transactions were not both the second run's and a step's before it"
                .to_owned(),
        );
    }
    Ok(kept && ran)
}

/// The committing job, owed again at each of `owed`'s transactions, its instance ended before
/// the turn that runs it again: the reopened instance runs it once.
fn reopened(pack: &str, dir: &Path, owed: &[u64]) -> Result<bool, String> {
    let mut unrun = 0;
    for &skip in owed {
        let one = unopened(pack, dir, skip)?;
        let ran = one.stood && one.called && one.read.rows == 1 && one.read.complete();
        println!(
            "owed: the job transaction {skip} owed, its instance ended before the turn after: the reopen and its turns began {} transactions, the core stood {}, called {}, jobs [{}], rows {}, owed again {}, ran once {ran}",
            one.began,
            one.stood,
            one.called,
            one.read.states(),
            one.read.rows,
            one.owed,
        );
        unrun += u64::from(!ran);
    }
    let devices = u64::try_from(owed.len()).unwrap_or(u64::MAX);
    Ok(lost(
        "a committing job owed again, its instance ended before the turn that runs it again",
        devices,
        unrun,
    ))
}

/// A provider the device's host arrived with and set, its first null token read again: the read
/// of the token whose null answer signs the provider out.
fn provider(driven: &mut Driven) -> Result<u32, String> {
    let asked = |driven: &Driven| {
        (driven.heard.iter().flatten())
            .filter_map(|effect| match effect {
                CoreEffect::Auth { op, .. } => Some(*op),
                _ => None,
            })
            .next_back()
    };
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Arrive {
        call,
        hosted: false,
    }])?;
    let Some(CoreAnswer::Provider { provider }) = driven.settled(call) else {
        return Err("the arrival numbered no provider".to_owned());
    };
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Auth {
        call,
        provider,
        source: true,
        fresh: true,
    }])?;
    let op = asked(driven).ok_or("the set source asked no token")?;
    driven.drive(vec![sign_out(op)])?;
    asked(driven)
        .filter(|again| *again != op)
        .ok_or_else(|| "a null token was not read again".to_owned())
}

/// The null token that answers the read `op`.
const fn sign_out(op: u32) -> CoreInput<'static> {
    CoreInput::Token {
        op,
        token: None,
        failure: None,
    }
}

/// What the host's call came to.
#[derive(PartialEq)]
enum Answer {
    Returned,
    /// It failed, by this code.
    Failed(Option<String>),
    Unanswered,
}

impl Answer {
    fn named(&self) -> &str {
        match self {
            Self::Returned => "returned",
            Self::Failed(Some(code)) => code,
            Self::Failed(None) => "failed",
            Self::Unanswered => "unanswered",
        }
    }
}

/// What a device came to whose turn took a sign-out and a mutation.
struct Admitted {
    /// The transactions that turn began.
    began: u64,
    /// Whether the failure the gate armed was taken.
    failed: bool,
    /// Whether the store stood: no turn answered that it had failed.
    stood: bool,
    answer: Answer,
    /// Whether the failure was handed on: the store ended, as a second failed read in a turn that
    /// reads again ends it, or the turn that took it owed another and a turn traced the failed
    /// read (docs/spec/runtime/kernel.yaml, Broken, Owes).
    handed: bool,
    /// The rows the host's next open reads, and those it reads once it called the mutation again.
    rows: i64,
    again: i64,
}

/// A device with two providers, each waiting on the token that signs it out: the first one's
/// sign-out has its first transaction failed once, which its turn's admission reads again and
/// the next turn owes; that turn takes the second sign-out and a mutation, the transaction
/// `armed` skips to failed once.
fn admitted(pack: &str, dir: &Path, armed: Option<u64>) -> Result<Admitted, String> {
    let path = dir.join("owed-job");
    let (mut driven, root) = Driven::prepared(pack, None, &path, false, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root.clone(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    driven.heard = Some(Vec::new());
    let first = provider(&mut driven)?;
    let second = provider(&mut driven)?;
    arm(Some((0, 1)));
    let busy = driven.once(vec![sign_out(first)])?;
    if arm(None).is_some() || !busy {
        return Err("the first sign-out's read was not failed once and owed again".to_owned());
    }
    let call = driven.next_call();
    driven.heard = Some(Vec::new());
    let before = storage::TRANSACTIONS.load(Ordering::Relaxed);
    arm(armed.map(|skip| (skip, 1)));
    let turned = driven.once(vec![
        sign_out(second),
        CoreInput::Call {
            call,
            request: request(CallKind::Mutation, INSERT, &row()),
        },
    ]);
    let began = storage::TRANSACTIONS.load(Ordering::Relaxed) - before;
    let failed = arm(None).is_none();
    let busy = turned.as_ref().is_ok_and(|busy| *busy);
    let stood = turned.is_ok() && driven.drive(Vec::new()).is_ok();
    let traced = (driven.heard.iter().flatten())
        .any(|effect| matches!(effect, CoreEffect::Trace { span, .. } if span == "store.read"));
    let answer = match driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => Answer::Returned,
        Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => {
            Answer::Failed(failure.code)
        }
        _ => Answer::Unanswered,
    };
    let (left, ended) = read(left(Started { driven, path, root }), &Relaunch::Idle)?;
    let (_, again) = read(left, &Relaunch::Insert)?;
    Ok(Admitted {
        began,
        failed,
        stood,
        answer,
        handed: !stood || busy && traced,
        rows: ended.rows,
        again: again.rows,
    })
}

/// A host's mutation in the turn after a sign-out's read failed, each of that turn's transactions
/// failed once: the sign-out's admission landed in the turn it failed, so a failure before the
/// call's own first transaction is another input's first, which the turn traces and serves on
/// past: the store stands and the call returns with its row (docs/spec/runtime/kernel.yaml,
/// Broken). At every one the call is answered, its row written exactly where it returned, and the
/// host's next open writes one more.
fn refused(pack: &str, dir: &Path) -> Result<bool, String> {
    let clean = admitted(pack, dir, None)?;
    if !clean.stood || clean.answer != Answer::Returned || clean.rows != 1 || clean.again != 2 {
        return Err("the mutation no failure touched did not write once".to_owned());
    }
    let mut devices = Vec::new();
    for armed in 0..clean.began {
        devices.push(admitted(pack, dir, Some(armed))?);
    }
    let own = Answer::Failed(Some("EMBEDDED_STORAGE".to_owned()));
    let first = (devices.iter())
        .position(|one| one.stood && one.answer == own)
        .ok_or("no failed transaction was the mutation's own")?;
    if first == 0 {
        return Err("no transaction came before the mutation's own".to_owned());
    }
    let (mut unserved, mut inexact, mut swallowed, mut returned) = (0, 0u64, 0u64, 0u64);
    for (armed, one) in devices.iter().enumerate() {
        let before = armed < first;
        let once = one.failed
            && one.again == one.rows + 1
            && match one.answer {
                Answer::Returned => one.rows == 1,
                Answer::Failed(_) => one.rows == 0,
                Answer::Unanswered => false,
            };
        let served = one.stood && one.answer == Answer::Returned && one.rows == 1;
        let past = one.failed && one.answer == Answer::Returned;
        println!(
            "owed: a mutation in the turn after a sign-out's read failed, transaction {armed} of {} failed once: before the mutation's own {before}, taken {}, the store stood {}, answered {}, rows {}, rows once called again {}, exactly once {once}, served {served}, handed on {}",
            clean.began,
            one.failed,
            one.stood,
            one.answer.named(),
            one.rows,
            one.again,
            one.handed,
        );
        unserved += u64::from(before && !served);
        inexact += u64::from(!once);
        returned += u64::from(past);
        swallowed += u64::from(past && !one.handed);
    }
    let started = u64::try_from(first).unwrap_or(u64::MAX);
    println!(
        "{}",
        super::gate(
            "owed: a mutation behind another input's first failed read in its turn".to_owned(),
            "not served",
            "devices",
            (started, started),
            (unserved, unserved),
            "= 0",
            unserved == 0
        )
    );
    // docs/spec/runtime/kernel.yaml, Broken, Owes
    println!(
        "{}",
        super::gate(
            "owed: a failed read the call outlived, in a turn that takes a sign-out and a mutation"
                .to_owned(),
            "not handed on",
            "devices",
            (returned, returned),
            (swallowed, swallowed),
            "= 0",
            swallowed == 0
        )
    );
    let exact = lost(
        "a mutation in the turn after a sign-out's read failed",
        clean.began,
        inexact,
    );
    println!(
        "owed: of {} transactions of the turn that takes a sign-out and a mutation after a sign-out's read failed, a device each: {first} came before the mutation's own, and the store did not stand with the mutation returned and its row at {unserved}; the mutation was unanswered, its row not written exactly where it returned, or the next open's call did not write one more at {inexact}",
        clean.began
    );
    Ok(unserved == 0 && swallowed == 0 && exact)
}

/// A device over an emptied store at `dir/sub` whose frozen outbox holds one `watch:seed` push and
/// whose pack is already installed with its carry step owed for the next turn.
fn emptied_carry(pack: &str, dir: &Path, sub: &str, seed: &Value) -> Result<Driven, String> {
    let sub_path = dir.join(sub);
    std::fs::remove_dir_all(&sub_path).ok();
    {
        let (mut dev, root) = Driven::prepared(pack, None, &sub_path, false, &|_| Ok(()))?;
        if let Some(failure) = dev.install(root, None, vec![CoreInput::Jobs { local: true }])? {
            return Err(format!("install: {}", failure.message));
        }
        dev.call(CallKind::Mutation, "watch:seed", seed)?;
        dev.core
            .close(now(dev.step + 1))
            .map_err(|error| error.to_string())?;
    }
    let placed = super::device::place(pack, &sub_path.join("laid"))?;
    let schema = super::device::schema(&placed)?;
    let db = sub_path.join("device.db").to_string_lossy().into_owned();
    {
        let store = EmbeddedStore::open_emptied(&db, "", SIGNED_OUT, [19; 32], crate::KEY, now(50))
            .map_err(|error| error.to_string())?;
        store
            .migration()
            .prepare(&schema)
            .map_err(|error| error.to_string())?;
    }
    let mut dev = Driven::after(super::device::Host::default(), &db, false, 20, 100)?;
    let call = dev.next_call();
    let mut inputs = vec![
        CoreInput::Install {
            call,
            root: placed.root,
            files: Vec::new(),
            icu: None,
            key: None,
            cache: None,
        },
        CoreInput::Jobs { local: true },
    ];
    for _ in 0..32 {
        let busy = dev.once(std::mem::take(&mut inputs))?;
        if let Some(answer) = dev.settled(call) {
            return if matches!(answer, CoreAnswer::Done) && busy {
                Ok(dev)
            } else {
                Err("install settled without owing a carry turn".to_owned())
            };
        }
        if !busy {
            break;
        }
    }
    Err("install never settled".to_owned())
}

/// A device holding a replicated write and a barred hosted mutation when its store ends corrupt
/// skips the dead instance's `anchor` to reopen emptied, and when its carry step is refused by an
/// ended store after failing once, the reopened store requeues the push.
fn ended_reconcile(pack: &str, dir: &Path) -> Result<bool, String> {
    let seed = watch_args("r", &[("count", 1.0), ("bytes", 4.0), ("from", 201.0)]);
    let pending = |sub: &str, mut dev: Driven| -> Result<usize, String> {
        let step = dev.step + 2;
        dev.core
            .close(now(step))
            .map_err(|error| error.to_string())?;
        drop(dev);
        let db = dir
            .join(sub)
            .join("device.db")
            .to_string_lossy()
            .into_owned();
        let store = EmbeddedStore::open(&db, "", SIGNED_OUT, [9; 32], crate::KEY, now(step + 2))
            .map_err(|error| error.to_string())?;
        Ok(store
            .remote()
            .pending()
            .read()
            .map_err(|error| error.to_string())?
            .mutations)
    };
    let path = "owed-reconcile";
    let sub_path = dir.join(path);
    std::fs::remove_dir_all(&sub_path).ok();
    let (mut driven, root) = Driven::prepared(pack, None, &sub_path, false, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root, None, vec![CoreInput::Jobs { local: true }])? {
        return Err(format!("install: {}", failure.message));
    }
    driven.call(CallKind::Mutation, "watch:seed", &seed)?;
    let barred = driven.next_call();
    driven.once(vec![CoreInput::Call {
        call: barred,
        request: request(
            CallKind::Mutation,
            "accounts:signOut",
            &Value::Object(Object::new()),
        ),
    }])?;
    driven.core.corrupted();
    let reopened = driven.drive(Vec::new()).is_ok();
    let restored_barred = if reopened { pending(path, driven)? } else { 0 };
    let mut carry_skip = None;
    for skip in 0..12 {
        let sub = format!("owed-reconcile-probe-{skip}");
        let mut probe = emptied_carry(pack, dir, &sub, &seed)?;
        arm(Some((skip, 1)));
        let busy = probe.once(Vec::new()).unwrap_or(false);
        let took = arm(None).is_none();
        if took && busy && probe.drive(Vec::new()).is_ok() && pending(&sub, probe)? == 1 {
            carry_skip = Some(skip);
            break;
        }
    }
    let skip = carry_skip.ok_or("no failed transaction owed the carry step")?;
    let sub2 = "owed-reconcile-unsynced";
    let mut driven2 = emptied_carry(pack, dir, sub2, &seed)?;
    arm(Some((skip, 1)));
    let carry_busy = driven2.once(Vec::new()).is_ok();
    let took = arm(None).is_none();
    driven2.core.unsynced();
    let stood = driven2.drive(Vec::new()).is_ok();
    let requeued = if stood { pending(sub2, driven2)? } else { 0 };
    let ok = reopened && restored_barred == 1 && carry_busy && took && stood && requeued == 1;
    let wrong = u64::from(!ok);
    println!(
        "owed: corrupt reopen past a barred call and an owed carry across unsynced: reopened {reopened} (pending {restored_barred}), carry failed once at {skip} ({took}), stood {stood}, requeued {requeued}"
    );
    println!(
        "{}",
        super::gate(
            "owed: a corrupt reopen skips the dead anchor, and an owed carry survives an ended store"
                .to_owned(),
            "lost",
            "devices",
            (1, 1),
            (wrong, wrong),
            "= 0",
            wrong == 0
        )
    );
    Ok(wrong == 0)
}

fn laws(pack: &str, dir: &Path) -> Result<bool, String> {
    let (thrown, _) = law(pack, dir, &THROWS, ScheduledState::Failed, 0)?;
    let (committed, owed) = law(pack, dir, &COMMITS, ScheduledState::Complete, 1)?;
    if owed.is_empty() {
        return Err("no failed transaction owed the committing job's run".to_owned());
    }
    let acted = acted(pack, dir)?;
    let twice = twice(pack, dir, &owed)?;
    let reopened = reopened(pack, dir, &owed)?;
    let refused = refused(pack, dir)?;
    let closed = closed_receipt(pack, dir)?;
    let receipt = ended_receipt(pack, dir)?;
    let flush = ended_flush(pack, dir)?;
    let reconcile = ended_reconcile(pack, dir)?;
    let owners = owners(pack, dir)?;
    Ok(thrown
        && committed
        && acted
        && twice
        && reopened
        && refused
        && closed
        && receipt
        && flush
        && reconcile
        && owners)
}

/// A leader scope whose ended client's tracked mutation is refused by `Core::close`: the turn
/// that drains the closed core's effects runs `coordinate` -> `Receipts::write` on the closed
/// store, which must neither fail the core nor force `Busy`
/// (docs/spec/storage/close.md, Steps, Terminal, Drained).
fn closed_receipt(pack: &str, dir: &Path) -> Result<bool, String> {
    let path = dir.join("owed-closed-receipt");
    let mut driven = Driven::open(pack, &path)?;
    let attach = driven.next_call();
    driven.drive(vec![CoreInput::Attach {
        call: attach,
        worker: "w".to_owned(),
        client: "c".to_owned(),
        generation: 1,
        hosted: false,
        carries: true,
        held: false,
        reset: false,
        carried: Vec::new(),
    }])?;
    let Some(CoreAnswer::Attached { provider, .. }) = driven.settled(attach) else {
        return Err("the worker did not attach".to_owned());
    };
    let auth = driven.next_call();
    driven.drive(vec![CoreInput::Auth {
        call: auth,
        provider,
        source: true,
        fresh: true,
    }])?;
    let waiting = driven.next_call();
    let mut asked = request(CallKind::Mutation, INSERT, &row());
    asked.stand = binding::Stand::Provider { provider };
    asked.replay = Some(binding::Replay {
        owner: "c".to_owned(),
        mutation_id: "m".to_owned(),
        carried: false,
    });
    driven.drive(vec![
        CoreInput::Call {
            call: waiting,
            request: asked,
        },
        CoreInput::Ended {
            client: "c".to_owned(),
        },
    ])?;
    let closed = driven.core.close(now(driven.step + 1)).is_ok();
    let mut terminal_busy = true;
    let mut stood = if let Ok(busy) = driven.once(Vec::new()) {
        terminal_busy = busy;
        true
    } else {
        false
    };
    let after = if let Ok(busy) = driven.once(Vec::new()) {
        !busy
    } else {
        stood = false;
        false
    };
    let settled_waiting = matches!(
        driven.settled(waiting),
        Some(CoreAnswer::Failed { failure }) if failure.code.as_deref() == Some("EMBEDDED_CLOSED")
    );
    let ok = stood && closed && settled_waiting && !terminal_busy && after;
    let wrong = u64::from(!ok);
    println!(
        "owed: a receipt refused by a closed store at terminal close: stood {stood}, close done {closed}, waiting settled {settled_waiting}, terminal busy {terminal_busy}, idle after {after}"
    );
    println!(
        "{}",
        super::gate(
            "owed: a receipt refused by a closed store at terminal close".to_owned(),
            "failed or busy",
            "devices",
            (1, 1),
            (wrong, wrong),
            "= 0",
            wrong == 0
        )
    );
    Ok(wrong == 0)
}

/// A leader scope's `Keep` receipt refused by an ended store before reopen, fresh or owed once:
/// the reopened store writes it and prunes the owner's earlier receipt
/// (docs/spec/runtime/kernel.yaml, Fenced, Reopened).
fn ended_receipt(pack: &str, dir: &Path) -> Result<bool, String> {
    let mut dropped = 0u64;
    for owed_first in [false, true] {
        let path = dir.join(format!("owed-ended-receipt-{owed_first}"));
        std::fs::remove_dir_all(&path).ok();
        let mut driven = Driven::open(pack, &path)?;
        let attach = driven.next_call();
        driven.drive(vec![CoreInput::Attach {
            call: attach,
            worker: "w".to_owned(),
            client: "c".to_owned(),
            generation: 1,
            hosted: false,
            carries: true,
            held: false,
            reset: false,
            carried: Vec::new(),
        }])?;
        let Some(CoreAnswer::Attached { provider, .. }) = driven.settled(attach) else {
            return Err("the worker did not attach".to_owned());
        };
        let tracked = driven.next_call();
        let mut asked = request(CallKind::Mutation, INSERT, &row());
        asked.stand = binding::Stand::Provider { provider };
        asked.replay = Some(binding::Replay {
            owner: "c".to_owned(),
            mutation_id: "m".to_owned(),
            carried: false,
        });
        driven.drive(vec![CoreInput::Call {
            call: tracked,
            request: asked,
        }])?;
        if !matches!(driven.settled(tracked), Some(CoreAnswer::Returned { .. })) {
            return Err("the tracked mutation did not commit".to_owned());
        }
        let keep = || CoreInput::Keep {
            client: "c".to_owned(),
            mutation_ids: Vec::new(),
        };
        let stood = if owed_first {
            arm(Some((0, 1)));
            let busy = driven.once(vec![keep()])?;
            let took = arm(None).is_none();
            if !took || !busy {
                return Err("the receipt's first write was not failed once".to_owned());
            }
            driven.core.unsynced();
            driven.drive(Vec::new()).is_ok()
        } else {
            driven.core.unsynced();
            driven.drive(vec![keep()]).is_ok()
        };
        let db = path.join("device.db").to_string_lossy().into_owned();
        let step = driven.step + 2;
        driven
            .core
            .close(now(step))
            .map_err(|error| error.to_string())?;
        drop(driven);
        let store = EmbeddedStore::open(&db, "", SIGNED_OUT, [9; 32], crate::KEY, now(step + 2))
            .map_err(|error| error.to_string())?;
        let owners = store
            .mutation()
            .receipt()
            .owners()
            .map_err(|error| error.to_string())?;
        let kept = stood && owners.is_empty();
        let listed = owners.join(",");
        println!(
            "owed: a receipt refused by an ended store (owed first {owed_first}): stood {stood}, owners [{listed}], pruned {kept}"
        );
        dropped += u64::from(!kept);
    }
    println!(
        "{}",
        super::gate(
            "owed: a receipt refused by an ended store before reopen".to_owned(),
            "lost",
            "devices",
            (2, 2),
            (dropped, dropped),
            "= 0",
            dropped == 0
        )
    );
    Ok(dropped == 0)
}

/// A client whose first call meets an ended store while a sleeping action holds the reopen halted:
/// `outbox.flush` is refused at enter on the ended store without failing the core, and once the
/// action wakes and the store reopens, the call has settled and the reopened store serves on.
fn ended_flush(pack: &str, dir: &Path) -> Result<bool, String> {
    let path = dir.join("owed-flush");
    std::fs::remove_dir_all(&path).ok();
    let mut driven = Driven::open(pack, &path)?;
    let arrive = driven.next_call();
    driven.drive(vec![CoreInput::Arrive {
        call: arrive,
        hosted: false,
    }])?;
    let Some(CoreAnswer::Provider { provider }) = driven.settled(arrive) else {
        return Err("the arrival numbered no provider".to_owned());
    };
    let mut sleep = Object::new();
    sleep.insert("ms", Value::Float64(50.0));
    let sleeper = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call: sleeper,
        request: request(
            CallKind::Action,
            "local/linear:sleeper",
            &Value::Object(sleep),
        ),
    }])?;
    driven.core.unsynced();
    let met = driven.next_call();
    let mut asked = request(CallKind::Mutation, INSERT, &row());
    asked.stand = binding::Stand::Provider { provider };
    let mut stood = driven
        .drive(vec![CoreInput::Call {
            call: met,
            request: asked,
        }])
        .is_ok();
    driven.step += 100;
    stood = stood && driven.drive(Vec::new()).is_ok();
    let settled = matches!(
        driven.settled(met),
        Some(CoreAnswer::Failed { failure })
            if failure.code.as_deref() == Some("EMBEDDED_STORE_ENDED")
    );
    let wrote = stood
        && driven.call(CallKind::Mutation, INSERT, &row()).is_ok()
        && rows(&mut driven).ok() == Some(1);
    let ok = stood && settled && wrote;
    let wrong = u64::from(!ok);
    println!(
        "owed: outbox.flush refused by an ended store while halted for a sleeping action: stood {stood}, call settled {settled}, reopened store wrote {wrote}"
    );
    println!(
        "{}",
        super::gate(
            "owed: an outbox flush refused by an ended store before reopen".to_owned(),
            "lost",
            "devices",
            (1, 1),
            (wrong, wrong),
            "= 0",
            wrong == 0
        )
    );
    Ok(wrong == 0)
}

/// A read the platform fails once under a call a host asked (docs/spec/storage/end.md, Failed):
/// that call fails `EMBEDDED_STORAGE`, nothing is written in its place, the store serves on and
/// the next call reads again. One device a class: a host's query and a sealed file's name.
fn owners(pack: &str, dir: &Path) -> Result<bool, String> {
    let read = owner_read(pack, dir)?;
    let named = owner_name(pack, dir)?;
    let fenced = owner_fence(pack, dir)?;
    Ok(read && named && fenced)
}

fn owned(name: &str, devices: u64, wrong: u64) -> bool {
    println!(
        "{}",
        super::gate(
            format!(
                "owed: {name}, its read failed once: answered other than EMBEDDED_STORAGE, the store did not serve on, or the next call did not read again"
            ),
            "wrong",
            "devices",
            (devices, devices),
            (wrong, wrong),
            "= 0",
            wrong == 0
        )
    );
    wrong == 0
}

/// Whether `answer` is the failure storage/end.md, Failed gives a call whose read failed: the
/// call's own, or thrown into an action's handler that did not catch it.
fn unread(answer: Option<&CoreAnswer>) -> bool {
    matches!(answer, Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) if failure.code.as_deref() == Some("EMBEDDED_STORAGE"))
}

/// A host's `local/shapes:point` whose first transaction fails once.
fn owner_read(pack: &str, dir: &Path) -> Result<bool, String> {
    let path = dir.join("owed-owner-read");
    std::fs::remove_dir_all(&path).ok();
    let mut driven = Driven::open(pack, &path)?;
    driven.call(CallKind::Mutation, INSERT, &row())?;
    let mut args = Object::new();
    args.insert("run", Value::String(RUN.to_owned()));
    args.insert("n", Value::Float64(0.0));
    let asked = Value::Object(args);
    arm(Some((0, 1)));
    let call = driven.next_call();
    let stood = driven
        .drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Query, "local/shapes:point", &asked),
        }])
        .is_ok();
    let took = arm(None).is_none();
    let answer = driven.settled(call);
    let answered =
        !took || unread(answer.as_ref()) || matches!(answer, Some(CoreAnswer::Returned { .. }));
    let again = driven
        .call(CallKind::Query, "local/shapes:point", &asked)?
        .is_some();
    println!(
        "owed: a host read, its first transaction failed once: taken {took}, answered as Failed says {answered}, the store stood {stood}, the next ask read again {again}"
    );
    Ok(owned(
        "a host read",
        1,
        u64::from(!(answered && stood && again)),
    ))
}

/// A host's fence whose turn has one transaction failed, a fresh device for each of the first
/// `FENCED`. Where the failure is the fence's own, the fence answers it, and the turn neither
/// traces it as the device's `store.read` nor lets it count toward ending the store
/// (docs/spec/runtime/kernel.yaml, Broken).
fn owner_fence(pack: &str, dir: &Path) -> Result<bool, String> {
    const FENCED: u64 = 8;
    let (mut answered, mut wrong) = (0, 0);
    for skip in 0..FENCED {
        let path = dir.join(format!("owed-owner-fence-{skip}"));
        std::fs::remove_dir_all(&path).ok();
        let mut driven = Driven::open(pack, &path)?;
        driven.heard = Some(Vec::new());
        let call = driven.next_call();
        arm(Some((skip, 1)));
        let stood = driven
            .drive(vec![CoreInput::Fence {
                call,
                floor: None,
                leader: "leader".to_owned(),
            }])
            .is_ok();
        arm(None);
        if !unread(driven.settled(call).as_ref()) {
            continue;
        }
        answered += 1;
        let traced = driven.heard.iter().flatten().any(
            |effect| matches!(effect, binding::CoreEffect::Trace { span, .. } if span == "store.read"),
        );
        wrong += u64::from(traced || !stood);
    }
    println!(
        "owed: of {FENCED} transactions of a fence's turn, failed once, a device each: the fence answered EMBEDDED_STORAGE at {answered}, and of those the turn traced it as the store's own or did not stand at {wrong}"
    );
    Ok(owned("a host's fence", FENCED, wrong) && answered > 0)
}

/// A sealed file's name whose store step fails once.
fn owner_name(pack: &str, dir: &Path) -> Result<bool, String> {
    let path = dir.join("owed-owner-name");
    std::fs::remove_dir_all(&path).ok();
    let mut driven = Driven::open(pack, &path)?;
    let attached = |n: f64| {
        let mut bytes = Object::new();
        bytes.insert("bytes", Value::Bytes(b"owed-name".to_vec()));
        bytes.insert("run", Value::String(RUN.to_owned()));
        bytes.insert("n", Value::Float64(n));
        Value::Object(bytes)
    };
    arm(Some((0, 1)));
    let call = driven.next_call();
    let stood = driven
        .drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Action, "local/files:fileAttached", &attached(0.0)),
        }])
        .is_ok();
    let took = arm(None).is_none();
    let answer = driven.settled(call);
    let answered = unread(answer.as_ref()) || matches!(answer, Some(CoreAnswer::Returned { .. }));
    let again = driven
        .call(CallKind::Action, "local/files:fileAttached", &attached(1.0))?
        .is_some();
    println!(
        "owed: a sealed name, its store step failed once: taken {took}, answered as Failed says {answered}, the store stood {stood}, the next name landed {again}"
    );
    Ok(owned(
        "a sealed name",
        1,
        u64::from(!(answered && stood && again)),
    ))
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
