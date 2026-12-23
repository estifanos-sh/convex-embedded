//! `handed <pack> <socket> [dir]`: nested calls handed 20 index ranges, over the bench application's
//! deployment in process (`heavy.rs`). A device runs each offline and the deployment replays it once
//! the device comes back. Both let the call read what plain Convex does: 20 ranges, and besides
//! them those its caller had read, which Convex counts once a transaction, and none past them.
//! What Embedded reads for a call, of a text it inserts or a nested call it makes, counts for none
//! (docs/spec/runtime/meta.yaml, Nested).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::answered::held;
use super::device::Driven;
use super::heavy::Socket;
use crate::scale::scratch;

/// What a call reads: whether it is a query, the ranges its caller read before, whether the call
/// reads those again, the ranges it asks for, what it then does that reads none of its own, and how
/// many ranges a local plain Convex backend (`convex-local-backend`
/// `precompiled-2026-12-21`) let it make and answer, or -1 where it was refused.
type Case = (bool, u32, bool, u32, Option<&'static str>, i32);
/// A call given a row besides: how it came by it, whether it is a query, the ranges it asks for,
/// what it then does, and how many ranges plain Convex let it make and answer, 100 more where it
/// caught a refusal of an act, or -1 where it was refused.
type Kept = (&'static str, bool, u32, Option<&'static str>, i32);
const KEPT: [Kept; 17] = [
    ("read", false, 20, Some("patch"), 20),
    ("patched", false, 20, None, 20),
    ("patched", false, 21, None, 20),
    ("patched", true, 20, None, 20),
    ("patched", false, 20, Some("patch"), 20),
    ("named", false, 20, Some("insert"), 20),
    ("ranged", false, 20, None, 19),
    ("ranged", false, 18, Some("pair"), 18),
    ("ranged", false, 19, Some("pair"), -1),
    ("ranged", false, 19, Some("twice"), 19),
    ("ranged", false, 20, Some("twice"), -1),
    ("mentioned", false, 19, Some("named"), 19),
    ("mentioned", false, 20, Some("named"), -1),
    ("ranged", false, 19, Some("stray"), 19),
    ("ranged", false, 20, Some("stray"), 120),
    ("ranged", false, 19, Some("strayWhole"), 19),
    ("ranged", false, 20, Some("strayWhole"), 120),
];
const CASES: [Case; 21] = [
    (false, 0, false, 20, None, 20),
    (false, 0, false, 21, None, 20),
    (false, 5, false, 20, None, 20),
    (false, 5, false, 21, None, 20),
    (false, 5, true, 25, None, 25),
    (false, 5, true, 26, None, 25),
    (true, 0, false, 20, None, 20),
    (true, 0, false, 21, None, 20),
    (true, 5, false, 20, None, 20),
    (true, 5, false, 21, None, 20),
    (true, 5, true, 25, None, 25),
    (true, 5, true, 26, None, 25),
    (false, 0, false, 20, Some("insert"), 20),
    (false, 0, false, 21, Some("insert"), 20),
    (false, 0, false, 20, Some("call"), 20),
    (false, 0, false, 20, Some("stale"), 20),
    (false, 0, false, 18, Some("other"), 18),
    (false, 0, false, 19, Some("other"), -1),
    (false, 0, false, 20, Some("schedule"), 20),
    (false, 0, false, 19, Some("scheduleOther"), 19),
    (false, 0, false, 20, Some("scheduleOther"), -1),
];
/// A call that hands a stale call no index range, which its module's load needs: plain Convex fails
/// the whole mutation, uncatchably, and Embedded refuses the stale call to its caller, which
/// catches that and answers (docs/spec/runtime/meta.yaml, Load).
const UNLOADED: Case = (false, 0, false, 3, Some("staleNone"), 3);

/// A stale call by the ranges it is handed past its module's load, the ranges it asks for, and how
/// many plain Convex let it make. Handed one fewer than its load plain Convex fails the whole
/// mutation, uncatchably, where Embedded refuses the stale call to its caller, -1
/// (docs/spec/runtime/meta.yaml, Load).
const LOADED: [(i32, u32, i32); 4] = [(-1, 2, -1), (0, 2, 0), (1, 2, 1), (2, 2, 2)];
/// A stale call handed no limit by a caller handed 20: the ranges it asks for, and how many plain
/// Convex let it make, the transaction's count so far and those 20 less its load.
const UNHANDED: (u32, i32) = (40, 22);

/// What a call does once it asked for its ranges with a job or a file it is given: a cancel and a
/// delete read one range and change it, a file's URL reads one and a job two, and a job it cancelled
/// or scheduled before reads none to cancel, though one it only cancelled reads its arguments to be
/// read. The ranges it asks for, and what it answers on plain Convex, how many it made, 100 more
/// where it caught a refusal of an act, 1,000 more where the job is canceled and 2,000 more where the
/// file is gone.
const EFFECTS: [(&str, u32, i32); 17] = [
    ("job", 18, 18),
    ("job", 19, 119),
    ("url", 19, 19),
    ("url", 20, 120),
    ("cancel", 19, 1019),
    ("cancel", 20, 120),
    ("cancel", 21, 120),
    ("cancelTwice", 19, 1019),
    ("cancelOwn", 20, 20),
    ("cancelOwnDelete", 19, 2019),
    ("cancelOwnDelete", 20, 120),
    ("cancelJob", 18, 1018),
    ("cancelJob", 19, 1119),
    ("jobCancelDelete", 18, 1118),
    ("delete", 19, 2019),
    ("delete", 20, 120),
    ("delete", 21, 120),
];

/// A file of 16 bytes the device stored and row `n` names, uploaded to the deployment.
fn stored(driven: &mut Driven, socket: &mut Socket, n: u32) -> Result<Value, String> {
    driven.heard = Some(Vec::new());
    let file = driven
        .call(
            CallKind::Action,
            "local/files:fileStore",
            &object(&[("bytes", Value::Float64(16.0))]),
        )?
        .ok_or("fileStore did not settle")?;
    driven.call(
        CallKind::Mutation,
        "attachments:attach",
        &object(&[
            ("run", Value::String("handed".to_owned())),
            ("n", Value::Float64(f64::from(n))),
            ("file", file.clone()),
        ]),
    )?;
    socket.answer(driven)?;
    let mut posts = 0;
    for effect in driven.heard.take().unwrap_or_default() {
        let CoreEffect::Upload { op, upload } = effect else {
            continue;
        };
        let size = usize::try_from(upload.size).map_err(|error| error.to_string())?;
        let bytes = driven.posted(op, size)?;
        let id = socket.upload(upload.content_type.as_deref(), &bytes)?;
        driven.drive(vec![CoreInput::Uploaded {
            op,
            failure: None,
            reply: Some(binding::UploadReply {
                status: 200,
                body: serde_json::json!({ "storageId": id }).to_string(),
            }),
        }])?;
        posts += 1;
    }
    if posts == 1 {
        Ok(file)
    } else {
        Err(format!("the device posted a file {posts} times"))
    }
}

/// The index ranges the build counted a load of `nests` to read.
fn load() -> Result<i32, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/embedded/bench/linear/convex/_embedded/schema.ts");
    std::fs::read_to_string(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .lines()
        .find_map(|line| line.trim().strip_prefix("nests: ")?.strip_suffix(','))
        .and_then(|count| count.parse().ok())
        .ok_or_else(|| "the build counted no load of nests".to_owned())
}

/// The stale calls of `LOADED` and `UNHANDED`: each one's number, its limit and its ranges.
fn stale(load: i32) -> Vec<(u32, Option<i32>, u32)> {
    let (count, _) = UNHANDED;
    (300_u32..)
        .zip(LOADED)
        .map(|(n, (past, count, _))| (n, Some(load + past), count))
        .chain([(400, None, count)])
        .collect()
}

/// Every call a device makes, in order: its number, what it reads and the row it is given.
fn calls() -> Vec<(u32, Case, Option<&'static str>)> {
    (0_u32..)
        .zip(CASES)
        .map(|(n, case)| (n, case, None))
        .chain(
            (100_u32..)
                .zip(KEPT)
                .map(|(n, (kept, query, count, next, _))| {
                    (n, (query, 0, false, count, next, 0), Some(kept))
                }),
        )
        .chain([(200, UNLOADED, None)])
        .chain(
            stale(0)
                .into_iter()
                .map(|(n, _, count)| (n, (false, 0, false, count, Some("staleAt"), 0), None)),
        )
        .chain(
            (500_u32..)
                .zip(EFFECTS)
                .map(|(n, (next, count, _))| (n, (false, 0, false, count, Some(next), 0), None)),
        )
        .collect()
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The ranges each case's call made on the device and on the deployment.
fn handed(pack: &str, program: &str, dir: &Path) -> Result<Vec<(String, String)>, String> {
    let limits = stale(load()?);
    let mut driven = Driven::opened(pack, &dir.join("handed"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Vec<(String, String)>, String> {
        held(&mut driven, &mut socket)?;
        let seed = object(&[
            ("run", Value::String("kept".to_owned())),
            ("from", Value::Float64(0.0)),
            ("count", Value::Float64(1.0)),
            ("body", Value::String("a".to_owned())),
        ]);
        driven.call(CallKind::Mutation, "nests:seed", &seed)?;
        socket.answer(&mut driven)?;
        let mut files = Vec::new();
        for (n, (next, ..)) in (500_u32..).zip(EFFECTS) {
            if matches!(
                next,
                "url" | "delete" | "cancelOwnDelete" | "jobCancelDelete"
            ) {
                files.push((n, stored(&mut driven, &mut socket, n)?));
            }
        }
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let mut made = Vec::new();
        for (n, (query, before, again, count, next, _), kept) in calls() {
            let number = |n: u32| Value::Float64(f64::from(n));
            let mut args = vec![
                ("n", number(n)),
                ("query", Value::Boolean(query)),
                ("before", number(before)),
                ("again", Value::Boolean(again)),
                ("count", number(count)),
            ];
            args.extend(next.map(|next| ("next", Value::String(next.to_owned()))));
            args.extend(kept.map(|kept| ("kept", Value::String(kept.to_owned()))));
            let limit = limits
                .iter()
                .find_map(|(at, limit, _)| limit.filter(|_| *at == n));
            args.extend(limit.map(|limit| ("limit", Value::Float64(f64::from(limit)))));
            if let Some((_, file)) = files.iter().find(|(at, _)| *at == n) {
                args.push(("file", file.clone()));
            }
            if matches!(
                next,
                Some("job" | "cancel" | "cancelTwice" | "cancelJob" | "jobCancelDelete")
            ) {
                let job = driven
                    .call(CallKind::Mutation, "nests:job", &object(&[]))?
                    .ok_or("nests:job did not run offline")?;
                args.push(("job", job));
            }
            match driven
                .call(CallKind::Mutation, "nests:handed", &object(&args))
                .map_err(|error| format!("call {n}: {error}"))?
            {
                Some(Value::Float64(ranges)) => made.push(ranges.to_string()),
                _ => return Err(format!("nests:handed {n} did not run offline")),
            }
        }
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let rows = socket.rows("parents")?;
        let refused = socket.rejected()?.len();
        let landed = calls().len() - refused;
        let held = rows.iter().filter(|row| row["run"] == "handed").count();
        if held != landed {
            return Err(format!(
                "the deployment refused {refused} calls and holds {held}"
            ));
        }
        for (n, _, kept) in calls() {
            let ran = |row: &serde_json::Value| {
                row["run"] == "handed" && row["n"].as_f64() == Some(f64::from(n))
            };
            if let Some(kept) = kept
                && !rows.iter().any(ran)
            {
                return Err(format!(
                    "the deployment refused call {n} whole, given a row {kept}"
                ));
            }
        }
        Ok(calls()
            .into_iter()
            .zip(made)
            .map(|((n, ..), device)| {
                let deployment = rows
                    .iter()
                    .find(|row| row["run"] == "handed" && row["n"].as_f64() == Some(f64::from(n)))
                    .and_then(|row| row["status"].as_str())
                    .unwrap_or("none, the whole call refused");
                (device, deployment.to_owned())
            })
            .collect())
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale handed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "handed");
    let ran = std::fs::create_dir_all(dir.parent().unwrap_or(&dir))
        .and_then(|()| std::fs::create_dir(&dir))
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let ran = handed(pack, program, &dir);
            std::fs::remove_dir_all(&dir).ok();
            ran
        });
    let made = match ran {
        Ok(made) => made,
        Err(error) => {
            eprintln!("handed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut apart = [[0_u64; 2]; 8];
    let mut unloaded = [0_u64; 2];
    let mut stale = [[0_u64; 2]; 3];
    for ((query, before, again, count, next, plain), (device, deployment)) in
        CASES.into_iter().zip(&made)
    {
        println!(
            "handed: a {} asks {count} past its caller's {before}{}{}: plain Convex {plain}, the device {device}, the deployment {deployment}",
            if query { "query" } else { "mutation" },
            if again { ", which it reads again" } else { "" },
            next.map_or_else(String::new, |next| format!(", then an act: {next}")),
        );
        let group = match next {
            None => 0,
            Some("insert") => 1,
            Some("schedule" | "scheduleOther") => 4,
            Some(_) => 2,
        };
        for (apart, made) in apart[group].iter_mut().zip([device, deployment]) {
            *apart += u64::from(*made != plain.to_string());
        }
    }
    for ((kept, query, count, next, plain), (device, deployment)) in
        KEPT.into_iter().zip(&made[CASES.len()..])
    {
        println!(
            "handed: a {} asks {count}, given a row {kept} before{}: plain Convex {plain}, the device {device}, the deployment {deployment}",
            if query { "query" } else { "mutation" },
            next.map_or_else(String::new, |next| format!(", then an act: {next}")),
        );
        let group = match next {
            Some("pair" | "twice") => 5,
            Some("named") => 6,
            Some("stray" | "strayWhole") => 7,
            _ => 3,
        };
        for (apart, made) in apart[group].iter_mut().zip([device, deployment]) {
            *apart += u64::from(*made != plain.to_string());
        }
    }
    let (.., answers) = UNLOADED;
    let (rest, staled) = made[CASES.len() + KEPT.len()..].split_at(1);
    for (device, deployment) in rest {
        println!(
            "handed: a mutation hands a stale call no range and catches its refusal: the device {device}, the deployment {deployment}, of {answers}",
        );
        for (apart, made) in unloaded.iter_mut().zip([device, deployment]) {
            *apart += u64::from(*made != answers.to_string());
        }
    }
    let (_, unhanded) = UNHANDED;
    let asked = LOADED
        .map(|(past, _, plain)| (0, format!("its module's load and {past}"), plain))
        .into_iter()
        .chain([(1, "no limit".to_owned(), unhanded)]);
    for ((group, limit, plain), (device, deployment)) in asked.zip(staled) {
        println!(
            "handed: a mutation hands a stale call {limit}: plain Convex {plain}, the device {device}, the deployment {deployment}",
        );
        for (apart, made) in stale[group].iter_mut().zip([device, deployment]) {
            *apart += u64::from(*made != plain.to_string());
        }
    }
    stale[2] = effects(&made[made.len() - EFFECTS.len()..]);
    if gated(apart, unloaded, stale) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The calls of `EFFECTS` that answered other than plain Convex, on the device and the deployment.
fn effects(made: &[(String, String)]) -> [u64; 2] {
    let mut apart = [0_u64; 2];
    for ((next, count, plain), (device, deployment)) in EFFECTS.into_iter().zip(made) {
        println!(
            "handed: a mutation asks {count}, then an act: {next}: plain Convex {plain}, the device {device}, the deployment {deployment}",
        );
        for (apart, made) in apart.iter_mut().zip([device, deployment]) {
            *apart += u64::from(*made != plain.to_string());
        }
    }
    apart
}

/// The gates' verdicts printed, and whether every one holds.
fn gated(apart: [[u64; 2]; 8], unloaded: [u64; 2], stale: [[u64; 2]; 3]) -> bool {
    for (calls, apart) in [
        "handed: nested calls handed 20 index ranges",
        "handed: nested calls handed 20 index ranges, which then insert a text,",
        "handed: nested calls handed 20 index ranges, which then make a nested call,",
        "handed: nested calls handed 20 index ranges and a row,",
        "handed: nested calls handed 20 index ranges, which then schedule a function,",
        "handed: nested calls handed 20 index ranges, which then get rows together,",
        "handed: nested calls handed 20 index ranges, which then get a row another only named,",
        "handed: nested calls handed 20 index ranges, which then write a row the system's own field,",
        "handed: stale calls handed about their module's load of index ranges",
        "handed: stale calls handed no limit by a call handed 20 index ranges",
        "handed: nested calls handed 20 index ranges, which then read, cancel or delete a job or a file,",
    ]
    .into_iter()
    .zip(apart.into_iter().chain(stale))
    {
        for (host, apart) in ["the device", "the deployment"].into_iter().zip(apart) {
            println!(
                "{}",
                bench_trace::gate(
                    calls,
                    &format!("that make on {host} other than plain Convex's"),
                    "calls",
                    (1, 1),
                    (apart, apart),
                    "= 0",
                    apart == 0,
                )
            );
        }
    }
    for (host, apart) in ["the device", "the deployment"].into_iter().zip(unloaded) {
        println!(
            "{}",
            bench_trace::gate(
                "handed: nested calls that hand a stale call no index range,",
                &format!("not refused to them on {host}"),
                "calls",
                (1, 1),
                (apart, apart),
                "= 0",
                apart == 0,
            )
        );
    }
    [apart.concat(), stale.concat()]
        .concat()
        .iter()
        .chain(&unloaded)
        .all(|apart| *apart == 0)
}
