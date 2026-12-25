//! `sized <pack> <socket> [dir]`: a collaborative record whose row is past Convex's document bound,
//! over the bench application's deployment in process (`heavy.rs`). A device holds a note on a
//! hosted watch, goes offline, writes its rich text whole with a text under the bound a field's
//! value is held to but past the bound its row is, and comes back: the record is refused
//! `EMBEDDED_INADMISSIBLE` as its push is minted, kept on the device as a whole `rejected`
//! revision, and the deployment writes only its push's admission and fails nothing
//! (docs/spec/fields/held.yaml, Sized).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Limits, Object, Value};

use super::answered::held;
use super::device::{Driven, request};
use super::heavy::Socket;
use crate::scale::scratch;

/// Under the bound a field's value is held to (`value::Large`), past the bound its row is.
const TYPED: usize = Limits::DOCUMENT_BYTES - 256;
/// The tables a push writes for its writer, whatever it carries.
const ADMISSION: [&str; 2] = ["admissions", "ancestry"];

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// What the deployment and the device showed once the device came back.
struct Sized {
    /// The documents the deployment's pushes wrote past their [`ADMISSION`].
    written: u64,
    /// The pushes the deployment failed, each its code and message.
    failed: Vec<String>,
    /// The note's revisions on the device, each its origin, code and bytes.
    revised: Vec<String>,
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Sized, String> {
    let mut driven = Driven::opened(pack, &dir.join("sized"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Sized, String> {
        let id = held(&mut driven, &mut socket)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let before = socket.pushes()?.len();
        let body = object(&[
            ("text", Value::String("z".repeat(TYPED))),
            ("marks", Value::Array(Vec::new())),
        ]);
        let written = driven.call(
            CallKind::Mutation,
            "notes:write",
            &object(&[("id", Value::String(id.clone())), ("body", body)]),
        )?;
        if written.is_none() {
            return Err("notes:write did not run offline".to_owned());
        }
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let written = socket
            .pushes()?
            .get(before..)
            .unwrap_or_default()
            .iter()
            .flat_map(|push| push["tabled"]["written"].as_object().into_iter().flatten())
            .filter(|(table, _)| !ADMISSION.contains(&table.as_str()))
            .filter_map(|(_, documents)| documents.as_u64())
            .sum();
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Query,
                "notes:revised",
                &object(&[("id", Value::String(id))]),
            ),
        }])?;
        socket.answer(&mut driven)?;
        let Some(CoreAnswer::Returned { value }) = driven.settled(call) else {
            return Err("notes:revised did not return".to_owned());
        };
        let Ok(Value::Array(revisions)) = Value::decode(&value) else {
            return Err("notes:revised returned no list".to_owned());
        };
        let text = |revision: &Value, key: &str| {
            revision
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let revised = revisions
            .iter()
            .map(|revision| {
                let bytes = match revision.get("bytes") {
                    Some(Value::Float64(bytes)) => *bytes,
                    _ => 0.0,
                };
                format!(
                    "{} {} {bytes}",
                    text(revision, "origin"),
                    text(revision, "code")
                )
            })
            .collect();
        Ok(Sized {
            written,
            failed: std::mem::take(&mut socket.failed),
            revised,
        })
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale sized <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "sized");
    let measured = measured(pack, program, &dir);
    let sized = match measured {
        Ok(sized) => sized,
        Err(error) => {
            eprintln!("sized: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "sized: the deployment wrote {} documents of it and failed [{}]; the device kept [{}]",
        sized.written,
        sized.failed.join("; "),
        sized.revised.join("; ")
    );
    let refused = format!("rejected EMBEDDED_INADMISSIBLE {TYPED}");
    let kept = sized
        .revised
        .iter()
        .filter(|revised| **revised == refused)
        .count() as u64;
    let reached = sized.written + sized.failed.len() as u64;
    let whole = kept == 1 && sized.revised.len() == 1;
    let item = "sized: a collaborative record past Convex's document bound";
    println!(
        "{}",
        bench_trace::gate(
            item,
            "kept whole as a rejected EMBEDDED_INADMISSIBLE revision",
            "revisions",
            (1, 1),
            (kept, kept),
            "= 1",
            whole,
        )
    );
    println!(
        "{}",
        bench_trace::gate(
            item,
            "deployment documents written past the admission, or pushes failed",
            "documents",
            (1, 1),
            (reached, reached),
            "= 0",
            reached == 0,
        )
    );
    if whole && reached == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
