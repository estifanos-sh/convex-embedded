//! `idle <pack> <socket> [dir]`: the live `idle` check's `rows` stage
//! (`packages/embedded/bench/idle.ts`) in process, over the bench application's deployment behind
//! one sync socket (`heavy.rs`): the device watches `watch:window` over `ROWS` rows while another
//! client rewrites one row `CHANGES` times, each commit handed to the device's session in a
//! transition of its own. Judged after each frame handed, before the core's next frames reach the
//! deployment: once the watch shows the change, replication reads `idle` only if the `rows` read
//! the change owes is subscribed again (docs/spec/sync/status.yaml, Scope;
//! docs/spec/sync/pages.yaml, Watch). Two orders:
//!
//! - `answered`: every frame the core sent answered before the next change;
//! - `crossed`: from the third change, each committed while the previous change's re-subscription
//!   is still on its way, so the deployment answers it from the `rows` read that subscription
//!   replaces (the first two let go of the page's open and answer its first `rows` read).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput, ReplicationPhase};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const ROWS: u32 = 4;
const CHANGES: u32 = 8;
const BODY: usize = 64;

#[derive(Default)]
struct Idle {
    crossed: bool,
    /// Changes the watch showed; a crossed change may be shown only through a later one's answer.
    shown: u32,
    /// Changes shown while the last status read `idle` with no `rows` read added since the change.
    unsent: u32,
    /// Changes shown while the last status read `queued`.
    queued: u32,
    adds: u64,
}

impl Idle {
    const fn pass(&self) -> bool {
        self.unsent == 0 && (self.crossed || self.shown == CHANGES)
    }

    fn line(&self, order: &str) -> serde_json::Value {
        serde_json::json!({
            "order": order,
            "changes": CHANGES,
            "shown": self.shown,
            "unsent": self.unsent,
            "queued": self.queued,
            "adds": self.adds,
            "pass": self.pass(),
        })
    }
}

/// Whether the last status the core reported since `last` reads `online` with nothing queued.
fn idle(driven: &mut Driven, last: &mut bool) -> bool {
    for effect in driven.heard.replace(Vec::new()).into_iter().flatten() {
        if let CoreEffect::Status { status } = effect {
            *last = matches!(status.phase, ReplicationPhase::Online)
                && !status.queued
                && status.inflight_mutations == 0;
        }
    }
    *last
}

/// The `rows` reads the core's frames added so far, handed to the deployment or not.
fn adds(driven: &Driven, socket: &Socket) -> u64 {
    let pending = driven
        .wire
        .iter()
        .filter_map(|effect| match effect {
            CoreEffect::Send { message, .. } => {
                serde_json::from_str::<serde_json::Value>(message).ok()
            }
            _ => None,
        })
        .filter(|frame| frame["type"] == "ModifyQuerySet")
        .flat_map(|frame| {
            frame["modifications"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|change| change["type"] == "Add" && change["args"][0]["request"]["kind"] == "rows")
        .count() as u64;
    socket.sent.get("pull rows").copied().unwrap_or(0) + pending
}

/// Counts the change once its watch first shows `body`: whether replication then read `idle`
/// with no `rows` read added since `base`.
fn judge(
    driven: &mut Driven,
    socket: &Socket,
    body: &str,
    base: u64,
    last: &mut bool,
    judged: &mut bool,
    counted: &mut Idle,
) -> Result<(), String> {
    let now = idle(driven, last);
    if *judged || !shows(driven, body)? {
        return Ok(());
    }
    *judged = true;
    counted.shown += 1;
    if !now {
        counted.queued += 1;
    } else if adds(driven, socket) == base {
        counted.unsent += 1;
    }
    Ok(())
}

/// Whether the watch's last answer holds row 0 with `body`.
fn shows(driven: &Driven, body: &str) -> Result<bool, String> {
    let Some(shown) = driven.shown(1) else {
        return Ok(false);
    };
    let Value::Array(rows) = Value::decode(shown).map_err(|_| "an undecodable answer")? else {
        return Ok(false);
    };
    Ok(rows.iter().any(|row| {
        row.get("n") == Some(&Value::Float64(0.0))
            && row.get("body").and_then(Value::as_str) == Some(body)
    }))
}

fn idle_rows(pack: &str, program: &str, dir: &Path, crossed: bool) -> Result<Idle, String> {
    let order = if crossed { "crossed" } else { "answered" };
    let mut driven = Driven::opened(pack, &dir.join(order), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Idle, String> {
        driven.heard = Some(Vec::new());
        socket.answer(&mut driven)?;
        let run = format!("r:idle:{order}");
        socket.write(
            "watch:seed",
            &serde_json::json!({ "run": run, "count": ROWS, "bytes": BODY }),
        )?;
        let mut args = Object::new();
        args.insert("run", Value::String(run.clone()));
        args.insert("lo", Value::Float64(0.0));
        args.insert("hi", Value::Float64(f64::from(ROWS)));
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "watch:window", &Value::Object(args)),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let mut last = false;
        idle(&mut driven, &mut last);
        let mut counted = Idle {
            crossed,
            ..Idle::default()
        };
        for change in 0..CHANGES {
            let body = format!("changed:{change}:");
            let body = format!("{body:y<BODY$}");
            let base = adds(&driven, &socket);
            let mut judged = false;
            socket.write(
                "watch:bump",
                &serde_json::json!({ "run": run, "n": 0, "body": body }),
            )?;
            socket.moved(&mut driven)?;
            judge(
                &mut driven,
                &socket,
                &body,
                base,
                &mut last,
                &mut judged,
                &mut counted,
            )?;
            if !crossed || change < 2 || change + 1 == CHANGES {
                while socket.framed(&mut driven)? {
                    judge(
                        &mut driven,
                        &socket,
                        &body,
                        base,
                        &mut last,
                        &mut judged,
                        &mut counted,
                    )?;
                }
                if !judged {
                    return Err(format!("change {change} never showed"));
                }
            }
        }
        counted.adds = adds(&driven, &socket);
        Ok(counted)
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale idle <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/idle"),
        std::path::PathBuf::from,
    );
    let mut pass = true;
    for crossed in [false, true] {
        let order = if crossed { "crossed" } else { "answered" };
        let line = match idle_rows(pack, program, &dir, crossed) {
            Ok(idle) => {
                pass &= idle.pass();
                serde_json::json!({
                    "gate": "a watched read's change reads idle only once the rows read it owes is subscribed again",
                    "rows": ROWS,
                    "idle": idle.line(order),
                    "pass": idle.pass(),
                })
            }
            Err(error) => {
                pass = false;
                serde_json::json!({ "gate": format!("idle {order}"), "error": error, "pass": false })
            }
        };
        println!("gate {line}");
    }
    std::fs::remove_dir_all(&dir).ok();
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
