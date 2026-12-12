//! `agreed <pack> <socket> [dir]`: docs/spec/queries/watches.yaml, Landed, Late, Transition and
//! `OwnWrites` over the real kernel and driver and the bench application's deployment in process
//! (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). One device watches a sheet's outline
//! (its body's block ids), its blocks in pages, and the run's listing of sheet titles, as the notes
//! editor watches a page's outline, its blocks and its title. The blocks come in two pages, the
//! second from the device cursor the first answers (docs/spec/runtime/dispatch.yaml, Copied). It
//! adds, moves and removes blocks and types into the title online, then offline, then back, while
//! another client adds blocks; the deployment is answered at once, one frame at a time, all frames
//! together, or with each mutation's transition before its response.
//!
//! Judged at the end of every turn that published (the core's release, docs/spec/queries/watches.yaml,
//! Landed): the outline and the pages list the same blocks (`split`), no block stands in both
//! pages or twice in one (`doubled`, docs/spec/queries/pagination.yaml, Provisional), and once a
//! title keystroke of the device's settled, the listing shows it in every later turn (`stale`: a
//! read older than the device's own write).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

// The core numbers watches in the order they open, and publishes under its numbers.
const OUTLINE: u32 = 1;
const LISTING: u32 = 2;
const PAGE: u32 = 3;
/// The sheet and its blocks whole, as the device holds them to write offline.
const HELD: u32 = 5;
/// The page after `PAGE`, from the cursor `PAGE` first answered, as Convex's paginated hook loads
/// it, opened before `HELD` lands the sheet the page's handler reads first.
const NEXT: u32 = 4;
const TYPED: &str = "abcdefghijkl";

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn number(value: f64) -> Value {
    Value::Float64(value)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answered {
    Quiet,
    Stepped,
    Batched,
    Framed,
}

struct Case {
    name: &'static str,
    answered: Answered,
    early: bool,
}

const CASES: [Case; 5] = [
    Case {
        name: "quiet",
        answered: Answered::Quiet,
        early: false,
    },
    Case {
        name: "stepped",
        answered: Answered::Stepped,
        early: false,
    },
    Case {
        name: "batched",
        answered: Answered::Batched,
        early: false,
    },
    Case {
        name: "framed",
        answered: Answered::Framed,
        early: false,
    },
    Case {
        name: "early",
        answered: Answered::Stepped,
        early: true,
    },
];

#[derive(Default)]
struct Agreed {
    turns: usize,
    shown: usize,
    split: usize,
    doubled: usize,
    stale: usize,
    /// Each listing a turn showed, with the title keystrokes the device had settled by then.
    titles: Vec<(String, usize)>,
    examples: Vec<String>,
    failures: Vec<String>,
}

impl Agreed {
    fn pass(&self) -> bool {
        self.split == 0 && self.doubled == 0 && self.stale == 0 && self.failures.is_empty()
    }

    fn example(&mut self, said: String) {
        if self.examples.len() < 4 {
            self.examples.push(said);
        }
    }
}

fn decoded(bytes: Option<&[u8]>) -> Option<Value> {
    bytes.and_then(|bytes| Value::decode(bytes).ok())
}

fn ids(value: &Value) -> Vec<String> {
    let Value::Array(items) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn paged(value: &Value) -> Option<Vec<String>> {
    let Some(Value::Array(rows)) = value.get("page") else {
        return None;
    };
    Some(
        rows.iter()
            .filter_map(|row| row.get("_id").and_then(Value::as_str).map(str::to_owned))
            .collect(),
    )
}

fn title(value: &Value) -> Option<String> {
    let Value::Array(sheets) = value else {
        return None;
    };
    sheets.first()?.get("title")?.as_str().map(str::to_owned)
}

/// Judges every turn the core published since `from`: `typed` is the title keystrokes settled
/// before each judged turn began.
fn judge(driven: &Driven, from: usize, typed: usize, agreed: &mut Agreed, stage: &str) {
    let Some(turns) = driven.turns.as_ref() else {
        return;
    };
    for held in turns.iter().skip(from) {
        agreed.turns += 1;
        if let Some(listing) = decoded(held.get(&LISTING).map(Vec::as_slice))
            .as_ref()
            .and_then(title)
        {
            let shows = listing.chars().count();
            if shows < typed || !TYPED.starts_with(&listing) {
                agreed.stale += 1;
                agreed.example(format!(
                    "{stage}: listing {listing:?} after {typed} keystrokes"
                ));
            }
        }
        let (Some(outline), Some(first)) = (
            decoded(held.get(&OUTLINE).map(Vec::as_slice)),
            decoded(held.get(&PAGE).map(Vec::as_slice)),
        ) else {
            continue;
        };
        let Some(mut page) = paged(&first) else {
            continue;
        };
        if first.get("isDone") == Some(&Value::Boolean(false)) {
            page.extend(
                decoded(held.get(&NEXT).map(Vec::as_slice))
                    .as_ref()
                    .and_then(paged)
                    .unwrap_or_default(),
            );
        }
        agreed.shown += 1;
        let listed: BTreeSet<String> = ids(&outline).into_iter().collect();
        let pages: BTreeSet<String> = page.iter().cloned().collect();
        if pages.len() != page.len() {
            agreed.doubled += 1;
            agreed.example(format!("{stage}: doubled {page:?}"));
        }
        if listed != pages {
            agreed.split += 1;
            agreed.example(format!("{stage}: outline {listed:?} pages {pages:?}"));
        }
    }
}

fn step(socket: &mut Socket, driven: &mut Driven, case: &Case) -> Result<bool, String> {
    match case.answered {
        Answered::Quiet => Ok(socket.answer(driven)? > 0),
        Answered::Batched => socket.batched(driven),
        Answered::Framed => socket.framed(driven),
        Answered::Stepped => socket.step(driven),
    }
}

/// Calls `name` and answers the deployment as `case` does until the call settles.
fn call(
    socket: &mut Socket,
    driven: &mut Driven,
    case: &Case,
    name: &str,
    args: &Value,
) -> Result<CoreAnswer, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, name, args),
    }])?;
    loop {
        if let Some(answer) = driven.settled(call) {
            return Ok(answer);
        }
        if !step(socket, driven, case)? {
            return driven
                .settled(call)
                .ok_or_else(|| format!("{name} never settled"));
        }
    }
}

fn watch(driven: &mut Driven, watch: u32, name: &str, args: &Value) -> Result<(), String> {
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(CallKind::Query, name, args),
        hosted: true,
    }])
}

#[expect(
    clippy::too_many_lines,
    reason = "one scenario: online, offline, back, another writer"
)]
fn agreed(pack: &str, program: &str, dir: &Path, case: &Case) -> Result<Agreed, String> {
    let run = format!("agreed-{}", case.name);
    let mut socket = Socket::open(program)?;
    socket.early = case.early;
    socket.write(
        "structured:create",
        &serde_json::json!({ "run": run, "name": run }),
    )?;
    for at in 0..4 {
        socket.write(
            "structured:add",
            &serde_json::json!({ "run": run, "at": at, "content": format!("seed {at}") }),
        )?;
    }
    let mut driven = Driven::opened(pack, &dir.join(case.name), true, &|_| Ok(()))?;
    let ran = (|| -> Result<Agreed, String> {
        socket.answer(&mut driven)?;
        let by_run = object(&[("run", text(&run))]);
        watch(&mut driven, OUTLINE, "structured:outline", &by_run)?;
        watch(&mut driven, LISTING, "structured:listing", &by_run)?;
        let first = object(&[
            ("run", text(&run)),
            (
                "paginationOpts",
                object(&[("numItems", number(2.0)), ("cursor", Value::Null)]),
            ),
        ]);
        watch(&mut driven, PAGE, "structured:page", &first)?;
        socket.answer(&mut driven)?;
        let cursor = decoded(driven.shown(PAGE))
            .and_then(|page| page.get("continueCursor").cloned())
            .ok_or("the first page answered no cursor")?;
        let next = object(&[
            ("run", text(&run)),
            (
                "paginationOpts",
                object(&[("numItems", number(64.0)), ("cursor", cursor)]),
            ),
        ]);
        watch(&mut driven, NEXT, "structured:page", &next)?;
        socket.answer(&mut driven)?;
        if driven.shown(NEXT).is_none() {
            return Err(format!(
                "the second page never answered: {:?}",
                driven.refused(NEXT)
            ));
        }
        watch(&mut driven, HELD, "structured:held", &by_run)?;
        socket.answer(&mut driven)?;
        driven.turns = Some(Vec::new());

        let mut out = Agreed::default();
        let mut typed = 0usize;
        let mut judged = 0usize;
        let mut wrote = String::new();
        let mut ran = |socket: &mut Socket,
                       driven: &mut Driven,
                       out: &mut Agreed,
                       typed: &mut usize,
                       stage: &str,
                       name: &str,
                       args: Value|
         -> Result<(), String> {
            let answer = call(socket, driven, case, name, &args)?;
            if let CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } = &answer {
                out.failures
                    .push(format!("{stage} {name}: {}", failure.message));
            }
            judge(driven, judged, *typed, out, &format!("{stage} {name}"));
            judged = driven.turns.as_ref().map_or(0, Vec::len);
            if name == "structured:retitle" && matches!(answer, CoreAnswer::Returned { .. }) {
                *typed += 1;
                if let Some(Value::String(key)) = args.get("text") {
                    wrote.push_str(key);
                }
            }
            Ok(())
        };
        let mut keys = TYPED.chars();
        for stage in ["online", "offline"] {
            if stage == "offline" {
                driven.drive(vec![CoreInput::Network { online: false }])?;
                socket.drop_queued();
            }
            for index in 0..4u32 {
                let at = f64::from(index * 2 % 5);
                let content = format!("{stage} {index}");
                ran(
                    &mut socket,
                    &mut driven,
                    &mut out,
                    &mut typed,
                    stage,
                    "structured:add",
                    object(&[
                        ("run", text(&run)),
                        ("at", number(at)),
                        ("content", text(&content)),
                    ]),
                )?;
                let key = keys.next().ok_or("out of keys")?;
                let at = f64::from(u32::try_from(typed).unwrap_or(u32::MAX));
                ran(
                    &mut socket,
                    &mut driven,
                    &mut out,
                    &mut typed,
                    stage,
                    "structured:retitle",
                    object(&[
                        ("run", text(&run)),
                        ("at", number(at)),
                        ("text", text(&key.to_string())),
                    ]),
                )?;
            }
            ran(
                &mut socket,
                &mut driven,
                &mut out,
                &mut typed,
                stage,
                "structured:move",
                object(&[
                    ("run", text(&run)),
                    ("from", number(0.0)),
                    ("to", number(3.0)),
                ]),
            )?;
            ran(
                &mut socket,
                &mut driven,
                &mut out,
                &mut typed,
                stage,
                "structured:remove",
                object(&[("run", text(&run)), ("index", number(2.0))]),
            )?;
            if stage == "online" {
                socket.write(
                    "structured:add",
                    &serde_json::json!({ "run": run, "at": 1, "content": "another" }),
                )?;
                socket.moved(&mut driven)?;
                while step(&mut socket, &mut driven, case)? {}
            }
        }
        driven.drive(vec![CoreInput::Network { online: true }])?;
        for key in keys {
            let at = f64::from(u32::try_from(typed).unwrap_or(u32::MAX));
            ran(
                &mut socket,
                &mut driven,
                &mut out,
                &mut typed,
                "back",
                "structured:retitle",
                object(&[
                    ("run", text(&run)),
                    ("at", number(at)),
                    ("text", text(&key.to_string())),
                ]),
            )?;
        }
        socket.answer(&mut driven)?;
        judge(&driven, judged, typed, &mut out, "back");
        for (listing, typed) in std::mem::take(&mut out.titles) {
            if listing.chars().count() < typed || !wrote.starts_with(&listing) {
                out.stale += 1;
                out.example(format!(
                    "listing {listing:?} after {typed} keystrokes of {wrote:?}"
                ));
            }
        }
        let outline = decoded(driven.shown(OUTLINE)).map_or_else(Vec::new, |outline| ids(&outline));
        let deployed = socket
            .rows("blocks")?
            .into_iter()
            .filter(|row| row["run"] == run.as_str())
            .count();
        // docs/spec/storage/ids.md, First: the device names a block it inserted by the id it minted
        // for the store's life, so the outline ends holding each block once, under whichever id.
        let distinct = outline.iter().collect::<BTreeSet<_>>().len();
        if outline.len() != deployed || distinct != deployed {
            out.failures.push(format!(
                "the outline ended {outline:?}, the deployment holding {deployed} blocks"
            ));
        }
        Ok(out)
    })();
    socket.close();
    ran
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale agreed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("agreed"),
        PathBuf::from,
    );
    let mut failed = false;
    for case in &CASES {
        match agreed(pack, program, &dir, case) {
            Ok(agreed) => {
                let pass = agreed.pass();
                failed |= !pass;
                println!(
                    "agreed {}: {} turns {}, shown {}, split {}, doubled {}, stale {}{}{}",
                    case.name,
                    if pass { "held" } else { "RED" },
                    agreed.turns,
                    agreed.shown,
                    agreed.split,
                    agreed.doubled,
                    agreed.stale,
                    if agreed.examples.is_empty() {
                        String::new()
                    } else {
                        format!(" e.g. {:?}", agreed.examples)
                    },
                    if agreed.failures.is_empty() {
                        String::new()
                    } else {
                        format!(" failures {:?}", agreed.failures)
                    },
                );
            }
            Err(error) => {
                failed = true;
                println!("agreed {}: RED {error}", case.name);
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
