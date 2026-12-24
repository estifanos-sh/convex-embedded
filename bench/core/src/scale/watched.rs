//! `watched <pack> [dir]`: what a write unrelated to a watch's reads costs the watches, at `n` and
//! `10n` watches, each counted in watch runs or items walked, the core audit's Q2, R3, R4, R5, R7
//! (docs/spec/queries/watches.yaml, Rerun):
//!
//! - Q2 `job write`: `n` watches of a job each, and one more job scheduled, reruns none;
//! - R3 `file write`: `n` watches of the URL of a file each, and one more file stored, reruns
//!   none;
//! - `leases`: two clients' `n` subscribers each of one list of files hold and give up each client's
//!   URLs (docs/spec/queries/watches.yaml, Urls): held once a client, at its first subscriber; one
//!   an edit drops given up once each of the client's subscribers told it was shown or left; and
//!   the rest as its last subscriber closes or it departs. `n` edits queued for two subscribers
//!   cost a debt visited a number told, and none to the one owing nothing as it asks again;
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

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Minted, Object, Value};

use super::device::{Driven, id, request, watch_args};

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

/// A client of the core attached through a worker of its own.
fn attached(driven: &mut Driven, worker: &str) -> Result<u32, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Attach {
        call,
        worker: worker.to_owned(),
        client: worker.to_owned(),
        generation: 1,
        hosted: false,
        carries: false,
        held: false,
        reset: false,
        landed: None,
        carried: Vec::new(),
    }])?;
    match driven.settled(call) {
        Some(CoreAnswer::Attached { provider, .. }) => Ok(provider),
        _ => Err(format!("{worker} attached as no provider")),
    }
}

/// One turn of the lease history.
enum Turn {
    Drive(Vec<CoreInput<'static>>),
    /// The file deleted, which an edit of the list drops.
    Unlink(usize),
}

/// What a turn moved: each `Urls` effect's files held and given up, by their place in the list,
/// and the numbers its publications owe a `shown` of.
type Moved = (Vec<(Vec<usize>, Vec<usize>)>, Vec<u32>);

fn moved(
    driven: &mut Driven,
    names: &[String],
    turn: Turn,
    files: &[Value],
) -> Result<Moved, String> {
    driven.others = Some(Vec::new());
    driven.published = Some(Vec::new());
    match turn {
        Turn::Drive(inputs) => driven.drive(inputs)?,
        Turn::Unlink(at) => {
            let file = files.get(at).ok_or("no such file")?;
            driven.call(CallKind::Mutation, "vaults:unlink", &id(file.clone()))?;
        }
    }
    let places = |urls: &[String]| {
        let mut places: Vec<usize> = urls
            .iter()
            .map(|url| {
                names
                    .iter()
                    .position(|name| name == url)
                    .unwrap_or(usize::MAX)
            })
            .collect();
        places.sort_unstable();
        places
    };
    let urls = driven
        .others
        .take()
        .unwrap_or_default()
        .iter()
        .filter_map(|effect| match effect {
            CoreEffect::Urls { held, released } => Some((places(held), places(released))),
            _ => None,
        })
        .collect();
    let owed = driven
        .published
        .take()
        .unwrap_or_default()
        .iter()
        .filter_map(|publication| publication.owed)
        .collect();
    Ok((urls, owed))
}

/// `count` files stored, each named by a row of the list, and what its URL names it.
fn stored(driven: &mut Driven, count: u32) -> Result<(Vec<Value>, Vec<String>), String> {
    let mut bytes = Object::new();
    bytes.insert("bytes", Value::Float64(16.0));
    let bytes = Value::Object(bytes);
    let (mut files, mut names) = (Vec::new(), Vec::new());
    for at in 0..count {
        let file = driven
            .call(CallKind::Action, "local/files:fileStore", &bytes)?
            .ok_or("fileStore did not settle")?;
        let Value::Object(mut args) = watch_args("leases", &[("n", f64::from(at))]) else {
            return Err("the row's arguments are no object".to_owned());
        };
        args.insert("file", file.clone());
        driven.call(
            CallKind::Mutation,
            "attachments:attach",
            &Value::Object(args),
        )?;
        let Some(Value::String(url)) =
            driven.call(CallKind::Query, "attachments:link", &id(file.clone()))?
        else {
            return Err("a stored file has no URL".to_owned());
        };
        names.push(url.rsplit('/').next().unwrap_or_default().to_owned());
        files.push(file);
    }
    Ok((files, names))
}

const FIRST: u32 = 1;
const SECOND: u32 = 1000;

/// The history: each turn's name, its act and what it moves.
fn history((first, second): (u32, u32), n: u32) -> Vec<(&'static str, Turn, Moved)> {
    let open = |provider: u32, from: u32| {
        let watches = (from..from + n).map(|watch| CoreInput::Watch {
            watch,
            provider,
            request: request(
                CallKind::Query,
                "attachments:urls",
                &watch_args("leases", &[]),
            ),
            hosted: false,
        });
        Turn::Drive(watches.collect())
    };
    let shown = |watches: std::ops::Range<u32>, owed: u32| {
        Turn::Drive(
            watches
                .map(|watch| CoreInput::Shown { watch, owed })
                .collect(),
        )
    };
    let close = |watches: std::ops::Range<u32>| {
        Turn::Drive(watches.map(|watch| CoreInput::Unwatch { watch }).collect())
    };
    let last = FIRST + n - 1;
    let held = |files: &[usize]| (files.to_vec(), Vec::new());
    let given = |files: &[usize]| (Vec::new(), files.to_vec());
    vec![
        (
            "the first client's open",
            open(first, FIRST),
            (vec![held(&[0, 1, 2])], vec![]),
        ),
        (
            "the second's open",
            open(second, SECOND),
            (vec![held(&[0, 1, 2])], vec![]),
        ),
        ("one file is deleted", Turn::Unlink(0), (vec![], vec![1, 1])),
        ("another is", Turn::Unlink(1), (vec![], vec![2, 2])),
        (
            "all but one of the first's show both",
            shown(FIRST..last, 2),
            (vec![], vec![]),
        ),
        (
            "its last shows one",
            shown(last..last + 1, 1),
            (vec![given(&[0])], vec![]),
        ),
        (
            "its last shows both",
            shown(last..last + 1, 2),
            (vec![given(&[1])], vec![]),
        ),
        (
            "all but one of the first's close",
            close(FIRST..last),
            (vec![], vec![]),
        ),
        (
            "all but one of the second's close",
            close(SECOND..SECOND + n - 1),
            (vec![], vec![]),
        ),
        (
            "the second client departs",
            Turn::Drive(vec![CoreInput::Gone {
                worker: "second".to_owned(),
            }]),
            (vec![given(&[0, 1]), given(&[2])], vec![]),
        ),
        (
            "the first's last closes",
            close(last..last + 1),
            (vec![given(&[2])], vec![]),
        ),
        (
            "the first client's open again",
            open(first, FIRST),
            (vec![held(&[2])], vec![]),
        ),
    ]
}

/// Two clients' `n` subscribers each of one list of three files, two of them then deleted: the
/// turns that moved other URLs, or owed other numbers, than `docs/spec/queries/watches.yaml`, Urls
/// says.
fn leases(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("watched-leases-{n}")))?;
    let clients = (
        attached(&mut driven, "first")?,
        attached(&mut driven, "second")?,
    );
    let (files, names) = stored(&mut driven, 3)?;
    let mut wrong = 0;
    for (name, turn, expected) in history(clients, n) {
        let moved = moved(&mut driven, &names, turn, &files)?;
        if moved != expected {
            let (moved, expected) = (serde_json::json!(moved), serde_json::json!(expected));
            eprintln!("leases of {n}: as {name}, {moved}, not {expected}");
            wrong += 1;
        }
    }
    Ok(wrong)
}

fn leased(pack: &str, dir: &Path) -> Result<bool, String> {
    Ok(super::none(
        "leases",
        "leased urls",
        "turns that moved another client's or subscriber's file URLs, or owed another number",
        2,
        leases(pack, dir, 2)?,
        leases(pack, dir, 20)?,
    ))
}

/// What two subscribers of one list cost the core of the `n` edits that each dropped a file of it.
struct Drained {
    /// The debts visited as each told it was shown the edits, one by one and in their order.
    told: u64,
    /// Those visited as the one owing none asked for the answer again, the other owing all.
    asked: u64,
}

/// docs/spec/queries/watches.yaml, Urls: every edit's file is given up as the second tells its
/// number, none before.
fn drained(pack: &str, dir: &Path, n: u32) -> Result<Drained, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("watched-drained-{n}")))?;
    let (files, names) = stored(&mut driven, n)?;
    for at in [FIRST, SECOND] {
        watch(
            &mut driven,
            at,
            "attachments:urls",
            &watch_args("leases", &[]),
        )?;
    }
    for (at, number) in (0..files.len()).zip(1..) {
        let (urls, owed) = moved(&mut driven, &names, Turn::Unlink(at), &files)?;
        if !urls.is_empty() || owed != [number] {
            return Err(format!(
                "edit {number} moved {urls:?} and owed {owed:?}, not its own number alone"
            ));
        }
    }
    let show = |driven: &mut Driven, watch: u32, gives: bool| -> Result<u64, String> {
        let before = driven.core.debt_visits();
        for (at, owed) in (0..files.len()).zip(1..) {
            let turn = Turn::Drive(vec![CoreInput::Shown { watch, owed }]);
            let (urls, _) = moved(driven, &names, turn, &files)?;
            let given: &[(Vec<usize>, Vec<usize>)] = &[(Vec::new(), vec![at])];
            if urls != if gives { given } else { &[] } {
                return Err(format!("watch {watch} shown edit {owed} moved {urls:?}"));
            }
        }
        Ok(driven.core.debt_visits() - before)
    };
    let first = show(&mut driven, FIRST, false)?;
    let before = driven.core.debt_visits();
    driven.drive(vec![CoreInput::Unheld { watch: FIRST }])?;
    let asked = driven.core.debt_visits() - before;
    Ok(Drained {
        told: first + show(&mut driven, SECOND, true)?,
        asked,
    })
}

fn drains(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (small, large) = (drained(pack, dir, n)?, drained(pack, dir, 10 * n)?);
    let told = super::linear(
        "leases",
        "url debts told",
        "debts visited as two subscribers show n edits one by one",
        u64::from(n),
        small.told,
        large.told,
    );
    let asked = super::flat(
        "leases",
        "url debts asked",
        "debts visited as one owing none asks again beside one owing n",
        u64::from(n),
        small.asked,
        large.asked,
    );
    Ok(told && asked)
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
        pass &= leased(pack, &dir)?;
        pass &= drains(pack, &dir)?;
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
