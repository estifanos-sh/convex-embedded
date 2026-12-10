//! `archived <pack> <socket> [dir]`: the `held` check's `archives` stage
//! (`packages/embedded/bench/held.ts`) in process, over the bench application's deployment
//! (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). The device holds a page of `NOTES`
//! notes of a run on a hosted watch; offline, it types "H" at the end of the first (`notes:edit`'s
//! `heavy` mode, which the deployment applies) and "F" at the end of the second (`fail`, which the
//! deployment refuses once the note's run is flagged), while another client moves both to a
//! flagged run, so they leave the page. Online (`withheld`: its pushes held back until the page
//! answered, then sent on a fresh connection, as the check's wait behind an upload holds them;
//! `direct`: answered in the order the device sends them), each push folds its note's held text in
//! its own transaction whatever page lists the row (docs/spec/fields/log.yaml, Hold): the applied
//! keystroke merges, the deployment's text ending in "H" and the device archiving nothing of it,
//! and the refused one is kept as one `rejected` revision (docs/spec/mutations/revisions.yaml,
//! Archive), read back offline (`notes:archive`) ending in "F".

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "r:archived";
const AWAY: &str = "r:archived-away";
const NOTES: u32 = 3;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn page() -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        (
            "paginationOpts",
            object(&[
                ("numItems", Value::Float64(f64::from(NOTES))),
                ("cursor", Value::Null),
            ]),
        ),
    ])
}

#[derive(Default)]
struct Archived {
    applied: Vec<String>,
    deployed: String,
    refused: Vec<String>,
    replaced: usize,
    rejected: usize,
    merged: usize,
    headed: usize,
    none: usize,
    let_go: u64,
    queued: Option<bool>,
    failures: Vec<String>,
}

impl Archived {
    fn pass(&self) -> bool {
        self.failures.is_empty()
            && self.queued == Some(false)
            && self.applied.is_empty()
            && self.deployed.ends_with('H')
            && self.refused.len() == 1
            && self.refused.iter().all(|text| text.ends_with('F'))
    }
}

fn texts(value: Option<Value>) -> Vec<String> {
    match value {
        Some(Value::Array(texts)) => texts
            .into_iter()
            .map(|text| match text {
                Value::String(text) => text,
                other => format!("{other:?}"),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn counted(driven: &Driven) -> u64 {
    driven
        .core
        .stall()
        .unwrap_or_default()
        .split_whitespace()
        .find_map(|word| word.strip_prefix("letGo="))
        .and_then(|count| count.trim_end_matches(['|', ',']).parse().ok())
        .unwrap_or(0)
}

/// Note `id`'s rich text as the deployment holds it, read over a connection of its own.
fn deployed(socket: &mut Socket, id: &str) -> Result<String, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "notes:text", "args": [{ "id": id }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let value = &transition["modifications"][0]["value"];
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("notes:text answered {transition}"))
}

#[expect(
    clippy::too_many_lines,
    reason = "one drive of the core and the deployment in the check's order"
)]
fn archived(pack: &str, program: &str, dir: &Path, withheld: bool) -> Result<Archived, String> {
    let path = dir.join(if withheld { "withheld" } else { "direct" });
    let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Archived, String> {
        socket.answer(&mut driven)?;
        let mut ids = Vec::new();
        for _ in 0..NOTES {
            let id = socket.write(
                "notes:born",
                &serde_json::json!({ "run": RUN, "text": "", "items": 0 }),
            )?;
            ids.extend(id.as_str().map(str::to_owned));
        }
        let (Some(heavy), Some(fail)) = (ids.first().cloned(), ids.get(1).cloned()) else {
            return Err(format!("notes:born answered {ids:?}"));
        };
        socket.write("notes:flag", &serde_json::json!({ "run": AWAY }))?;
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "notes:rows", &page()),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        // The first connection pulls no page for a watch added on it; the next one does.
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        for (id, text, mode) in [(&heavy, "H", "heavy"), (&fail, "F", "fail")] {
            driven.call(
                CallKind::Mutation,
                "notes:edit",
                &object(&[
                    ("id", Value::String(id.clone())),
                    ("pos", Value::Float64(1_000_000.0)),
                    ("remove", Value::Float64(0.0)),
                    ("text", Value::String(text.to_owned())),
                    ("mode", Value::String(mode.to_owned())),
                ]),
            )?;
        }
        for id in [&heavy, &fail] {
            socket.write("notes:move", &serde_json::json!({ "id": id, "run": AWAY }))?;
        }
        socket.heard = Some(Vec::new());
        driven.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        if withheld {
            socket.answering(&mut driven, &|kind| kind == "Mutation")?;
            driven.drive(vec![CoreInput::Network { online: false }])?;
            socket.answer(&mut driven)?;
            driven.drive(vec![CoreInput::Network { online: true }])?;
        }
        socket.answer(&mut driven)?;
        let mut archived = Archived::default();
        let heard = socket
            .heard
            .take()
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let count = |what: &str| {
            heard
                .iter()
                .map(|frame| frame.matches(what).count())
                .sum::<usize>()
        };
        archived.replaced = count(r#""verdict":"replaced""#);
        archived.rejected = count(r#""outcome":"rejected""#);
        archived.merged = count(r#""outcome":"merge""#);
        archived.headed = count(r#""outcome":"head""#);
        archived.none = count(r#""outcome":"none""#);
        for effect in driven.heard.take().into_iter().flatten() {
            if let CoreEffect::Status { status } = effect {
                archived.queued = Some(status.queued);
                archived
                    .failures
                    .extend(status.failure.map(|failure| failure.message));
            }
        }
        archived.let_go = counted(&driven);
        archived.deployed = deployed(&mut socket, &heavy)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        for (id, into) in [
            (&heavy, &mut archived.applied),
            (&fail, &mut archived.refused),
        ] {
            *into = texts(driven.call(
                CallKind::Query,
                "notes:archive",
                &object(&[("id", Value::String(id.clone()))]),
            )?);
        }
        Ok(archived)
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale archived <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/archived"),
        std::path::PathBuf::from,
    );
    let mut pass = true;
    for withheld in [true, false] {
        let case = if withheld { "withheld" } else { "direct" };
        match archived(pack, program, &dir, withheld) {
            Ok(archived) => {
                pass &= archived.pass();
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": format!("archived {case}"),
                        "applied": archived.applied,
                        "deployed": archived.deployed,
                        "refused": archived.refused,
                        "replaced": archived.replaced,
                        "rejected": archived.rejected,
                        "merge": archived.merged,
                        "head": archived.headed,
                        "none": archived.none,
                        "letGo": archived.let_go,
                        "queued": archived.queued,
                        "failures": archived.failures,
                        "pass": archived.pass(),
                    })
                );
            }
            Err(error) => {
                pass = false;
                eprintln!("archived {case}: {error}");
                println!(
                    "gate {}",
                    serde_json::json!({ "gate": format!("archived {case}"), "error": error, "pass": false })
                );
            }
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
