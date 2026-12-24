//! `withheld <pack> <socket> [dir]`: the edit holds a watch keeps (docs/spec/queries/watches.yaml,
//! Unreturned) once `reads:thrown`, which reads the newest row of a run and throws, has rerun
//! offline over `n` and `10n` inserts, each a newer row: a pass's holds go when the next pass ends,
//! so the watch keeps at most twice as many at `10n`.

use std::path::Path;
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;
use crate::scale::scratch;

const BODY: &str = "withheld-body";
const THROWN: &str = "withheld-thrown";
const RERUNS: u32 = 100;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// docs/spec/queries/watches.yaml, Unreturned: the edit holds a watch of `reads:thrown` keeps once
/// it has rerun offline over `n` inserts, each a newer row it reads and then throws over; a watch
/// that reran fewer than `n` times fails the row.
fn thrown(pack: &str, program: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut socket = Socket::open(program)?;
    let mut driven = Driven::opened(pack, &dir.join(format!("thrown-{n}")), true, &|_| Ok(()))?;
    socket.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Watch {
        watch: 2,
        provider: 0,
        request: request(
            CallKind::Query,
            "reads:thrown",
            &object(&[("run", Value::String(THROWN.to_owned()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    let runs = driven.core.watch_runs();
    for at in 0..n {
        driven.call(
            CallKind::Mutation,
            "reads:insert",
            &object(&[
                ("run", Value::String(THROWN.to_owned())),
                ("n", Value::Float64(f64::from(at))),
                ("body", Value::String(BODY.to_owned())),
            ]),
        )?;
    }
    let reran = driven.core.watch_runs() - runs;
    if reran < u64::from(n) {
        return Err(format!("reads:thrown reran {reran} times over {n} inserts"));
    }
    Ok(driven.core.watch_held())
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale withheld <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "withheld");
    let held = thrown(pack, program, &dir, RERUNS)
        .and_then(|small| Ok((small, thrown(pack, program, &dir, 10 * RERUNS)?)));
    let held = match held {
        Ok(held) => held,
        Err(error) => {
            eprintln!("withheld thrown: {error}");
            return ExitCode::FAILURE;
        }
    };
    let kept = held.1 <= 2 * held.0.max(1);
    println!(
        "{}",
        gate(
            "withheld",
            "edit holds a watch keeps once its query reran offline over n newer rows, each read and thrown over",
            "edit holds",
            (u64::from(RERUNS), u64::from(10 * RERUNS)),
            held,
            "<= 2x",
            kept,
        )
    );
    if kept {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
