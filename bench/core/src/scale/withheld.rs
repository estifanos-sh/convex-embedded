//! `withheld <pack> <socket> [dir]`: what the wire names of a row a query read and did not return,
//! over the bench application's deployment in process (`heavy.rs`). `reads:exists` answers whether
//! a row exists and never returns it, and no other query the device holds returns it, so the
//! device may learn the boolean alone: no frame the deployment sends names the row's id, its table
//! beside it, or its body (docs/spec/sync/pages.yaml, Unreturned; principles.Authorization). The
//! answer is `true` once and, the row's body rewritten so Convex's subscription of the read runs it
//! again, `true` again: the control that the read reached the row.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "withheld-exists";
const BODY: &str = "withheld-body";
const REWRITTEN: &str = "withheld-rewritten";

/// What the device was handed, none where the control failed: the query never answered `true`.
struct Withheld {
    /// The frames the deployment sent naming the row's id, or its table and id, or a body of it.
    named: Option<usize>,
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// Whether the last answer the core published for `watch` is `true`.
fn answered_true(driven: &Driven, watch: u32) -> bool {
    let last = driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.watch == watch)
        .and_then(|publication| publication.answer.as_ref());
    matches!(last, Some(CoreAnswer::Returned { value })
        if Value::decode(value).is_ok_and(|value| value == Value::Boolean(true)))
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Withheld, String> {
    let mut socket = Socket::open(program)?;
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    socket.answer(&mut driven)?;
    socket.write(
        "reads:insert",
        &serde_json::json!({ "run": RUN, "n": 0, "body": BODY }),
    )?;
    let id = socket
        .rows("reads")?
        .iter()
        .find(|row| row["run"] == RUN)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the row was not written")?;
    socket.heard = Some(Vec::new());
    driven.published = Some(Vec::new());
    let watch = 1;
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(
            CallKind::Query,
            "reads:exists",
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(0.0)),
            ]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let first = answered_true(&driven, watch);
    socket.write(
        "reads:bump",
        &serde_json::json!({ "run": RUN, "n": 0, "body": REWRITTEN }),
    )?;
    socket.answer(&mut driven)?;
    let second = answered_true(&driven, watch);
    let heard = socket.heard.take().unwrap_or_default();
    socket.close();
    Ok(Withheld {
        named: (first && second).then(|| {
            heard
                .iter()
                .filter(|frame| {
                    frame.contains(id.as_str()) || frame.contains(BODY) || frame.contains(REWRITTEN)
                })
                .count()
        }),
    })
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale withheld <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("withheld"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let withheld = match measured {
        Ok(withheld) => withheld,
        Err(error) => {
            eprintln!("withheld: {error}");
            return ExitCode::FAILURE;
        }
    };
    let pass = withheld.named == Some(0);
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a boolean over a row it never returns names the row in no frame (docs/spec/sync/pages.yaml, Unreturned)",
            "pass": pass,
            "facts": { "named": withheld.named },
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
