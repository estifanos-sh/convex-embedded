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
//! invalidated reran first; the framed cases hand each frame the deployment answered in a run of
//! its own, as a socket's messages arrive apart, so the next split can run between a push's answer
//! and the transition that releases its rows. The rewritten cases split the block the refused and
//! the unwritten splits rewrote, with no unheld block between, as the check does: the device runs
//! every one of them itself, the unwritten split's record leaving its fields' view only with the
//! rows it wrote (docs/spec/fields/log.yaml, Prepared), never a row half its write. A block still
//! named, or a forwarded one never named, once the core and the deployment quiet waits on an
//! event that never comes.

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
    fn pass(&self, forced: bool) -> bool {
        let forwarded: &[&str] = if forced { &["forwarded"] } else { &[] };
        let blocks = AFTER as usize + 1 + 2 * usize::from(forced);
        self.unrefiled.is_empty()
            && self.thrown.is_empty()
            && self.failures.is_empty()
            && self.forwarded == forwarded
            && [self.outline, self.page, self.deployed]
                .iter()
                .all(|shown| *shown == blocks)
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
    /// One frame the deployment answered at a time (`Socket::framed`), each in a run of its own,
    /// only until the outline drops it.
    Framed,
}

/// A run of the stage: the deployment's scheduler held until a release or not, each mutation's
/// transition handed before its response or after, how the core is answered, and whether a split
/// of an unheld block comes between the unwritten split and the rest, or the rest split the block
/// the refused and the unwritten splits rewrote, as the check does.
#[expect(
    clippy::struct_excessive_bools,
    reason = "a case is a row of independent switches, as `CASES` lists them"
)]
struct Case {
    name: &'static str,
    scheduled: bool,
    early: bool,
    answered: Answered,
    forced: bool,
    /// Whether the core closes and reopens over its store once the unwritten split's push is
    /// answered and before the transition after it, as a relaunch between them does.
    reopened: bool,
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
            Answered::Framed => socket.framed(driven)?,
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
            Answered::Framed => socket.framed(driven)?,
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
        let forwarded = case.forced.then_some(("forwarded", 2));
        let writes = [("refused", 0), ("unwritten", 1)]
            .into_iter()
            .chain(forwarded)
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
            let answer = resolved(&mut socket, &mut driven, call, case)?;
            if case.reopened && write == "unwritten" {
                reopen(&mut socket, &mut driven, &paper, answer.as_ref(), &mut out)?;
            }
            let created = match answer {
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
        let heard = driven.heard.take().into_iter().flatten();
        out.failures.extend(heard.filter_map(|effect| match effect {
            CoreEffect::Status { status } => status.failure.map(|failure| failure.message),
            _ => None,
        }));
        Ok(out)
    })();
    socket.close();
    drop(driven);
    ran
}

/// Whether the device's own run of a split throws when it runs between the answer and the
/// transition of its keystroke into a block another client typed into first, which the device had
/// not read, so the deployment's replay of the keystroke diverges from the device's: `ran`, the
/// answer the deployment gave for a forwarded split, or the failure its run threw.
fn corrected(pack: &str, program: &str, dir: &Path) -> Result<String, String> {
    let mut socket = Socket::open(program)?;
    let (paper, first) = papered(&mut socket)?;
    let mut driven = Driven::opened(pack, &dir.join("corrected"), true, &|_| Ok(()))?;
    let ran = (|| -> Result<String, String> {
        socket.answer(&mut driven)?;
        watched(&mut driven, &paper)?;
        socket.answer(&mut driven)?;
        socket.write(
            "papers:type",
            &serde_json::json!({ "id": first, "text": "abc", "base": "ab" }),
        )?;
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "papers:type",
                &object(&[
                    ("id", Value::String(first.clone())),
                    ("text", Value::String("Xab".to_owned())),
                    ("base", Value::String("ab".to_owned())),
                ]),
            ),
        }])?;
        if !socket.framed_answer(&mut driven)? {
            return Err("the keystroke's push was never answered".to_owned());
        }
        let call = split(&mut driven, &first, 2)?;
        let case = Case {
            name: "corrected",
            scheduled: false,
            early: false,
            answered: Answered::Framed,
            forced: false,
            reopened: false,
        };
        Ok(match resolved(&mut socket, &mut driven, call, &case)? {
            Some(CoreAnswer::Returned { value }) => match Value::decode(&value) {
                Ok(Value::String(created)) if Minted::decode(&created).is_some() => {
                    "ran".to_owned()
                }
                Ok(other) => format!("forwarded {other:?}"),
                Err(error) => error.to_string(),
            },
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => failure.message,
            _ => "unsettled".to_owned(),
        })
    })();
    socket.close();
    drop(driven);
    ran
}

/// Closes and reopens the core once the unwritten split's push is answered, before the
/// transition after it, and watches the paper again: a failure where the split's block, `answer`,
/// already left the outline, so the reopen came after its rows were released.
fn reopen(
    socket: &mut Socket,
    driven: &mut Driven,
    paper: &str,
    answer: Option<&CoreAnswer>,
    out: &mut Refiled,
) -> Result<(), String> {
    if !socket.framed_answer(driven)? {
        return Err("the unwritten split's push was never answered".to_owned());
    }
    let minted = match answer {
        Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
        _ => None,
    };
    if let Some(Value::String(minted)) = minted
        && landed(driven, &minted)
    {
        out.failures
            .push("the unwritten split's block left before the reopen".to_owned());
    }
    socket.drop_queued();
    driven.reopen()?;
    driven.heard = Some(Vec::new());
    online(driven, socket)?;
    watched(driven, paper)?;
    socket.answer(driven)?;
    Ok(())
}

/// Brings a reopened core online: its driver starts on the reconnect backoff
/// (docs/spec/sync/replication.yaml, Terminal), so its wake, past the longest backoff, connects it.
fn online(driven: &mut Driven, socket: &mut Socket) -> Result<(), String> {
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    for _ in 0..2 {
        driven.step += 60_000;
        driven.drive(Vec::new())?;
        socket.answer(driven)?;
    }
    Ok(())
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

/// Each case: its name, whether the scheduler is held, whether transitions come early, how the
/// core is answered, whether an unheld block's split comes between, and whether the core reopens
/// between the unwritten split's answer and the transition after it.
const CASES: [(&str, bool, bool, Answered, bool, bool); 24] = [
    ("inline", false, false, Answered::Quiet, true, false),
    ("scheduled", true, false, Answered::Quiet, true, false),
    ("eager", false, false, Answered::Stepped, true, false),
    (
        "eager scheduled",
        true,
        false,
        Answered::Stepped,
        true,
        false,
    ),
    ("early", false, true, Answered::Quiet, true, false),
    ("eager early", false, true, Answered::Stepped, true, false),
    (
        "eager coalesced",
        false,
        false,
        Answered::Batched,
        true,
        false,
    ),
    (
        "eager coalesced scheduled",
        true,
        false,
        Answered::Batched,
        true,
        false,
    ),
    ("rewritten", false, false, Answered::Quiet, false, false),
    (
        "scheduled rewritten",
        true,
        false,
        Answered::Quiet,
        false,
        false,
    ),
    (
        "eager rewritten",
        false,
        false,
        Answered::Stepped,
        false,
        false,
    ),
    (
        "eager scheduled rewritten",
        true,
        false,
        Answered::Stepped,
        false,
        false,
    ),
    (
        "early rewritten",
        false,
        true,
        Answered::Quiet,
        false,
        false,
    ),
    (
        "eager early rewritten",
        false,
        true,
        Answered::Stepped,
        false,
        false,
    ),
    (
        "eager coalesced rewritten",
        false,
        false,
        Answered::Batched,
        false,
        false,
    ),
    (
        "eager coalesced scheduled rewritten",
        true,
        false,
        Answered::Batched,
        false,
        false,
    ),
    ("framed", false, false, Answered::Framed, true, false),
    (
        "framed scheduled",
        true,
        false,
        Answered::Framed,
        true,
        false,
    ),
    ("framed early", false, true, Answered::Framed, true, false),
    (
        "framed rewritten",
        false,
        false,
        Answered::Framed,
        false,
        false,
    ),
    (
        "framed scheduled rewritten",
        true,
        false,
        Answered::Framed,
        false,
        false,
    ),
    (
        "framed early rewritten",
        false,
        true,
        Answered::Framed,
        false,
        false,
    ),
    (
        "framed rewritten reopened",
        false,
        false,
        Answered::Framed,
        false,
        true,
    ),
    (
        "framed scheduled rewritten reopened",
        true,
        false,
        Answered::Framed,
        false,
        true,
    ),
];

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
    for (name, scheduled, early, answered, forced, reopened) in CASES {
        let case = Case {
            name,
            scheduled,
            early,
            answered,
            forced,
            reopened,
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
                refiled.pass(case.forced)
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
    match corrected(pack, program, &dir) {
        Ok(split) => {
            println!(
                "refiled {}",
                serde_json::json!({ "case": "corrected", "split": split })
            );
            if split != "ran" {
                red.push("corrected");
            }
        }
        Err(error) => {
            eprintln!("refiled corrected: {error}");
            red.push("corrected");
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
