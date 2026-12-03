//! `resent <pack> <socket> [dir]`: the `blocks` check's typing (`packages/embedded/bench/blocks.ts`)
//! in process, over the deployment's own code (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! Offline, the device inserts a row and patches a plain field of it by the id it minted: one call
//! whose second record names the first's insert only in its arguments, one run, which binds that
//! id (docs/spec/mutations/replay.yaml, Runs). Then it types the check's first two blocks online,
//! a keystroke at a time and never waiting on the deployment; offline it splits the second, inserts
//! a block after the one the split answered and types into it; offline again it inserts a block,
//! types into it, splits it and types into the block the split answered; offline last it inserts
//! three blocks, the first after that block by the id the split answered, each after the one before
//! it minted, and types into the last. Each time it is raised, the deployment runs its first push
//! and the answer is lost with its socket, so the device sends the call again on its next
//! connection. Its `reset` case first stamps the deployment's state with another contract before
//! the stage that splits, as the check's reset stage does, so that stage's calls are replayed past
//! the reset under ids minted again, and the id the split answered reaches its block through the
//! rename (docs/spec/storage/ids.md, Renamed). Last it types into the first block by the id its
//! insert answered, which settled before the reset: online, then offline, then raised, so that id
//! reaches its row after the reset as before it (docs/spec/sync/reset.md, Ids). Each record sent again
//! is answered from its receipt, the claim it settled under (docs/spec/mutations/admission.yaml,
//! Resend, Claim): judged, no write settles refused, a refusal carries its code's text, and the
//! device's watches show the deployment's every keystroke. Each push the deployment failed is
//! reported by its code and message, and none fails `EMBEDDED_INVARIANT`, a deployment fault the
//! device would hide by halving the call (docs/spec/sync/push.yaml, Untyped).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput, Outcome, TickEvent};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// A wire contract no build of this tree speaks (`packages/embedded/bench/linear/tamper.ts`).
const FOREIGN: &str = "0000000000000000000000000000000000000000000000000000000000000000";
/// The reconnects the gate runs the device through once its answer was lost.
const RECONNECTS: u32 = 4;
/// The blocks the last offline stage inserts, each after the one before it minted.
const CHAINED: usize = 3;
/// Typed online last into the first block, named by the id its insert answered before the reset.
const AGAIN: &str = " again";
/// Typed into the first block offline after [`AGAIN`].
const OFFLINE: &str = " offline";

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

struct Resent {
    case: &'static str,
    lost: u64,
    pushes: u64,
    refused: Vec<String>,
    failed: Vec<String>,
    texts: Vec<String>,
    failures: Vec<String>,
}

impl Resent {
    fn pass(&self, expected: &[&str]) -> bool {
        self.lost == 5
            && self.refused.is_empty()
            && !self
                .failed
                .iter()
                .any(|failed| failed.starts_with("EMBEDDED_INVARIANT"))
            && self.failures.is_empty()
            && self.texts == expected
    }
}

/// Types `typed` into block `id` a keystroke at a time from `from`: the text it ends on.
fn typing(
    driven: &mut Driven,
    socket: &mut Socket,
    id: &Value,
    from: &str,
    typed: &str,
) -> Result<String, String> {
    let mut text = from.to_owned();
    for scalar in typed.chars() {
        socket.step(driven)?;
        let base = text.clone();
        text.push(scalar);
        driven.call(
            CallKind::Mutation,
            "papers:type",
            &object(&[
                ("id", id.clone()),
                ("text", Value::String(text.clone())),
                ("base", Value::String(base)),
            ]),
        )?;
    }
    Ok(text)
}

fn insert(driven: &mut Driven, paper: &str, after: Value) -> Result<Value, String> {
    driven
        .call(
            CallKind::Mutation,
            "papers:insert",
            &object(&[
                ("paper", Value::String(paper.to_owned())),
                ("after", after),
                ("text", Value::String(String::new())),
            ]),
        )?
        .ok_or_else(|| "papers:insert did not settle".to_owned())
}

/// Enter at `at` of block `id`'s text `base`: the block the split answered.
fn split(driven: &mut Driven, id: &Value, at: usize, base: String) -> Result<Value, String> {
    let at = u32::try_from(at).map_err(|_| "a split past a block's text".to_owned())?;
    driven
        .call(
            CallKind::Mutation,
            "papers:split",
            &object(&[
                ("id", id.clone()),
                ("at", Value::Float64(f64::from(at))),
                ("base", Value::String(base)),
            ]),
        )?
        .ok_or_else(|| "papers:split did not settle".to_owned())
}

/// The texts of the blocks the device's watches of the paper show, in its outline's order: the
/// deployment's copy, once the device is online and idle (Principle 4).
fn shown(driven: &Driven) -> Result<Vec<String>, String> {
    let decoded = |watch: u32| {
        driven
            .shown(watch)
            .map(Value::decode)
            .transpose()
            .map_err(|_| format!("watch {watch} answered an undecodable value"))
    };
    let Some(Value::Array(order)) = decoded(1)? else {
        return Err("the outline watch answered no list".to_owned());
    };
    let page = match decoded(3)? {
        Some(Value::Object(page)) => match page.get("page") {
            Some(Value::Array(blocks)) => blocks.clone(),
            _ => return Err("the page watch answered no page".to_owned()),
        },
        _ => return Err("the page watch answered nothing".to_owned()),
    };
    let text = |block: &Value| match block {
        Value::Object(block) => match block.get("content") {
            Some(Value::Object(content)) => match content.get("text") {
                Some(Value::String(text)) => Some(text.clone()),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    };
    let id = |block: &Value| match block {
        Value::Object(block) => block.get("_id").cloned(),
        _ => None,
    };
    Ok(order
        .iter()
        .map(|each| {
            page.iter()
                .find(|block| id(block).as_ref() == Some(each))
                .and_then(text)
                .unwrap_or_else(|| "<missing>".to_owned())
        })
        .collect())
}

/// The device raised, its first push run and its answer lost with the socket, then reconnected
/// until the deployment has answered everything.
fn raised(driven: &mut Driven, socket: &mut Socket) -> Result<(), String> {
    driven.drive(vec![CoreInput::Network { online: true }])?;
    if !socket.lost(driven)? {
        return Err("the device sent no push whose answer could be lost".to_owned());
    }
    for _ in 0..RECONNECTS {
        driven.step += 60_000;
        driven.drive(Vec::new())?;
        socket.answer(driven)?;
    }
    Ok(())
}

/// Offline, a row inserted and a plain field of it patched by the id the device minted, one run
/// of one call; raised, its answer lost.
fn bound(driven: &mut Driven, socket: &mut Socket, case: &str) -> Result<(), String> {
    driven.drive(vec![CoreInput::Network { online: false }])?;
    let born = driven
        .call(
            CallKind::Mutation,
            "borns:insert",
            &object(&[
                ("run", Value::String(format!("r:resent:{case}"))),
                ("how", Value::String("alone".to_owned())),
                ("field", Value::String("text".to_owned())),
                ("last", Value::String("born".to_owned())),
            ]),
        )?
        .ok_or("borns:insert did not settle")?;
    driven.call(
        CallKind::Mutation,
        "borns:put",
        &object(&[
            ("id", born),
            ("field", Value::String("tag".to_owned())),
            ("value", Value::String("put".to_owned())),
        ]),
    )?;
    raised(driven, socket)
}

/// The paper's outline, the paper and its first page, each watched hosted.
fn watched(driven: &mut Driven, paper: &str) -> Result<(), String> {
    let args = object(&[("paper", Value::String(paper.to_owned()))]);
    let paged = object(&[
        ("paper", Value::String(paper.to_owned())),
        (
            "paginationOpts",
            object(&[("numItems", Value::Float64(100.0)), ("cursor", Value::Null)]),
        ),
    ]);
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
            request: request(CallKind::Query, "papers:get", &args),
            hosted: true,
        },
        CoreInput::Watch {
            watch: 3,
            provider: 0,
            request: request(CallKind::Query, "papers:page", &paged),
            hosted: true,
        },
    ])?;
    Ok(())
}

/// The writes the device settled refused, each with its code and text, and the failures its
/// statuses stated.
fn heard(driven: &mut Driven) -> (Vec<String>, Vec<String>) {
    let mut refused = Vec::new();
    let mut failures = Vec::new();
    for effect in driven.heard.take().into_iter().flatten() {
        match effect {
            CoreEffect::Tick { tick } => {
                for event in tick.events {
                    if let TickEvent::Settlement { settlement } = event
                        && settlement.outcome != Outcome::Applied
                    {
                        refused.push(format!(
                            "{} {} {}: {}",
                            settlement.function_name,
                            settlement.mutation_id,
                            settlement.code.unwrap_or_default(),
                            settlement
                                .cause
                                .map_or_else(|| "no text".to_owned(), |cause| cause.message),
                        ));
                    }
                }
            }
            CoreEffect::Status { status } => {
                failures.extend(status.failure.map(|failure| failure.message));
            }
            _ => {}
        }
    }
    (refused, failures)
}

fn resent(pack: &str, program: &str, dir: &Path, reset: bool) -> Result<Resent, String> {
    let case = if reset { "reset" } else { "plain" };
    let mut socket = Socket::open(program)?;
    let paper = socket.write(
        "papers:create",
        &serde_json::json!({ "run": format!("r:resent:{case}") }),
    )?;
    let paper = paper
        .as_str()
        .ok_or_else(|| format!("papers:create answered {paper}"))?
        .to_owned();
    let mut driven = Driven::opened(pack, &dir.join(case), true, &|_| Ok(()))?;
    let ran = (|| -> Result<Resent, String> {
        socket.answer(&mut driven)?;
        watched(&mut driven, &paper)?;
        socket.answer(&mut driven)?;
        driven.heard = Some(Vec::new());
        bound(&mut driven, &mut socket, case)?;
        let first = insert(&mut driven, &paper, Value::Null)?;
        let head = typing(
            &mut driven,
            &mut socket,
            &first,
            "",
            "This is someone typing",
        )?;
        let second = split(&mut driven, &first, head.chars().count(), head.clone())?;
        let king = typing(&mut driven, &mut socket, &second, "", "I am king")?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        let third = split(&mut driven, &second, 9, king)?;
        let fourth = insert(&mut driven, &paper, third)?;
        typing(
            &mut driven,
            &mut socket,
            &fourth,
            "",
            "this is not actually syncing",
        )?;
        raised(&mut driven, &mut socket)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        if reset {
            socket.stamp(FOREIGN, false)?;
        }
        let fifth = insert(&mut driven, &paper, Value::Null)?;
        let typed = typing(&mut driven, &mut socket, &fifth, "", "after the reset")?;
        let sixth = split(&mut driven, &fifth, typed.chars().count(), typed)?;
        typing(&mut driven, &mut socket, &sixth, "", "and still typing")?;
        raised(&mut driven, &mut socket)?;
        let mut chained = sixth;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        for _ in 0..CHAINED {
            chained = insert(&mut driven, &paper, chained)?;
        }
        typing(&mut driven, &mut socket, &chained, "", "chained")?;
        raised(&mut driven, &mut socket)?;
        let again = typing(&mut driven, &mut socket, &first, &head, AGAIN)
            .map_err(|error| format!("online, by the first block's id: {error}"))?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        typing(&mut driven, &mut socket, &first, &again, OFFLINE)
            .map_err(|error| format!("offline, by the first block's id: {error}"))?;
        raised(&mut driven, &mut socket)?;
        let (refused, failures) = heard(&mut driven);
        Ok(Resent {
            case,
            lost: socket.sent.get("lost push").copied().unwrap_or(0),
            pushes: socket.sent.get("Mutation").copied().unwrap_or(0),
            refused,
            failed: std::mem::take(&mut socket.failed),
            texts: shown(&driven)?,
            failures,
        })
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale resent <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/resent"),
        std::path::PathBuf::from,
    );
    let expected = [
        "after the reset",
        "and still typing",
        "",
        "",
        "chained",
        "This is someone typing again offline",
        "I am king",
        "",
        "this is not actually syncing",
    ];
    let mut red = Vec::new();
    for reset in [false, true] {
        match resent(pack, program, &dir, reset) {
            Ok(resent) => {
                let pass = resent.pass(&expected);
                println!(
                    "resent {}",
                    serde_json::json!({
                        "case": resent.case,
                        "lost": resent.lost,
                        "pushes": resent.pushes,
                        "refused": resent.refused,
                        "failed": resent.failed,
                        "texts": resent.texts,
                        "failures": resent.failures,
                        "pass": pass,
                    })
                );
                if !pass {
                    red.push(resent.case);
                }
            }
            Err(error) => {
                eprintln!("resent {}: {error}", if reset { "reset" } else { "plain" });
                red.push(if reset { "reset" } else { "plain" });
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a call whose answer is lost with its socket, a run binding an id an earlier record of it inserted among its records, is answered again from each record's receipt: no push fails EMBEDDED_INVARIANT, no write settles refused and the deployment holds every keystroke",
            "red": red,
            "pass": red.is_empty(),
        })
    );
    if red.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
