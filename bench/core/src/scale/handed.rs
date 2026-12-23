//! `handed <pack> <socket> [dir]`: nested calls handed 20 index ranges, over the bench application's
//! deployment in process (`heavy.rs`). A device runs each offline and the deployment replays it once
//! the device comes back. Both let the call read what plain Convex does: 20 ranges, and besides
//! them those its caller had read, which Convex counts once a transaction, and none past them.
//! What Embedded reads for a call, of a text it inserts or a nested call it makes, counts for none
//! (docs/spec/runtime/meta.yaml, Nested).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::answered::held;
use super::device::Driven;
use super::heavy::Socket;
use crate::scale::scratch;

/// What a call reads: whether it is a query, the ranges its caller read before, whether the call
/// reads those again, the ranges it asks for, what it then does that reads none of its own, and how
/// many ranges a local plain Convex backend (`convex-local-backend`
/// `precompiled-2026-12-21`) let it make and answer.
type Case = (bool, u32, bool, u32, Option<&'static str>, u32);
/// A call given a row besides: how it came by it, whether it is a query, the ranges it asks for,
/// what it then does, and how many ranges plain Convex let it make and answer.
type Kept = (&'static str, bool, u32, Option<&'static str>, u32);
const KEPT: [Kept; 6] = [
    ("read", false, 20, Some("patch"), 20),
    ("patched", false, 20, None, 20),
    ("patched", false, 21, None, 20),
    ("patched", true, 20, None, 20),
    ("patched", false, 20, Some("patch"), 20),
    ("named", false, 20, Some("insert"), 20),
];
const CASES: [Case; 15] = [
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
];

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The ranges each case's call made on the device and on the deployment.
fn handed(pack: &str, program: &str, dir: &Path) -> Result<Vec<(String, String)>, String> {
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
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let mut made = Vec::new();
        for (n, (query, before, again, count, next, _)) in (0_u32..).zip(CASES) {
            let number = |n: u32| Value::Float64(f64::from(n));
            let mut args = vec![
                ("n", number(n)),
                ("query", Value::Boolean(query)),
                ("before", number(before)),
                ("again", Value::Boolean(again)),
                ("count", number(count)),
            ];
            args.extend(next.map(|next| ("next", Value::String(next.to_owned()))));
            match driven.call(CallKind::Mutation, "nests:handed", &object(&args))? {
                Some(Value::Float64(ranges)) => made.push(ranges.to_string()),
                _ => return Err(format!("nests:handed {n} did not run offline")),
            }
        }
        for (n, (kept, query, count, next, _)) in (100_u32..).zip(KEPT) {
            let number = |n: u32| Value::Float64(f64::from(n));
            let mut args = vec![
                ("n", number(n)),
                ("query", Value::Boolean(query)),
                ("before", number(0)),
                ("again", Value::Boolean(false)),
                ("count", number(count)),
                ("kept", Value::String(kept.to_owned())),
            ];
            args.extend(next.map(|next| ("next", Value::String(next.to_owned()))));
            match driven.call(CallKind::Mutation, "nests:handed", &object(&args))? {
                Some(Value::Float64(ranges)) => made.push(ranges.to_string()),
                _ => return Err(format!("nests:handed {n} did not run offline")),
            }
        }
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let rows = socket.rows("parents")?;
        (0_u32..)
            .take(CASES.len())
            .chain((100_u32..).take(KEPT.len()))
            .zip(made)
            .map(|(n, device)| {
                rows.iter()
                    .find(|row| row["run"] == "handed" && row["n"].as_f64() == Some(f64::from(n)))
                    .and_then(|row| row["status"].as_str())
                    .map(|deployment| (device, deployment.to_owned()))
                    .ok_or_else(|| format!("the deployment did not run nests:handed {n}"))
            })
            .collect()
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
    let mut apart = [[0_u64; 2]; 4];
    for ((query, before, again, count, next, plain), (device, deployment)) in
        CASES.into_iter().zip(&made)
    {
        println!(
            "handed: a {} asks {count} past its caller's {before}{}{}: plain Convex {plain}, the device {device}, the deployment {deployment}",
            if query { "query" } else { "mutation" },
            if again { ", which it reads again" } else { "" },
            next.map_or_else(String::new, |next| format!(", then {next}s")),
        );
        let group = match next {
            None => 0,
            Some("insert") => 1,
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
        for (apart, made) in apart[3].iter_mut().zip([device, deployment]) {
            *apart += u64::from(*made != plain.to_string());
        }
    }
    for (calls, apart) in [
        "handed: nested calls handed 20 index ranges",
        "handed: nested calls handed 20 index ranges, which then insert a text,",
        "handed: nested calls handed 20 index ranges, which then make a nested call,",
        "handed: nested calls handed 20 index ranges and a row,",
    ]
    .into_iter()
    .zip(apart)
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
    if apart.concat().iter().all(|apart| *apart == 0) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
