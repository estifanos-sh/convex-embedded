//! `refiled <pack> <socket> [dir]`: the `stored` product check's held page stage
//! (`packages/embedded/bench/stored.ts`) over the real kernel and driver and the bench
//! application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! A device watching a paper's outline, its page of blocks and the paper itself splits a block
//! the deployment's replay refuses, one it leaves unwritten, one the deployment appended that the
//! device holds no row of, which the deployment runs for it (docs/spec/mutations/online.yaml,
//! Unheld), and `AFTER` more, each after the last one's block refiled, left or landed, the
//! deployment's scheduled jobs run inline or after each answer: every block a split created on
//! the device leaves the outline by the id the device minted once its push is answered
//! (docs/spec/fields/lineage.yaml, Respelled; docs/spec/storage/ids.md, Settled), the forwarded
//! split's block is named by the deployment's id, which resolves the call once the device reads
//! it (docs/spec/sync/hosted.yaml, Resolved), and the outline and the page end holding the
//! deployment's blocks. As the check splits again the moment the outline shows the last split
//! settled, the eager cases run the next split then, the core's other frames still unanswered,
//! answered one at a time or together (`Socket::batched`); the early cases hand each mutation's
//! transition before its response, as Convex's sync worker does when a query its commit
//! invalidated reran first. A block still named, or a forwarded one never named, once the core
//! and the deployment quiet waits on an event that never comes.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Minted, Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const AFTER: u32 = 20;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn ids(answer: &Value) -> Vec<String> {
    let Value::Array(items) = answer else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            Value::String(id) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

fn shown(driven: &Driven, watch: u32) -> Option<Value> {
    driven
        .shown(watch)
        .and_then(|bytes| Value::decode(bytes).ok())
}

#[derive(Default)]
struct Refiled {
    /// Each split whose block the outline still named by the id the device minted once its push
    /// was answered, or did not name by the deployment's id once its forward was: its write and the
    /// outline.
    unrefiled: Vec<(String, Vec<String>)>,
    /// Each split the device's own run threw, as a client's promise rejects.
    thrown: Vec<(String, String)>,
    /// Each split the deployment ran for the device, answering its own id
    /// (docs/spec/mutations/online.yaml, Deployment).
    forwarded: Vec<String>,
    outline: usize,
    page: usize,
    deployed: usize,
    failures: Vec<String>,
}

impl Refiled {
    fn pass(&self) -> bool {
        self.unrefiled.is_empty()
            && self.failures.is_empty()
            && self.forwarded == ["forwarded"]
            && [self.outline, self.page, self.deployed]
                .iter()
                .all(|blocks| *blocks == AFTER as usize + 3)
    }
}

/// The paper the deployment creates, its control rows gating the first two splits, and its one
/// block: the paper's id and the block's.
fn papered(socket: &mut Socket) -> Result<(String, String), String> {
    let paper = socket.write("papers:create", &serde_json::json!({ "run": "r:refiled" }))?;
    let paper = paper
        .as_str()
        .ok_or_else(|| format!("papers:create answered {paper}"))?
        .to_owned();
    let control = format!("{paper}:ctl");
    socket.write(
        "watch:seed",
        &serde_json::json!({ "run": control, "count": 2, "bytes": 16 }),
    )?;
    socket.write(
        "watch:bump",
        &serde_json::json!({ "run": control, "n": 0, "body": "refuse" }),
    )?;
    socket.write(
        "watch:bump",
        &serde_json::json!({ "run": control, "n": 1, "body": "skip" }),
    )?;
    let first = socket.write(
        "papers:seed",
        &serde_json::json!({ "paper": paper, "texts": ["ab"] }),
    )?;
    let first = first[0]
        .as_str()
        .ok_or_else(|| format!("papers:seed answered {first}"))?
        .to_owned();
    socket.write(
        "papers:order",
        &serde_json::json!({ "paper": paper, "ids": [first] }),
    )?;
    Ok((paper, first))
}

/// The device's watches of the paper's outline, its page of blocks and the paper itself.
fn watched(driven: &mut Driven, paper: &str) -> Result<(), String> {
    let args = object(&[("paper", Value::String(paper.to_owned()))]);
    let mut paging = Object::new();
    paging.insert("numItems", Value::Float64(f64::from(4 * AFTER)));
    paging.insert("cursor", Value::Null);
    let paged = object(&[
        ("paper", Value::String(paper.to_owned())),
        ("paginationOpts", Value::Object(paging)),
    ]);
    driven.published = Some(Vec::new());
    driven.drive(vec![
        CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "papers:outline", &args),
            hosted: true,
        },
        CoreInput::Watch {
            watch: 2,
            provider: 0,
            request: request(CallKind::Query, "papers:page", &paged),
            hosted: true,
        },
        CoreInput::Watch {
            watch: 3,
            provider: 0,
            request: request(CallKind::Query, "papers:get", &args),
            hosted: true,
        },
    ])
}

/// How the gate answers the core after each split.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Answered {
    /// Every frame until the core and the deployment quiet, before the gate looks.
    Quiet,
    /// One socket or frame at a time, only until the outline drops the split's block.
    Stepped,
    /// Every frame the core sent at once (`Socket::batched`), only until the outline drops it.
    Batched,
}

/// A run of the stage: the deployment's scheduler held until a release or not, each mutation's
/// transition handed before its response or after, and how the core is answered.
struct Case {
    name: &'static str,
    scheduled: bool,
    early: bool,
    answered: Answered,
}

/// Whether the outline shows the split that answered `created` settled: a block the device minted
/// gone from it, and one the deployment ran the split for named in it, its fold following the
/// call's answer (docs/spec/sync/hosted.yaml, Resolved; docs/spec/fields/sequencer.yaml, Lag).
fn landed(driven: &Driven, created: &str) -> bool {
    let named = shown(driven, 1).is_some_and(|value| ids(&value).iter().any(|id| id == created));
    named == Minted::decode(created).is_none()
}

/// Answers the core as `case` does until its outline shows the split that answered `created`
/// settled (`landed`), as the check's next split runs once it does, a held scheduler's jobs run
/// only once nothing else is asked: whether it did not once the core and the deployment quieted.
fn eager(
    socket: &mut Socket,
    driven: &mut Driven,
    created: &str,
    case: &Case,
) -> Result<bool, String> {
    loop {
        if landed(driven, created) {
            return Ok(false);
        }
        let answered = match case.answered {
            Answered::Batched => socket.batched(driven)?,
            Answered::Quiet | Answered::Stepped => socket.step(driven)?,
        };
        if answered {
            continue;
        }
        if !case.scheduled || !socket.freed(driven)? {
            return Ok(true);
        }
    }
}

/// Calls `papers:split` of the block `id` under the control row `gate`: the call.
fn split(driven: &mut Driven, id: &str, gate: u32) -> Result<u32, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            "papers:split",
            &object(&[
                ("id", Value::String(id.to_owned())),
                ("at", Value::Float64(1.0)),
                ("base", Value::String("ab".to_owned())),
                ("gate", Value::Float64(f64::from(gate))),
            ]),
        ),
    }])?;
    Ok(call)
}

/// Answers the core as `case` does until the call `call` settles, as the check awaits each split:
/// one the deployment runs for the device settles only once its answer comes back.
fn resolved(
    socket: &mut Socket,
    driven: &mut Driven,
    call: u32,
    case: &Case,
) -> Result<Option<CoreAnswer>, String> {
    loop {
        if let Some(answer) = driven.settled(call) {
            return Ok(Some(answer));
        }
        let answered = match case.answered {
            Answered::Batched => socket.batched(driven)?,
            Answered::Quiet | Answered::Stepped => socket.step(driven)?,
        };
        if answered {
            continue;
        }
        if !case.scheduled || !socket.freed(driven)? {
            return Ok(driven.settled(call));
        }
    }
}

fn refiled(pack: &str, program: &str, dir: &Path, case: &Case) -> Result<Refiled, String> {
    let scheduled = case.scheduled;
    let eagerly = case.answered != Answered::Quiet;
    let mut socket = Socket::open(program)?;
    socket.early = case.early;
    let (paper, first) = papered(&mut socket)?;
    let mut driven = Driven::opened(pack, &dir.join(case.name), true, &|_| Ok(()))?;
    driven.heard = Some(Vec::new());
    let ran = (|| -> Result<Refiled, String> {
        socket.answer(&mut driven)?;
        watched(&mut driven, &paper)?;
        socket.answer(&mut driven)?;
        if scheduled {
            socket.hold()?;
        }
        let mut out = Refiled::default();
        let mut last = first;
        let writes = [("refused", 0), ("unwritten", 1), ("forwarded", 2)]
            .into_iter()
            .chain(std::iter::repeat_n(("after", 2), AFTER as usize));
        for (write, gate) in writes {
            if write == "forwarded" {
                last = unheld(&mut socket, &paper)?;
            }
            let call = split(&mut driven, &last, gate)?;
            if !eagerly {
                socket.answer(&mut driven)?;
                if scheduled {
                    socket.release(&mut driven)?;
                }
            }
            let created = match resolved(&mut socket, &mut driven, call, case)? {
                Some(CoreAnswer::Returned { value }) => match Value::decode(&value) {
                    Ok(Value::String(created)) => created,
                    _ => continue,
                },
                Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                    out.thrown.push((write.to_owned(), failure.message));
                    continue;
                }
                _ => {
                    out.thrown.push((write.to_owned(), "unsettled".to_owned()));
                    continue;
                }
            };
            if Minted::decode(&created).is_none() {
                out.forwarded.push(write.to_owned());
            }
            let unsettled = if eagerly {
                eager(&mut socket, &mut driven, &created, case)?
            } else {
                !landed(&driven, &created)
            };
            if unsettled {
                let outline = shown(&driven, 1).map_or_default(|value| ids(&value));
                out.unrefiled.push((write.to_owned(), outline));
            }
            if gate == 2 {
                last = created;
            }
        }
        if eagerly {
            socket.answer(&mut driven)?;
            if scheduled {
                socket.release(&mut driven)?;
            }
        }
        out.outline = shown(&driven, 1).map_or_default(|value| ids(&value).len());
        out.page = match shown(&driven, 2) {
            Some(Value::Object(page)) => match page.get("page") {
                Some(Value::Array(items)) => items.len(),
                _ => 0,
            },
            _ => 0,
        };
        out.deployed = deployed(&mut socket, &paper)?;
        out.failures = driven
            .heard
            .take()
            .into_iter()
            .flatten()
            .filter_map(|effect| match effect {
                CoreEffect::Status { status } => status.failure.map(|failure| failure.message),
                _ => None,
            })
            .collect();
        Ok(out)
    })();
    socket.close();
    drop(driven);
    ran
}

/// A block the deployment appends to the paper's body, which the device holds no row of until a
/// page delivers it: a split of it runs nothing on the device, and the deployment decides it
/// (docs/spec/mutations/online.yaml, Unheld).
fn unheld(socket: &mut Socket, paper: &str) -> Result<String, String> {
    let seeded = socket.write(
        "papers:seed",
        &serde_json::json!({ "paper": paper, "texts": ["ab"] }),
    )?;
    let block = seeded[0]
        .as_str()
        .ok_or_else(|| format!("papers:seed answered {seeded}"))?
        .to_owned();
    socket.write(
        "papers:order",
        &serde_json::json!({ "paper": paper, "ids": [block] }),
    )?;
    Ok(block)
}

fn deployed(socket: &mut Socket, paper: &str) -> Result<usize, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "papers:outline", "args": [{ "paper": paper }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    transition["modifications"][0]["value"]
        .as_array()
        .map(Vec::len)
        .ok_or_else(|| format!("papers:outline answered {transition}"))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale refiled <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/refiled"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    let cases = [
        ("inline", false, false, Answered::Quiet),
        ("scheduled", true, false, Answered::Quiet),
        ("eager", false, false, Answered::Stepped),
        ("eager scheduled", true, false, Answered::Stepped),
        ("early", false, true, Answered::Quiet),
        ("eager early", false, true, Answered::Stepped),
        ("eager coalesced", false, false, Answered::Batched),
        ("eager coalesced scheduled", true, false, Answered::Batched),
    ];
    for (name, scheduled, early, answered) in cases {
        let case = Case {
            name,
            scheduled,
            early,
            answered,
        };
        let pass = match refiled(pack, program, &dir, &case) {
            Ok(refiled) => {
                println!(
                    "refiled {}",
                    serde_json::json!({
                        "case": case.name,
                        "unrefiled": refiled.unrefiled,
                        "thrown": refiled.thrown,
                        "forwarded": refiled.forwarded,
                        "outline": refiled.outline,
                        "page": refiled.page,
                        "deployed": refiled.deployed,
                        "failures": refiled.failures,
                    })
                );
                refiled.pass()
            }
            Err(error) => {
                eprintln!("refiled {}: {error}", case.name);
                false
            }
        };
        if !pass {
            red.push(case.name);
        }
    }
    let pass = red.is_empty();
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "every block a split created on the device leaves a held outline by its minted id once its push is answered, a forwarded split's block is named by the deployment's id, and the outline and page end holding the deployment's blocks",
            "red": red,
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
