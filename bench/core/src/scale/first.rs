//! `first <pack> <socket> [dir]`: a hosted watch added on a core's first connection, over rows the
//! deployment holds (`packages/embedded/bench/oracle/socket.ts`): another client inserts them, then
//! the device, connected once and never since, watches `reads:listed` over them. Judged: the core
//! opens the watch's page (an `embedded:pull` of kind `open`) on that connection, and every answer
//! the watch is handed is loading or the deployment's rows, never a `[]` it later changes
//! (docs/spec/queries/watches.yaml, Online; principles.Deterministic).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The rows the other client inserts.
const ROWS: u32 = 3;

struct First {
    opened: u64,
    handed: Vec<Option<usize>>,
}

impl First {
    fn pass(&self) -> bool {
        self.opened > 0
            && !self.handed.is_empty()
            && self
                .handed
                .iter()
                .all(|rows| rows.is_none_or(|rows| rows == ROWS as usize))
            && self.handed.last() == Some(&Some(ROWS as usize))
    }
}

fn first(pack: &str, program: &str, dir: &Path) -> Result<First, String> {
    let mut driven = Driven::opened(pack, &dir.join("first"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<First, String> {
        socket.answer(&mut driven)?;
        for n in 0..ROWS {
            socket.write(
                "reads:insert",
                &serde_json::json!({ "run": "r:first", "n": n, "body": "theirs" }),
            )?;
        }
        let mut run = Object::new();
        run.insert("run", Value::String("r:first".to_owned()));
        socket.sent.clear();
        driven.published = Some(Vec::new());
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "reads:listed", &Value::Object(run)),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let mut handed = Vec::new();
        for publication in driven.published.take().into_iter().flatten() {
            if !publication.subscribers.contains(&1) {
                continue;
            }
            handed.push(match publication.answer {
                Some(CoreAnswer::Returned { value }) => {
                    match Value::decode(&value).map_err(|_| "an undecodable answer".to_owned())? {
                        Value::Array(rows) => Some(rows.len()),
                        other => return Err(format!("reads:listed answered {other:?}")),
                    }
                }
                Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                    return Err(format!("reads:listed failed: {}", failure.message));
                }
                _ => None,
            });
        }
        Ok(First {
            opened: socket.sent.get("pull open").copied().unwrap_or(0),
            handed,
        })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale first <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/first"),
        std::path::PathBuf::from,
    );
    let first = first(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let (pass, line) = match &first {
        Ok(first) => (
            first.pass(),
            serde_json::json!({
                "gate": "a hosted watch added on a core's first connection opens its page and is handed the deployment's rows, never an empty answer it later changes",
                "rows": ROWS,
                "opened": first.opened,
                "handed": first.handed,
                "pass": first.pass(),
            }),
        ),
        Err(error) => (
            false,
            serde_json::json!({ "gate": "first", "error": error, "pass": false }),
        ),
    };
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
