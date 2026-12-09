//! `joins <pack> <socket> [dir]`: a join's result through the device's decode and rebuild
//! (docs/spec/sync/pages.yaml, Projected, Lean), over the deployment's own code (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`). A device holds a hosted watch of rows another
//! client writes, `watch:joined`, a list of `{ ...row, at, body, author: { ...author, role },
//! brief: { _id, n, at } }`: one row spliced in beside the item's keys, the author row beside its role
//! inside it, and the row's projection beside its place again, the items its first rows
//! (`resultItems`). On open and after a one-row edit, an add, a remove and an edit of the author
//! row, the published value is held to the one the deployment answers another client running the
//! same query, byte for byte as the canonical encoding writes them. Judged: every value equal, and
//! rows spliced in beside other keys (`kernel::MERGED`) more than none.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "r:joins";
const LIST: u32 = 1;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn list_args() -> (Value, serde_json::Value) {
    (
        object(&[("run", Value::String(RUN.to_owned()))]),
        serde_json::json!({ "run": RUN }),
    )
}

/// The value the deployment answers another client's `name` of `args` with, encoded.
fn deployed(socket: &mut Socket, name: &str, args: &serde_json::Value) -> Result<Value, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": name, "args": [args] }],
    });
    let frames = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = frames
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let modification = &transition["modifications"][0];
    if modification["type"] != "QueryUpdated" {
        return Err(format!("{name} answered {modification}"));
    }
    storage::json::value(&modification["value"].to_string()).map_err(|error| error.to_string())
}

/// The watch's published value against the deployment's: the step's failures.
fn compare(driven: &Driven, socket: &mut Socket, step: &str) -> Result<Vec<String>, String> {
    let deployed = deployed(socket, "watch:joined", &list_args().1)?;
    let Some(shown) = driven.shown(LIST) else {
        return Ok(vec![format!("{step}: watch:joined published nothing")]);
    };
    let shown = Value::decode(shown).map_err(|refusal| refusal.to_string())?;
    if shown.encode() == deployed.encode() {
        return Ok(Vec::new());
    }
    Ok(vec![format!(
        "{step}: watch:joined shows {} where the deployment answers {}",
        storage::json::text(&shown),
        storage::json::text(&deployed)
    )])
}

fn joins(pack: &str, program: &str, dir: &Path) -> Result<(Vec<String>, u64, usize), String> {
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<(Vec<String>, u64, usize), String> {
        let seed = |from: u32, count: u32, run: &str| serde_json::json!({ "run": run, "count": count, "bytes": 24, "from": from });
        socket.write("watch:seed", &seed(0, 6, RUN))?;
        socket.write("watch:seed", &seed(0, 1, &format!("{RUN}:author")))?;
        let mut driven = Driven::opened(pack, &dir.join("device"), true, &|_| Ok(()))?;
        socket.answer(&mut driven)?;
        let merged = kernel::MERGED.load(Ordering::Relaxed);
        driven.drive(vec![CoreInput::Watch {
            watch: LIST,
            provider: 0,
            request: request(CallKind::Query, "watch:joined", &list_args().0),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        // The first connection pulls no page for a watch added on it; the next one does.
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let mut failures = compare(&driven, &mut socket, "open")?;
        let steps: [(&str, &str, serde_json::Value); 4] = [
            (
                "edit",
                "watch:bump",
                serde_json::json!({ "run": RUN, "n": 2, "body": "edited" }),
            ),
            ("add", "watch:seed", seed(6, 1, RUN)),
            (
                "remove",
                "watch:drop",
                serde_json::json!({ "run": RUN, "n": 0 }),
            ),
            (
                "author",
                "watch:bump",
                serde_json::json!({ "run": format!("{RUN}:author"), "n": 0, "body": "renamed" }),
            ),
        ];
        let mut stepped = 0;
        for (step, name, args) in steps {
            socket.write(name, &args)?;
            socket.moved(&mut driven)?;
            socket.answer(&mut driven)?;
            failures.extend(compare(&driven, &mut socket, step)?);
            stepped += 1;
        }
        Ok((
            failures,
            kernel::MERGED.load(Ordering::Relaxed) - merged,
            stepped,
        ))
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale joins <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/joins"),
        std::path::PathBuf::from,
    );
    let ran = joins(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let (failures, merged, steps) = match ran {
        Ok(ran) => ran,
        Err(error) => {
            eprintln!("joins: {error}");
            (vec![error], 0, 0)
        }
    };
    let pass = failures.is_empty() && merged > 0;
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a join's rows spliced in beside its keys, nested, rebuild on the device as the deployment answers them, on open and after an edit, an add, a remove and the author's edit",
            "steps": steps,
            "merged": merged,
            "failures": failures,
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
