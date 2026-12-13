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
        driven.turns = Some(Vec::new());

        let mut out = Agreed::default();
        let mut typed = 0usize;
        let mut judged = 0usize;
        let mut wrote = String::new();
        for (name, args) in [
            (
                "structured:remove",
                serde_json::json!({ "run": run, "index": 0 }),
            ),
            (
                "structured:add",
                serde_json::json!({ "run": run, "at": 0, "content": "early 0" }),
            ),
        ] {
            socket.write(name, &args)?;
            socket.moved(&mut driven)?;
            while step(&mut socket, &mut driven, case)? {}
            judge(&driven, judged, typed, &mut out, name);
            judged = driven.turns.as_ref().map_or(0, Vec::len);
        }
        watch(&mut driven, HELD, "structured:held", &by_run)?;
        while step(&mut socket, &mut driven, case)? {}
        judge(&driven, judged, typed, &mut out, "held");
        judged = driven.turns.as_ref().map_or(0, Vec::len);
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

fn page_rows(value: &Value) -> Option<Vec<(String, f64)>> {
    let Some(Value::Array(rows)) = value.get("page") else {
        return None;
    };
    rows.iter()
        .map(|row| {
            let id = row.get("_id")?.as_str()?.to_owned();
            let Value::Float64(n) = row.get("n")? else {
                return None;
            };
            Some((id, *n))
        })
        .collect()
}

fn same_ns(left: &[f64], right: &[f64]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| a.to_bits() == b.to_bits())
}

fn judge_pages(
    driven: &Driven,
    from: usize,
    (first, second): (u32, u32),
    allowed: &[&[f64]],
    agreed: &mut Agreed,
    stage: &str,
) {
    let Some(turns) = driven.turns.as_ref() else {
        return;
    };
    for held in turns.iter().skip(from) {
        agreed.turns += 1;
        let (Some(head), Some(tail)) = (
            decoded(held.get(&first).map(Vec::as_slice)).and_then(|value| page_rows(&value)),
            decoded(held.get(&second).map(Vec::as_slice)).and_then(|value| page_rows(&value)),
        ) else {
            continue;
        };
        agreed.shown += 1;
        let mut combined = head;
        if decoded(held.get(&first).map(Vec::as_slice))
            .is_some_and(|value| value.get("isDone") == Some(&Value::Boolean(false)))
        {
            combined.extend(tail);
        }
        let ids: BTreeSet<&str> = combined.iter().map(|(id, _)| id.as_str()).collect();
        let ns: Vec<f64> = combined.iter().map(|(_, n)| *n).collect();
        if ids.len() != combined.len() {
            agreed.doubled += 1;
            agreed.example(format!("{stage}: doubled {ns:?}"));
        }
        if !allowed.iter().any(|candidate| same_ns(&ns, candidate)) {
            agreed.split += 1;
            agreed.example(format!("{stage}: pages {ns:?}"));
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "three transitions over one two-page pair each, judged at every released turn"
)]
fn paged_agreed(pack: &str, program: &str, dir: &Path, case: &Case) -> Result<Agreed, String> {
    const FIRST: u32 = 1;
    const SECOND: u32 = 2;
    const THIRD: u32 = 3;
    const FOURTH: u32 = 4;
    let run_a = format!("paged-a-{}", case.name);
    let run_b = format!("paged-b-{}", case.name);
    let mut socket = Socket::open(program)?;
    socket.early = case.early;
    for run in [&run_a, &run_b] {
        socket.write(
            "watch:seed",
            &serde_json::json!({ "run": run, "count": 4, "bytes": 8, "from": 0 }),
        )?;
    }
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("paged-{}", case.name)),
        true,
        &|_| Ok(()),
    )?;
    let ran = (|| -> Result<Agreed, String> {
        socket.answer(&mut driven)?;
        for (run, first, second) in [(&run_a, FIRST, SECOND), (&run_b, THIRD, FOURTH)] {
            let args = object(&[
                ("run", text(run)),
                (
                    "paginationOpts",
                    object(&[("numItems", number(2.0)), ("cursor", Value::Null)]),
                ),
            ]);
            watch(&mut driven, first, "watch:paged", &args)?;
            socket.answer(&mut driven)?;
            let cursor = decoded(driven.shown(first))
                .and_then(|page| page.get("continueCursor").cloned())
                .ok_or("first page answered no cursor")?;
            let next = object(&[
                ("run", text(run)),
                (
                    "paginationOpts",
                    object(&[("numItems", number(64.0)), ("cursor", cursor)]),
                ),
            ]);
            watch(&mut driven, second, "watch:paged", &next)?;
            socket.answer(&mut driven)?;
            if driven.shown(second).is_none() {
                return Err("second page never answered".to_owned());
            }
        }
        driven.turns = Some(Vec::new());
        let mut out = Agreed::default();
        let mut judged = 0usize;
        let initial: &[f64] = &[0.0, 1.0, 2.0, 3.0];

        socket.write(
            "watch:move",
            &serde_json::json!({ "run": run_a, "n": 0, "into": run_a, "to": 2.5 }),
        )?;
        socket.moved(&mut driven)?;
        while step(&mut socket, &mut driven, case)? {}
        let moved_down: &[f64] = &[1.0, 2.0, 2.5, 3.0];
        judge_pages(
            &driven,
            judged,
            (FIRST, SECOND),
            &[initial, moved_down],
            &mut out,
            "move-down",
        );
        judged = driven.turns.as_ref().map_or(0, Vec::len);

        socket.write(
            "watch:move",
            &serde_json::json!({ "run": run_b, "n": 2, "into": run_b, "to": 0.5 }),
        )?;
        socket.moved(&mut driven)?;
        while step(&mut socket, &mut driven, case)? {}
        let moved_up: &[f64] = &[0.0, 0.5, 1.0, 3.0];
        judge_pages(
            &driven,
            judged,
            (THIRD, FOURTH),
            &[initial, moved_up],
            &mut out,
            "move-up",
        );
        judged = driven.turns.as_ref().map_or(0, Vec::len);

        for from in [-18, -9] {
            socket.write(
                "watch:seed",
                &serde_json::json!({ "run": run_b, "count": 9, "bytes": 720_000, "from": from }),
            )?;
        }
        socket.write(
            "watch:move",
            &serde_json::json!({ "run": run_b, "n": 3, "into": run_b, "to": 0.25 }),
        )?;
        socket.moved(&mut driven)?;
        while step(&mut socket, &mut driven, case)? {}
        let mut grown: Vec<f64> = (-18i32..0).map(f64::from).collect();
        grown.extend([0.0, 0.25, 0.5, 1.0]);
        judge_pages(
            &driven,
            judged,
            (THIRD, FOURTH),
            &[moved_up, grown.as_slice()],
            &mut out,
            "split-move",
        );
        Ok(out)
    })();
    socket.close();
    ran
}

fn report(label: &str, outcome: Result<Agreed, String>, failed: &mut bool) {
    match outcome {
        Ok(agreed) => {
            let pass = agreed.pass();
            *failed |= !pass;
            println!(
                "agreed {label}: {} turns {}, shown {}, split {}, doubled {}, stale {}{}{}",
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
            *failed = true;
            println!("agreed {label}: RED {error}");
        }
    }
}

fn repin_agreed(pack: &str, dir: &Path) -> Result<Agreed, String> {
    const WIDE: u32 = 1;
    const AFTER: u32 = 2;
    const NARROW: u32 = 3;
    let mut driven = Driven::opened(pack, &dir.join("repin-deadlock"), false, &|_| Ok(()))?;
    driven.drive(vec![CoreInput::Jobs { local: false }])?;
    let seed = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call: seed,
        request: request(
            CallKind::Mutation,
            "watch:seed",
            &object(&[
                ("run", text("repin")),
                ("count", number(3.0)),
                ("bytes", number(8.0)),
                ("from", number(0.0)),
            ]),
        ),
    }])?;
    if driven.settled(seed).is_none() {
        return Err("repin seed never settled".to_owned());
    }
    let wide = object(&[
        ("run", text("repin")),
        (
            "paginationOpts",
            object(&[("numItems", number(4.0)), ("cursor", Value::Null)]),
        ),
    ]);
    watch(&mut driven, WIDE, "watch:paged", &wide)?;
    let cursor = decoded(driven.shown(WIDE))
        .and_then(|page| page.get("continueCursor").cloned())
        .ok_or("wide page answered no cursor")?;
    let after = object(&[
        ("run", text("repin")),
        (
            "paginationOpts",
            object(&[("numItems", number(4.0)), ("cursor", cursor)]),
        ),
    ]);
    watch(&mut driven, AFTER, "watch:paged", &after)?;
    let narrow = object(&[
        ("run", text("repin")),
        (
            "paginationOpts",
            object(&[("numItems", number(1.0)), ("cursor", Value::Null)]),
        ),
    ]);
    watch(&mut driven, NARROW, "watch:paged", &narrow)?;
    driven.drive(vec![
        CoreInput::Unwatch { watch: NARROW },
        CoreInput::Unwatch { watch: AFTER },
    ])?;
    let bump = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call: bump,
        request: request(
            CallKind::Mutation,
            "watch:bump",
            &object(&[
                ("run", text("repin")),
                ("n", number(0.0)),
                ("body", text("v1")),
            ]),
        ),
    }])?;
    let host_commit = driven.next_call();
    driven.drive(vec![CoreInput::Commit {
        call: host_commit,
        change: binding::WatchChange {
            tables: Vec::new(),
            rows: Vec::new(),
        },
    }])?;
    if driven.settled(host_commit).is_none() {
        let mut out = Agreed::default();
        out.failures
            .push("host settlement after unwatch/repin deadlocked".to_owned());
        return Ok(out);
    }
    Ok(Agreed {
        turns: 2,
        shown: 2,
        ..Agreed::default()
    })
}

fn copied_seam_agreed(pack: &str, program: &str, dir: &Path) -> Result<Agreed, String> {
    let run = "copied-seam";
    let mut socket = Socket::open(program)?;
    socket.write(
        "structured:create",
        &serde_json::json!({ "run": run, "name": run }),
    )?;
    for at in 0..5 {
        socket.write(
            "structured:add",
            &serde_json::json!({ "run": run, "at": at, "content": format!("seed {at}") }),
        )?;
    }
    let mut driven = Driven::opened(pack, &dir.join("copied-seam"), true, &|_| Ok(()))?;
    let ran = (|| -> Result<Agreed, String> {
        socket.answer(&mut driven)?;
        let by_run = object(&[("run", text(run))]);
        watch(&mut driven, OUTLINE, "structured:outline", &by_run)?;
        watch(&mut driven, LISTING, "structured:listing", &by_run)?;
        let first = object(&[
            ("run", text(run)),
            (
                "paginationOpts",
                object(&[("numItems", number(2.0)), ("cursor", Value::Null)]),
            ),
        ]);
        watch(&mut driven, PAGE, "structured:page", &first)?;
        socket.answer(&mut driven)?;
        let cursor = decoded(driven.shown(PAGE))
            .and_then(|page| page.get("continueCursor").cloned())
            .ok_or("copied first page answered no cursor")?;
        let next = object(&[
            ("run", text(run)),
            (
                "paginationOpts",
                object(&[("numItems", number(64.0)), ("cursor", cursor)]),
            ),
        ]);
        watch(&mut driven, NEXT, "structured:page", &next)?;
        socket.answer(&mut driven)?;
        watch(&mut driven, HELD, "structured:held", &by_run)?;
        socket.answer(&mut driven)?;
        driven.turns = Some(Vec::new());
        let mut out = Agreed::default();
        socket.write(
            "structured:retitle",
            &serde_json::json!({ "run": run, "pos": 0, "remove": 0, "text": "a" }),
        )?;
        socket.moved(&mut driven)?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Unwatch { watch: HELD }])?;
        socket.answer(&mut driven)?;
        for _ in 0..2 {
            socket.write(
                "structured:remove",
                &serde_json::json!({ "run": run, "index": 0 }),
            )?;
        }
        socket.moved(&mut driven)?;
        socket.answer(&mut driven)?;
        socket.write(
            "structured:add",
            &serde_json::json!({ "run": run, "at": 3, "content": "tail" }),
        )?;
        socket.moved(&mut driven)?;
        socket.answer(&mut driven)?;
        judge(&driven, 0, 0, &mut out, "copied-seam");
        Ok(out)
    })();
    socket.close();
    ran
}

fn remnant_agreed(pack: &str, program: &str, dir: &Path) -> Result<Agreed, String> {
    const LIVE: u32 = 1;
    const BIG: u32 = 2;
    let mut socket = Socket::open(program)?;
    socket.write(
        "watch:seed",
        &serde_json::json!({ "run": "remnant-live", "count": 2, "bytes": 8, "from": 0 }),
    )?;
    for from in [-18, -9] {
        socket.write(
            "watch:seed",
            &serde_json::json!({ "run": "remnant-big", "count": 9, "bytes": 720_000, "from": from }),
        )?;
    }
    let mut driven = Driven::opened(pack, &dir.join("remnant-stall"), true, &|_| Ok(()))?;
    let ran = (|| -> Result<Agreed, String> {
        socket.answer(&mut driven)?;
        let live = object(&[
            ("run", text("remnant-live")),
            (
                "paginationOpts",
                object(&[("numItems", number(64.0)), ("cursor", Value::Null)]),
            ),
        ]);
        watch(&mut driven, LIVE, "watch:paged", &live)?;
        socket.answer(&mut driven)?;
        let big = object(&[
            ("run", text("remnant-big")),
            (
                "paginationOpts",
                object(&[("numItems", number(64.0)), ("cursor", Value::Null)]),
            ),
        ]);
        watch(&mut driven, BIG, "watch:paged", &big)?;
        socket.step(&mut driven)?;
        let local_move = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call: local_move,
            request: request(
                CallKind::Mutation,
                "watch:move",
                &object(&[
                    ("run", text("remnant-live")),
                    ("n", number(0.0)),
                    ("into", text("remnant-live")),
                    ("to", number(2.0)),
                ]),
            ),
        }])?;
        let live_ns: Vec<f64> = decoded(driven.shown(LIVE))
            .and_then(|value| page_rows(&value))
            .unwrap_or_default()
            .into_iter()
            .map(|(_, n)| n)
            .collect();
        let mut out = Agreed {
            turns: 1,
            shown: 1,
            ..Agreed::default()
        };
        if driven.settled(local_move).is_none() || !same_ns(&live_ns, &[1.0, 2.0]) {
            out.failures.push(format!(
                "unlanded remnant stalled live watch at {live_ns:?}"
            ));
        }
        socket.answer(&mut driven)?;
        let big_ns: Vec<f64> = decoded(driven.shown(BIG))
            .and_then(|value| page_rows(&value))
            .unwrap_or_default()
            .into_iter()
            .map(|(_, n)| n)
            .collect();
        let expected_big: Vec<f64> = (-18i32..0).map(f64::from).collect();
        if !same_ns(&big_ns, &expected_big) {
            out.split += 1;
            out.example(format!("remnant-big: got {} rows", big_ns.len()));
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
    report("repin", repin_agreed(pack, &dir), &mut failed);
    report(
        "copied",
        copied_seam_agreed(pack, program, &dir),
        &mut failed,
    );
    report("remnant", remnant_agreed(pack, program, &dir), &mut failed);
    for case in &CASES {
        report(case.name, agreed(pack, program, &dir, case), &mut failed);
        report(
            &format!("paged {}", case.name),
            paged_agreed(pack, program, &dir, case),
            &mut failed,
        );
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
