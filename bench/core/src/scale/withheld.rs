//! `withheld <pack> <socket> [dir]`: what the wire names of a row a query read and did not return,
//! over the bench application's deployment in process (`heavy.rs`). `reads:exists` answers whether
//! a row exists and never returns it, and no other query the device holds returns it, so the
//! device may learn the boolean alone: no frame the deployment sends names the row's id, its table
//! beside it, or its body (docs/spec/sync/pages.yaml, Unreturned; principles.Authorization). The
//! answer is `true` once and, the row's body rewritten so Convex's subscription of the read runs it
//! again, `true` again: the control that the read reached the row. `reads:shaped` returns a row
//! whole until an offline write of this device makes it return the row's `_id` and body alone: the
//! write shows at once, for the copy of a result that returned every row carries no mark
//! (docs/spec/queries/watches.yaml, Unreturned, `OwnWrites`). `notes:redacted` returns a note held
//! whole elsewhere with its collaborative plain text replaced, so the deployment withholds it; its
//! run reads the note by its id, which sets no mark, and the device's own write to the note shows
//! at once. `notes:literal`, `notes:assigned` and `notes:dropped` return
//! the note without returning it (an equal literal it never reads, an equal value it assigns
//! unread, a field it reads and deletes), as do `notes:getter`, whose own getter answers an
//! equal text, `notes:replaced`, which replaces the row's own accessor with such a getter, and
//! `notes:unlisted`, which makes the row's own accessor non-enumerable so Convex omits it,
//! `notes:installed`, `notes:literal` read while the application's `Reflect.getOwnPropertyDescriptor`
//! answers nothing for a row, `notes:disowned`, the note beside a `doc` it never read while the
//! application's `Object.hasOwn` answers `false` for a value holding `items`, and `notes:included`,
//! the note at another `_creationTime`, read while the application's `Array.prototype.includes`
//! answers `true` for that name, none of which the shim calls (docs/spec/runtime/shim.yaml,
//! Installed): the device's own write of the note's run shows too. `notes:boxed`,
//! `notes:wrapped`, `notes:twice` and `notes:owned` return the note whole under `note`, the second
//! beside an undefined key Convex omits, the third beside a second copy of it whose getter throws,
//! the fourth while the application's `Object.hasOwn` answers `false` for a row: each answers `{note}`, as
//! plain Convex does, grants its plain text's capability and shows the device's own offline write
//! of its run. `notes:unnamed` answers `{answer: 42}` beside a non-enumerable `_id` whose getter
//! throws: Convex never reads it, so neither end does, online or over the device's offline write.
//! `notes:flipped` returns the note with a run getter that answers the stored run once and
//! `redacted` after, beside `reads`, its read count: each end reads the result once, as Convex
//! does, a level's values before their children, so the answer is the stored run and `reads` the
//! 0 it counted before the note was walked, online and over the device's offline write. `notes:pruned`,
//! `notes:sibling` and `notes:proxied` answer what Convex's own walk reads: a copy of the note
//! without the body a later getter deletes from it, `{first: true}` once `first` deletes the
//! later `second`, and a proxy's 2 over its data property's 1. `notes:bytes` answers its bytes as
//! they were when Convex's walk reached them, `[1]`, though a later getter rewrites them to `[2]`,
//! and `notes:subclassed` the two bytes of an `ArrayBuffer` subclass whose own `slice` answers none.
//! `reads:any` answers whether a run has a row and returns none: another client's row joining the
//! run, the answer still `true`, hands the device no query update, and the rows removed, the
//! answer `false`, hand it one, the control that the subscription runs again.
//!
//! `reads:flagged`, `reads:counted` and `reads:counting` read row 0 of a run, which the device holds
//! whole, and once it holds `on` count the run's rows from 5, which another client wrote and the
//! device lacks: answering `"off"` and withholding row 0, returning row 0 beside a count of 0, and
//! refusing an empty count. The device's own offline write of `on` turns each to a range the
//! deployment's run never read, so each watch keeps the deployment's last answer until the next
//! lands, and online answers a count of 1 (docs/spec/queries/watches.yaml, Unreturned, Holds).
//!
//! `reads:headed` lists the first two rows and withholds another client's row 5, which the device
//! lacks. The device rewrites the first offline and inserts one before it, so its own run no longer
//! lists the second. Restarted offline over each write, the reopened watch answers the copy the
//! store holds, as the deployment sent it, and the writes once online
//! (docs/spec/queries/watches.yaml, Unreturned).
//!
//! `reads:heavy` counts a run's rows and `reads:bodies` reads the same rows by id: the device's own
//! offline insert leaves the count at the deployment's answer until the device is online, and its
//! offline rewrite of a row shows at once in the bodies. A refused offline `reads:flip`, which turned
//! the run of `reads:flagged` to fewer rows, leaves that watch the deployment's count, and the
//! device's later offline insert shows in it once online
//! (docs/spec/queries/watches.yaml, Unreturned).
//!
//! A read's answer marks the rows its run read and did not return by how it read them, a scan's or a
//! `unique`'s, and one by id not at all: `reads:chained` answers one value whatever it reads, a
//! `unique` user and, under the key that user names, a first row, and its mark tells the user from
//! none and a row under the key from none, two bits where one bit alone tells the first;
//! `reads:doubled`, catching a `unique` over two rows, is marked as a scan that found them, so
//! `reads:single`, whose answer tells them apart, shows the deployment's though the device holds one
//! (docs/spec/sync/pages.yaml, Unreturned; principles.Authorization).
//!
//! One more row counts the edit holds a watch keeps (docs/spec/queries/watches.yaml, Unreturned)
//! once `reads:thrown`, which reads the newest row of a run and throws, has rerun offline over `n`
//! and `10n` inserts, each a newer row: a pass's holds go when the next pass ends, so the watch
//! keeps at most twice as many at `10n`.

mod ranged;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::{exact, gate};

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::{Severs, Socket};

const RUN: &str = "withheld-exists";
const BODY: &str = "withheld-body";
const REWRITTEN: &str = "withheld-rewritten";
const ANY: &str = "withheld-any";
const THROWN: &str = "withheld-thrown";
const FLAGGED: &str = "withheld-flagged";
const REOPENED: &str = "withheld-reopened";
const REFUSED: &str = "withheld-refused";
const GONE: &str = "withheld-gone";
const ELSEWHERE: &str = "withheld-elsewhere";
const DECIDED: &str = "withheld-decided";
const USER: &str = "withheld-user";
const ORG: &str = "withheld-org";
const PUSH: &str = "embedded:push";
/// The inserts the smaller size of the thrown row reruns `reads:thrown` over.
const RERUNS: u32 = 100;

/// What the device was handed, none where the control failed: the query never answered `true`.
struct Withheld {
    /// What each read's answer marked of the rows it did not return, by case ([`marks`]).
    marks: Marks,
    /// The answers without and with a row the caller may not see, by case ([`told_apart`]).
    apart: Vec<Told>,
    /// The frames the deployment sent naming the row's id, or its table and id, or a body of it.
    named: Option<usize>,
    /// Whether the projection's watch showed the device's own offline write.
    shown: bool,
    /// Whether the redacted note's watch showed the device's own offline write.
    redacted: bool,
    /// The notes returned without being returned.
    moved: Moved,
    /// The notes returned whole under a key.
    boxed: Boxed,
    /// Whether results Convex reads once were read once by both ends ([`once`]), by query.
    once: Once,
    /// The query updates the device was handed once a row its boolean read and did not return
    /// joined that read, none where the control failed ([`hidden`]).
    hidden: Option<usize>,
}

/// The value and mark a page read answered, by case.
type Marks = Vec<(&'static str, serde_json::Value, serde_json::Value)>;

/// Whether the answer of a result with getters held what Convex reads of it, online and over the
/// device's own offline write ([`once`]), by query.
type Once = Vec<(&'static str, bool)>;

/// Whether the watch of a note held whole elsewhere, returned without being returned (an equal
/// literal its handler never read, a value it assigned unread, a field it read and deleted, an own
/// getter answering an equal text, on a projection or in place of the row's accessor), granted no capability for its plain text and showed the
/// device's own offline write ([`moved`]), by query.
type Moved = Vec<(&'static str, bool)>;

/// Whether the watch of a note returned whole under `note`, alone or beside an undefined key
/// Convex omits, answered `{note}` and was granted its plain text's capability ([`boxed`]), by
/// query.
type Boxed = Vec<(&'static str, bool)>;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The last value the core published for `watch`.
fn last(driven: &Driven, watch: u32) -> Option<Value> {
    let last = driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.watch == watch)
        .and_then(|publication| publication.answer.as_ref());
    match last {
        Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
        _ => None,
    }
}

/// Whether the last answer the core published for `watch` is `true`.
fn answered_true(driven: &Driven, watch: u32) -> bool {
    last(driven, watch) == Some(Value::Boolean(true))
}

/// docs/spec/queries/watches.yaml, Unreturned: a whole row's watch shows the device's own offline
/// write that turns its answer into a projection.
fn projected(driven: &mut Driven, socket: &mut Socket) -> Result<bool, String> {
    socket.write(
        "reads:insert",
        &serde_json::json!({ "run": RUN, "n": 1, "body": "long" }),
    )?;
    let watch = 2;
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(
            CallKind::Query,
            "reads:shaped",
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(1.0)),
            ]),
        ),
        hosted: true,
    }])?;
    socket.answer(driven)?;
    let whole = last(driven, watch)
        .is_some_and(|value| value.get("body") == Some(&Value::String("long".to_owned())));
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    driven.call(
        CallKind::Mutation,
        "reads:bump",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(1.0)),
            ("body", Value::String("short".to_owned())),
        ]),
    )?;
    let shown = last(driven, watch).is_some_and(|value| {
        value.get("body") == Some(&Value::String("short".to_owned())) && value.get("run").is_none()
    });
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    Ok(whole && shown)
}

/// What the core last published for `watch`: the value it returned, or the failure it threw.
fn published(driven: &Driven, watch: u32) -> Option<Result<Value, String>> {
    match driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.watch == watch)?
        .answer
        .as_ref()?
    {
        CoreAnswer::Returned { value } => Value::decode(value).ok().map(Ok),
        other => Some(Err(format!("{other:?}"))),
    }
}

/// docs/spec/queries/watches.yaml, Unreturned, Holds: the device holds row 0 of a run whole and
/// another client's row 5 not at all, and watches `query`, which reads row 0 and, once it holds
/// `on`, the rows from 5. Offline, the device writes row 0 `on`, which turns the handler to a range
/// the deployment's run never read, where the device lacks the row the deployment holds. What the
/// watch showed online before the write, offline after it, and once online again.
fn uncovered(
    pack: &str,
    program: &str,
    dir: &Path,
    query: &str,
) -> Result<[Option<Result<Value, String>>; 3], String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    socket.answer(&mut driven)?;
    let flag = socket.write(
        "reads:insert",
        &serde_json::json!({ "run": FLAGGED, "n": 0, "body": "off" }),
    )?;
    let flag = flag
        .as_str()
        .ok_or_else(|| format!("reads:insert answered {flag}"))?
        .to_owned();
    socket.write(
        "reads:insert",
        &serde_json::json!({ "run": FLAGGED, "n": 5, "body": BODY }),
    )?;
    driven.published = Some(Vec::new());
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(
            CallKind::Query,
            "reads:row",
            &object(&[("id", Value::String(flag))]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let watch = 2;
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(
            CallKind::Query,
            query,
            &object(&[("run", Value::String(FLAGGED.to_owned()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let before = published(&driven, watch);
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "reads:bump",
        &object(&[
            ("run", Value::String(FLAGGED.to_owned())),
            ("n", Value::Float64(0.0)),
            ("body", Value::String("on".to_owned())),
        ]),
    )?;
    let offline = published(&driven, watch);
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(&mut driven)?;
    let online = published(&driven, watch);
    socket.close();
    Ok([before, offline, online])
}

/// Watches `query` over `args` as `watch`, and the rows `ids` each by its id beside it, so the
/// device holds them whole.
fn beside(
    driven: &mut Driven,
    socket: &mut Socket,
    ids: &[String],
    queries: &[(&str, Value)],
) -> Result<(), String> {
    driven.published = Some(Vec::new());
    let rows = ids
        .iter()
        .map(|id| ("reads:row", object(&[("id", Value::String(id.clone()))])));
    for (watch, (name, args)) in (1..).zip(queries.iter().cloned().chain(rows)) {
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, name, &args),
            hosted: true,
        }])?;
        socket.answer(driven)?;
    }
    Ok(())
}

/// Another client's row `n` of `run` holding `body`, by its id.
fn theirs(socket: &mut Socket, run: &str, n: u32, body: &str) -> Result<String, String> {
    let id = socket.write(
        "reads:insert",
        &serde_json::json!({ "run": run, "n": n, "body": body }),
    )?;
    id.as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("reads:insert answered {id}"))
}

/// docs/spec/queries/watches.yaml, Unreturned: what a count of a run's rows and the bodies of the
/// same rows read by id show before the device's own insert and rewrite, over both offline, and
/// once online.
fn counted_by(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    socket.answer(&mut driven)?;
    let ids = [
        theirs(&mut socket, REFUSED, 0, "a")?,
        theirs(&mut socket, REFUSED, 1, "b")?,
    ];
    let named = ids.iter().cloned().map(Value::String).collect();
    let run = || ("run", Value::String(REFUSED.to_owned()));
    let queries = [
        (
            "reads:heavy",
            object(&[run(), ("count", Value::Float64(16.0))]),
        ),
        ("reads:bodies", object(&[("ids", Value::Array(named))])),
    ];
    beside(&mut driven, &mut socket, &ids, &queries)?;
    let shown = |driven: &Driven| format!("{:?} {:?}", published(driven, 1), published(driven, 2));
    let mut steps = vec![shown(&driven)];
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    for (name, n) in [("reads:insert", 2.0), ("reads:bump", 0.0)] {
        driven.call(
            CallKind::Mutation,
            name,
            &object(&[
                run(),
                ("n", Value::Float64(n)),
                ("body", Value::String("mine".to_owned())),
            ]),
        )?;
    }
    steps.push(shown(&driven));
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(&mut driven)?;
    steps.push(shown(&driven));
    socket.close();
    Ok(steps)
}

/// docs/spec/queries/watches.yaml, Unreturned: what `reads:flagged` shows of a run whose rows 0,
/// `on`, and 5 the device holds whole: online; once the deployment refused the device's offline
/// `reads:flip`, another client having deleted a row it also rewrites; over the device's own insert
/// of row 6 offline; and online again. Beside it, how many writes the deployment refused.
fn refused(pack: &str, program: &str, dir: &Path) -> Result<(Vec<String>, usize), String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    socket.answer(&mut driven)?;
    let gone = theirs(&mut socket, GONE, 0, BODY)?;
    let ids = [
        theirs(&mut socket, REFUSED, 0, "on")?,
        theirs(&mut socket, REFUSED, 5, BODY)?,
        gone.clone(),
    ];
    let run = || ("run", Value::String(REFUSED.to_owned()));
    let queries = [("reads:flagged", object(&[run()]))];
    beside(&mut driven, &mut socket, &ids, &queries)?;
    let shown = |driven: &Driven| format!("{:?}", published(driven, 1));
    let mut steps = vec![shown(&driven)];
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "reads:flip",
        &object(&[run(), ("gone", Value::String(gone))]),
    )?;
    socket.write("reads:remove", &serde_json::json!({ "run": GONE, "n": 0 }))?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(&mut driven)?;
    steps.push(shown(&driven));
    let rejected = socket.rejected()?.len();
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "reads:insert",
        &object(&[
            run(),
            ("n", Value::Float64(6.0)),
            ("body", Value::String(BODY.to_owned())),
        ]),
    )?;
    steps.push(shown(&driven));
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(&mut driven)?;
    steps.push(shown(&driven));
    socket.close();
    Ok((steps, rejected))
}

/// docs/spec/queries/watches.yaml, Unreturned: what `reads:single` shows, whose handler catches a
/// `.unique()` over two rows of which the device holds one, online and then offline, and what
/// `reads:shaped`, which catches nothing, shows online.
fn caught(pack: &str, program: &str, dir: &Path) -> Result<[String; 3], String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    socket.answer(&mut driven)?;
    let held = theirs(&mut socket, REFUSED, 0, "a")?;
    theirs(&mut socket, REFUSED, 0, "b")?;
    let run = object(&[("run", Value::String(REFUSED.to_owned()))]);
    let shaped = object(&[
        ("run", Value::String(REFUSED.to_owned())),
        ("n", Value::Float64(0.0)),
    ]);
    let queries = [("reads:single", run), ("reads:shaped", shaped)];
    beside(&mut driven, &mut socket, &[held], &queries)?;
    let shown = |driven: &Driven| format!("{:?}", published(driven, 1));
    let online = shown(&driven);
    let thrown = format!("{:?}", published(&driven, 2));
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    let offline = shown(&driven);
    socket.close();
    Ok([online, offline, thrown])
}

/// docs/spec/queries/watches.yaml, Unreturned: every answer the watch of `reads:single` is handed,
/// in order, over another client's row the device lacks and the device's own insert under the same
/// key: unsent, the device offline and then online, or in flight, its push withheld and then
/// answered.
fn doubled_by(pack: &str, program: &str, dir: &Path, flying: bool) -> Result<Vec<String>, String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    socket.answer(&mut driven)?;
    theirs(&mut socket, REFUSED, 0, "theirs")?;
    let run = || ("run", Value::String(REFUSED.to_owned()));
    let queries = [("reads:single", object(&[run()]))];
    beside(&mut driven, &mut socket, &[], &queries)?;
    if flying {
        socket.withhold(PUSH);
    } else {
        driven.drive(vec![CoreInput::Network { online: false }])?;
    }
    socket.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "reads:insert",
        &object(&[
            run(),
            ("n", Value::Float64(0.0)),
            ("body", Value::String("mine".to_owned())),
        ]),
    )?;
    socket.answer(&mut driven)?;
    if flying {
        if socket.withholds() != 1 {
            return Err(format!("{} pushes in flight, not one", socket.withholds()));
        }
        socket.unwithhold(&mut driven)?;
    } else {
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
    }
    socket.close();
    Ok(driven
        .published
        .iter()
        .flatten()
        .filter(|publication| publication.watch == 1)
        .filter_map(|publication| match publication.answer.as_ref()? {
            CoreAnswer::Returned { value } => Some(format!("{:?}", Value::decode(value))),
            other => Some(format!("{other:?}")),
        })
        .collect())
}

/// docs/spec/queries/watches.yaml, Unreturned: what a count and a `unique` over another client's
/// rows and a count of a run that had none show, the device's offline insert into each run queued,
/// once it opens again online: before the deployment answers, and after.
fn relaunched(pack: &str, program: &str, dir: &Path) -> Result<[Vec<String>; 2], String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    socket.answer(&mut driven)?;
    theirs(&mut socket, REFUSED, 0, "theirs")?;
    theirs(&mut socket, REFUSED, 1, "theirs")?;
    let run = |run: &str| ("run", Value::String(run.to_owned()));
    let count = |of: &str| object(&[run(of), ("count", Value::Float64(16.0))]);
    let queries = [
        ("reads:heavy", count(REFUSED)),
        ("reads:single", object(&[run(REFUSED)])),
        ("reads:heavy", count(GONE)),
    ];
    beside(&mut driven, &mut socket, &[], &queries)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    for of in [REFUSED, GONE] {
        driven.call(
            CallKind::Mutation,
            "reads:insert",
            &object(&[
                run(of),
                ("n", Value::Float64(0.0)),
                ("body", Value::String("mine".to_owned())),
            ]),
        )?;
    }
    driven.relaunch_between(true, &|_| Ok(()))?;
    driven.unlocked()?;
    driven.published = Some(Vec::new());
    for (watch, (name, args)) in (1..).zip(&queries) {
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, name, args),
            hosted: true,
        }])?;
    }
    let shown = |driven: &Driven| {
        (1..=3)
            .map(|watch| format!("{:?}", published(driven, watch)))
            .collect()
    };
    let before = shown(&driven);
    socket.answer(&mut driven)?;
    let after = shown(&driven);
    socket.close();
    Ok([before, after])
}

/// Prints whether a count and a by-id read, a caught `.unique()` over rows held in part, and a watch whose run a refused write turned, showed the
/// device's own writes when their rule says.
fn told(pack: &str, program: &str, dir: &Path) -> bool {
    let counts = counted_by(pack, program, &dir.join("counted-by"));
    let turned = refused(pack, program, &dir.join("refused"));
    let caught = caught(pack, program, &dir.join("caught"));
    let unsent = doubled_by(pack, program, &dir.join("unsent"), false);
    let flying = doubled_by(pack, program, &dir.join("flying"), true);
    let opened = relaunched(pack, program, &dir.join("relaunched"));
    let all = counts.and_then(|counts| Ok((counts, turned?, caught?, unsent?, flying?, opened?)));
    let (counts, (turned, rejected), caught, unsent, flying, [before, after]) = match all {
        Ok(all) => all,
        Err(error) => {
            eprintln!("withheld told: {error}");
            return false;
        }
    };
    let count = |n: f64| format!("{:?}", Some(Ok::<_, String>(Value::Float64(n))));
    let bodies = |first: &str| {
        let bodies = [first, "b"].map(|body| Value::String(body.to_owned()));
        format!("{:?}", Some(Ok::<_, String>(Value::Array(bodies.to_vec()))))
    };
    let mixed = |n: f64, first: &str| format!("{} {}", count(n), bodies(first));
    let read = counts == [mixed(2.0, "a"), mixed(2.0, "mine"), mixed(3.0, "mine")];
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "the device's own offline insert shows in a count of a run's rows once online and not before, and its offline rewrite shows at once in a list that reads the rows by id and returns their bodies (docs/spec/queries/watches.yaml, Unreturned)",
            "pass": read,
            "facts": { "shown": counts },
        })
    );
    let kept = rejected == 1 && turned == [count(1.0), count(1.0), count(1.0), count(2.0)];
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a count whose run the device's own refused write turned shows the deployment's count, over the device's later offline insert too, and that insert once online (docs/spec/queries/watches.yaml, Unreturned)",
            "pass": kept,
            "facts": { "shown": turned, "rejected": rejected },
        })
    );
    let many = format!(
        "{:?}",
        Some(Ok::<_, String>(Value::String("many".to_owned())))
    );
    let [online, offline, thrown] = &caught;
    let whole = *online == many && *offline == many && thrown.starts_with("Some(Err(");
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a query whose handler caught a `unique` over two rows, of which the device holds one, shows the deployment's answer, online and offline, and one that caught nothing its error online (docs/spec/sync/pages.yaml, Unreturned; docs/spec/queries/watches.yaml, Unreturned; principles.Deterministic)",
            "pass": whole,
            "facts": { "shown": caught },
        })
    );
    let one = |body: &str| format!("{:?}", Ok::<_, String>(Value::String(body.to_owned())));
    let handed = [one("theirs"), one("many")];
    let apart = unsent == handed && flying == handed;
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a query whose `unique` found another client's row the device lacks keeps the deployment's answer over the device's own insert under that key, unsent, in flight and settled, never handed the row inserted, until the deployment answers both (docs/spec/queries/watches.yaml, Unreturned; principles.Deterministic)",
            "pass": apart,
            "facts": { "unsent": unsent, "in flight": flying },
        })
    );
    let loads =
        before == ["None", "None", count(1.0).as_str()] && after == [count(3.0), many, count(1.0)];
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a device opened again online over its own offline insert shows neither a count nor a `unique` that withholds another client's row until the deployment answers, and at once its insert in a count of a run that had none (docs/spec/queries/watches.yaml, Unreturned, OwnWrites; principles.Deterministic)",
            "pass": loads,
            "facts": { "before": before, "after": after },
        })
    );
    read && kept && whole && apart && loads
}

/// The body of each row `reads:headed` shows and whether it says more stand, or its failure.
fn headed(driven: &Driven) -> String {
    match published(driven, 1) {
        Some(Ok(value)) => {
            let bodies: Vec<_> = match value.get("rows") {
                Some(Value::Array(rows)) => rows
                    .iter()
                    .map(|row| row.get("body").and_then(Value::as_str).unwrap_or("?"))
                    .collect(),
                _ => Vec::new(),
            };
            let more = value.get("more") == Some(&Value::Boolean(true));
            format!("{} more={more}", bodies.join(","))
        }
        Some(Err(failure)) => failure,
        None => "nothing".to_owned(),
    }
}

/// docs/spec/queries/watches.yaml, Unreturned: what a device shows of `reads:headed`, which lists
/// two rows and withholds another client's row 5 the device lacks: online, reopened offline after a
/// restart, once the device rewrites the first row offline, reopened over that write, once it
/// inserts a row before both, reopened over both writes, and online.
fn reopened(pack: &str, program: &str, dir: &Path) -> Result<[String; 7], String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    socket.answer(&mut driven)?;
    for (n, body) in [(1, "first"), (2, "second"), (5, BODY)] {
        socket.write(
            "reads:insert",
            &serde_json::json!({ "run": REOPENED, "n": n, "body": body }),
        )?;
    }
    let watch = |driven: &mut Driven| {
        driven.published = Some(Vec::new());
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(
                CallKind::Query,
                "reads:headed",
                &object(&[("run", Value::String(REOPENED.to_owned()))]),
            ),
            hosted: true,
        }])
    };
    let restart = |driven: &mut Driven| {
        driven.relaunch_between(true, &|_| Ok(()))?;
        driven.unlocked()?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        watch(driven)
    };
    watch(&mut driven)?;
    socket.answer(&mut driven)?;
    let online = headed(&driven);
    restart(&mut driven)?;
    let unwritten = headed(&driven);
    let write = |driven: &mut Driven, name: &str, n: f64| {
        let args = object(&[
            ("run", Value::String(REOPENED.to_owned())),
            ("n", Value::Float64(n)),
            ("body", Value::String("mine".to_owned())),
        ]);
        (driven.call(CallKind::Mutation, name, &args)?)
            .ok_or_else(|| format!("{name} never settled"))
    };
    write(&mut driven, "reads:bump", 1.0)?;
    let rewritten = headed(&driven);
    restart(&mut driven)?;
    let over_rewrite = headed(&driven);
    write(&mut driven, "reads:insert", 0.0)?;
    let inserted = headed(&driven);
    restart(&mut driven)?;
    let over_insert = headed(&driven);
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(&mut driven)?;
    let again = headed(&driven);
    socket.close();
    Ok([
        online,
        unwritten,
        rewritten,
        over_rewrite,
        inserted,
        over_insert,
        again,
    ])
}

/// Prints whether a list the device may not run is read back as sent when it reopens offline over
/// the device's own writes.
fn read_back(pack: &str, program: &str, dir: &Path) -> bool {
    let shown = match reopened(pack, program, dir) {
        Ok(shown) => shown,
        Err(error) => {
            eprintln!("withheld reopened: {error}");
            return false;
        }
    };
    let sent = "first,second more=true";
    let pass = shown == [sent, sent, sent, sent, sent, sent, "mine,mine more=true"];
    let [
        online,
        unwritten,
        rewritten,
        over_rewrite,
        inserted,
        over_insert,
        again,
    ] = shown;
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a list that withholds a row, reopened offline after a restart over the device's own writes, one of which moves a row it returns off its own run, answers the copy the store holds as the deployment sent it, and the writes once online (docs/spec/queries/watches.yaml, Unreturned)",
            "pass": pass,
            "facts": { "online": online, "restarted": unwritten, "rewritten": rewritten, "restarted over the rewrite": over_rewrite, "inserted": inserted, "restarted over the insert": over_insert, "online again": again },
        })
    );
    pass
}

/// Whether `shown` is the counted answer: row 0 holding `body` beside `count`.
fn counted(shown: Option<&Result<Value, String>>, body: &str, count: f64) -> bool {
    shown.is_some_and(|shown| {
        shown.as_ref().is_ok_and(|value| {
            value.get("flag").and_then(|flag| flag.get("body"))
                == Some(&Value::String(body.to_owned()))
                && value.get("count") == Some(&Value::Float64(count))
        })
    })
}

/// docs/spec/sync/pages.yaml, Unreturned: a collaborative value the result replaced returns no row.
fn redacted(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let id = super::answered::held(&mut driven, &mut socket)?;
    let watch = 2;
    driven.published = Some(Vec::new());
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(
            CallKind::Query,
            "notes:redacted",
            &object(&[("id", Value::String(id.clone()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let answered = last(&driven, watch)
        .is_some_and(|value| value.get("plain") == Some(&Value::String("redacted".to_owned())));
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "notes:setRun",
        &object(&[
            ("id", Value::String(id)),
            ("plain", Value::String("typed".to_owned())),
            ("run", Value::String("edited".to_owned())),
        ]),
    )?;
    let shown = last(&driven, watch).is_some_and(|value| {
        value.get("run") == Some(&Value::String("edited".to_owned()))
            && value.get("plain") == Some(&Value::String("redacted".to_owned()))
    });
    socket.close();
    Ok(answered && shown)
}

/// docs/spec/sync/pages.yaml, Unreturned: a note held whole elsewhere that `query` returns without
/// returning it (a literal it never read, a value it assigned, a field it deleted) is granted no
/// capability for its plain text and shows the device's own offline write of its run, both ends
/// withholding it alike.
fn moved(pack: &str, program: &str, dir: &Path, query: &str) -> Result<bool, String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let id = super::answered::held(&mut driven, &mut socket)?;
    let watch = 2;
    driven.published = Some(Vec::new());
    socket.heard = Some(Vec::new());
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(
            CallKind::Query,
            query,
            &object(&[("id", Value::String(id.clone()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let granted = socket
        .heard
        .take()
        .unwrap_or_default()
        .iter()
        .any(|frame| frame.contains(r#"\"field\":\"plain\""#));
    let answered = last(&driven, watch).is_some_and(|value| value.get("_id").is_some());
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "notes:move",
        &object(&[
            ("id", Value::String(id)),
            ("run", Value::String("titled".to_owned())),
        ]),
    )?;
    let shown = last(&driven, watch)
        .is_some_and(|value| value.get("run") == Some(&Value::String("titled".to_owned())));
    socket.close();
    Ok(answered && shown && !granted)
}

/// docs/spec/sync/pages.yaml, Unreturned: a note returned whole under `note` answers what plain
/// Convex returns, `{note}` and no other key, is granted its plain text's capability and shows
/// the device's own offline write of its run.
fn boxed(pack: &str, program: &str, dir: &Path, query: &str) -> Result<bool, String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let id = super::answered::held(&mut driven, &mut socket)?;
    let watch = 2;
    driven.published = Some(Vec::new());
    socket.heard = Some(Vec::new());
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(
            CallKind::Query,
            query,
            &object(&[("id", Value::String(id.clone()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let granted = socket
        .heard
        .take()
        .unwrap_or_default()
        .iter()
        .any(|frame| frame.contains(r#"\"field\":\"plain\""#));
    let answered = last(&driven, watch).is_some_and(|value| match value {
        Value::Object(fields) => {
            fields.len() == 1
                && fields.get("note").and_then(|note| note.get("_id"))
                    == Some(&Value::String(id.clone()))
        }
        _ => false,
    });
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "notes:move",
        &object(&[
            ("id", Value::String(id)),
            ("run", Value::String("titled".to_owned())),
        ]),
    )?;
    let shown = last(&driven, watch).is_some_and(|value| {
        value.get("note").and_then(|note| note.get("run"))
            == Some(&Value::String("titled".to_owned()))
    });
    socket.close();
    Ok(answered && granted && shown)
}

/// docs/spec/fields/disclosure.yaml, Returned: a result is read as Convex serializes it, each own
/// enumerable field once, by both ends: `check` holds of the answer online and, with `offline`
/// set, over the device's own offline write.
fn once(
    pack: &str,
    program: &str,
    dir: &Path,
    query: &str,
    check: &dyn Fn(&Value, bool) -> bool,
) -> Result<bool, String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let id = super::answered::held(&mut driven, &mut socket)?;
    let watch = 2;
    driven.published = Some(Vec::new());
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(
            CallKind::Query,
            query,
            &object(&[("id", Value::String(id.clone()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let online = last(&driven, watch).is_some_and(|value| check(&value, false));
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "notes:move",
        &object(&[
            ("id", Value::String(id)),
            ("run", Value::String("titled".to_owned())),
        ]),
    )?;
    let offline = last(&driven, watch).is_some_and(|value| check(&value, true));
    socket.close();
    Ok(online && offline)
}

/// docs/spec/fields/disclosure.yaml, Returned: the results with getters Convex reads once
/// ([`once`]), by query.
fn onced(pack: &str, program: &str, dir: &Path) -> Result<Once, String> {
    let unnamed = once(
        pack,
        program,
        &dir.join("unnamed"),
        "notes:unnamed",
        &|value, _| *value == object(&[("answer", Value::Float64(42.0))]),
    )?;
    let flipped = once(
        pack,
        program,
        &dir.join("flipped"),
        "notes:flipped",
        &|value, offline| {
            let run = value.get("note").and_then(|note| note.get("run"));
            value.get("reads") == Some(&Value::Float64(0.0))
                && run != Some(&Value::String("redacted".to_owned()))
                && (!offline || run == Some(&Value::String("titled".to_owned())))
        },
    )?;
    let pruned = once(
        pack,
        program,
        &dir.join("pruned"),
        "notes:pruned",
        &|value, offline| {
            let note = value.get("note");
            value.get("redact") == Some(&Value::Boolean(true))
                && note.is_some_and(|note| note.get("_id").is_some() && note.get("body").is_none())
                && (!offline
                    || note.and_then(|note| note.get("run"))
                        == Some(&Value::String("titled".to_owned())))
        },
    )?;
    let sibling = once(
        pack,
        program,
        &dir.join("sibling"),
        "notes:sibling",
        &|value, _| *value == object(&[("first", Value::Boolean(true))]),
    )?;
    let proxied = once(
        pack,
        program,
        &dir.join("proxied"),
        "notes:proxied",
        &|value, _| *value == object(&[("answer", Value::Float64(2.0))]),
    )?;
    let bytes = once(
        pack,
        program,
        &dir.join("bytes"),
        "notes:bytes",
        &|value, _| {
            *value
                == object(&[
                    ("a", Value::Bytes(vec![1])),
                    ("b", object(&[("c", Value::Boolean(true))])),
                ])
        },
    )?;
    let subclassed = once(
        pack,
        program,
        &dir.join("subclassed"),
        "notes:subclassed",
        &|value, _| *value == object(&[("a", Value::Bytes(vec![0, 0]))]),
    )?;
    Ok(vec![
        ("unnamed", unnamed),
        ("flipped", flipped),
        ("pruned", pruned),
        ("sibling", sibling),
        ("proxied", proxied),
        ("bytes", bytes),
        ("subclassed", subclassed),
    ])
}

/// docs/spec/sync/pages.yaml, Unreturned: another client's row joining what a boolean read and did
/// not return, its answer unchanged, reaches the device in no query update; the control, the rows
/// removed so the answer turns `false`, reaches it in one.
fn hidden(pack: &str, program: &str, dir: &Path) -> Result<Option<usize>, String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    socket.answer(&mut driven)?;
    let row = |n: u32| serde_json::json!({ "run": ANY, "n": n, "body": BODY });
    socket.write("reads:insert", &row(0))?;
    let watch = 1;
    driven.published = Some(Vec::new());
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(
            CallKind::Query,
            "reads:any",
            &object(&[("run", Value::String(ANY.to_owned()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let first = answered_true(&driven, watch);
    socket.heard = Some(Vec::new());
    socket.write("reads:insert", &row(1))?;
    socket.moved(&mut driven)?;
    socket.answer(&mut driven)?;
    let updated = socket
        .heard
        .take()
        .unwrap_or_default()
        .iter()
        .map(|frame| frame.matches("QueryUpdated").count())
        .sum();
    let held = answered_true(&driven, watch);
    for n in 0..2 {
        socket.write("reads:remove", &serde_json::json!({ "run": ANY, "n": n }))?;
    }
    socket.moved(&mut driven)?;
    socket.answer(&mut driven)?;
    let emptied = last(&driven, watch) == Some(Value::Boolean(false));
    socket.close();
    Ok((first && held && emptied).then_some(updated))
}

/// docs/spec/queries/watches.yaml, Named: what `reads:present` shows a device of a row another
/// device inserted, which no page of this one returns: online, then offline. Beside it, what the
/// writer's watch shows offline of its own insert the deployment refused.
fn elsewhere(pack: &str, program: &str, dir: &Path) -> Result<[String; 3], String> {
    let mut socket = Socket::open(program)?;
    let mut writer = Driven::apart(pack, &dir.join("writer"))?;
    socket.answer(&mut writer)?;
    let id = writer
        .call(
            CallKind::Mutation,
            "reads:insert",
            &object(&[
                ("run", Value::String(ELSEWHERE.to_owned())),
                ("n", Value::Float64(0.0)),
                ("body", Value::String(BODY.to_owned())),
            ]),
        )?
        .ok_or("reads:insert did not settle")?;
    socket.answer(&mut writer)?;
    socket.seat(1);
    let mut driven = Driven::apart(pack, &dir.join("reader"))?;
    socket.answer(&mut driven)?;
    let watch = 1;
    driven.published = Some(Vec::new());
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(CallKind::Query, "reads:present", &object(&[("id", id)])),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let online = format!("{:?}", published(&driven, watch));
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    let offline = format!("{:?}", published(&driven, watch));
    socket.seat(0);
    theirs(&mut socket, ELSEWHERE, 1, BODY)?;
    writer.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut writer)?;
    let refused = writer
        .call(
            CallKind::Mutation,
            "reads:claim",
            &object(&[
                ("run", Value::String(ELSEWHERE.to_owned())),
                ("n", Value::Float64(1.0)),
                ("body", Value::String(BODY.to_owned())),
                ("refuse", Value::Boolean(true)),
            ]),
        )?
        .ok_or("reads:claim did not settle")?;
    writer.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(&mut writer)?;
    writer.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut writer)?;
    writer.published = Some(Vec::new());
    writer.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(
            CallKind::Query,
            "reads:present",
            &object(&[("id", refused)]),
        ),
        hosted: true,
    }])?;
    let own = format!("{:?}", published(&writer, watch));
    let rejected = socket.rejected()?.len();
    socket.close();
    if rejected != 1 {
        return Err(format!("the deployment refused {rejected} writes"));
    }
    Ok([online, offline, own])
}

/// docs/spec/queries/watches.yaml, Unreturned: the edit holds a watch of `reads:thrown` keeps once
/// it has rerun offline over `n` inserts, each a newer row it reads and then throws over; a watch
/// that reran fewer than `n` times fails the row.
fn thrown(pack: &str, program: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut socket = Socket::open(program)?;
    let mut driven = Driven::opened(pack, &dir.join(format!("thrown-{n}")), true, &|_| Ok(()))?;
    socket.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Watch {
        watch: 2,
        provider: 0,
        request: request(
            CallKind::Query,
            "reads:thrown",
            &object(&[("run", Value::String(THROWN.to_owned()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    let runs = driven.core.watch_runs();
    for at in 0..n {
        driven.call(
            CallKind::Mutation,
            "reads:insert",
            &object(&[
                ("run", Value::String(THROWN.to_owned())),
                ("n", Value::Float64(f64::from(at))),
                ("body", Value::String(BODY.to_owned())),
            ]),
        )?;
    }
    let reran = driven.core.watch_runs() - runs;
    if reran < u64::from(n) {
        return Err(format!("reads:thrown reran {reran} times over {n} inserts"));
    }
    Ok(driven.core.watch_held())
}

/// docs/spec/sync/pages.yaml, Unreturned: a revision returned whole is returned by its `revId`,
/// whatever `_id` the handler added beside it, so the device holds it: how many revisions of a note
/// with one savepoint another query of the device lists offline, once it watched `history:whole`.
fn revised(pack: &str, program: &str, dir: &Path, annotated: bool) -> Result<usize, String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let id = super::answered::held(&mut driven, &mut socket)?;
    socket.write("history:save", &serde_json::json!({ "id": id }))?;
    let mut args = Object::new();
    args.insert("id", Value::String(id.clone()));
    if annotated {
        args.insert("annotated", Value::Boolean(true));
    }
    driven.drive(vec![CoreInput::Watch {
        watch: 2,
        provider: 0,
        request: request(CallKind::Query, "history:whole", &Value::Object(args)),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    let listed = driven.call(
        CallKind::Query,
        "history:list",
        &object(&[("id", Value::String(id))]),
    )?;
    socket.close();
    match listed {
        Some(Value::Array(revisions)) => Ok(revisions.len()),
        other => Err(format!("history:list answered {other:?}")),
    }
}

/// Prints, for a note's revision watched as returned and beside an added `_id`, whether the device
/// lists it offline.
fn listed(pack: &str, program: &str, dir: &Path) -> bool {
    let mut passed = true;
    for (held, annotated) in [("whole", false), ("whole beside an added _id", true)] {
        let store = dir.join(format!("revised-{annotated}"));
        let listed = match std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::create_dir(&store))
            .map_err(|error| format!("{}: {error}", store.display()))
            .and_then(|()| revised(pack, program, &store, annotated))
        {
            Ok(listed) => listed as u64,
            Err(error) => {
                eprintln!("withheld revised: {error}");
                return false;
            }
        };
        passed &= exact(
            "withheld",
            &format!(
                "revisions a device lists offline once it watched them returned {held} (docs/spec/sync/pages.yaml, Unreturned)"
            ),
            "revisions",
            listed,
            1,
        );
    }
    passed
}

/// The text the deployment answers a client's page read `open` of `name` over `args` with, its
/// connection's `query`th, signed in with `token` where one is given.
pub(super) fn answered(
    socket: &mut Socket,
    token: Option<&str>,
    query: u32,
    name: &str,
    (open, args): (&serde_json::Value, &serde_json::Value),
) -> Result<String, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": query,
        "newVersion": query + 1,
        "modifications": [{
            "type": "Add",
            "queryId": query,
            "udfPath": format!("{}/{name}", storage::WIRE_READ_MODULE),
            "args": [{
                (storage::WIRE_READ_ARGUMENT): open,
                (storage::WIRE_READ_ARGS): args,
            }],
        }],
    });
    socket
        .read_as(token, &frame.to_string())?
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .find_map(|transition| {
            transition["modifications"]
                .as_array()?
                .iter()
                .find(|modification| modification["queryId"] == query)
                .map(|modification| match modification["type"].as_str() {
                    Some("QueryUpdated") => modification["value"].to_string(),
                    _ => "failed".to_owned(),
                })
        })
        .ok_or_else(|| format!("{name} answered nothing"))
}

/// What `reads:chained`, `reads:doubled` and `reads:named` answer and mark as the rows they read
/// come to exist.
fn marks(socket: &mut Socket) -> Result<Marks, String> {
    let insert = |socket: &mut Socket, run: &str, body: &str| {
        socket.write(
            "reads:insert",
            &serde_json::json!({ "run": run, "n": 0, "body": body }),
        )
    };
    let read = |socket: &mut Socket, query: u32, name: &str, args: serde_json::Value| {
        let text = answered(
            socket,
            None,
            query,
            name,
            (&serde_json::json!({ "kind": "open" }), &args),
        )?;
        let parsed = |text: &str| {
            serde_json::from_str::<serde_json::Value>(text)
                .map_err(|error| format!("{name} answered {text}: {error}"))
        };
        let within = |value: &serde_json::Value, key: &str| {
            value[key]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{name} answered {text}"))
        };
        let answer = parsed(&within(&parsed(&text)?, "text")?)?;
        let result = parsed(&within(&answer, "result")?)?;
        Ok::<_, String>((result, answer["withheld"].clone()))
    };
    let mut marks = Marks::new();
    let user = serde_json::json!({ "run": USER });
    let (value, mark) = read(socket, 0, "reads:chained", user.clone())?;
    marks.push(("no user", value, mark));
    insert(socket, USER, ORG)?;
    let (value, mark) = read(socket, 1, "reads:chained", user.clone())?;
    marks.push(("a user naming no org", value, mark));
    insert(socket, ORG, BODY)?;
    let (value, mark) = read(socket, 2, "reads:chained", user.clone())?;
    marks.push(("a user naming an org", value, mark));
    insert(socket, USER, ORG)?;
    let (value, mark) = read(socket, 3, "reads:doubled", user)?;
    marks.push(("two users, the throw caught", value, mark));
    let id = socket
        .rows("reads")?
        .iter()
        .find(|row| row["run"] == ORG)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the org was not written")?;
    let (value, mark) = read(socket, 4, "reads:named", serde_json::json!({ "id": id }))?;
    marks.push(("an org read by id", value, mark));
    Ok(marks)
}

/// A case, and its answer on the wire without the row and with it.
type Told = (&'static str, [String; 2]);

/// The cases of a query whose handler answers alike whether a row the caller may not see exists or
/// not, and yet whose answer on the wire differs once it does: what the deployment tells of that row
/// (principles.Authorization).
fn told_apart(socket: &mut Socket) -> Result<Vec<Told>, String> {
    let insert = |socket: &mut Socket, run: &str, n: u32, body: &str| {
        socket.write(
            "reads:insert",
            &serde_json::json!({ "run": run, "n": n, "body": body }),
        )
    };
    let mut query = 100;
    let mut told = Vec::new();
    for (case, name, seen) in [
        ("a person looked up by address", "reads:looked", 0),
        (
            "a list filtered by permission, none shown",
            "reads:permitted",
            0,
        ),
        (
            "a list filtered by permission, two shown",
            "reads:permitted",
            2,
        ),
        (
            "a lookup that reads on once it finds one",
            "reads:chained",
            0,
        ),
    ] {
        let run = format!("apart-{query}");
        insert(socket, "apart-org", query, BODY)?;
        for n in 0..seen {
            insert(socket, &run, n + 1, "shown")?;
        }
        let args = serde_json::json!({ "run": run });
        let mut read = |socket: &mut Socket| {
            query += 1;
            let open = serde_json::json!({ "kind": "open" });
            let text = answered(socket, None, query - 1, name, (&open, &args))?;
            serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|value| value["text"].as_str().map(str::to_owned))
                .ok_or_else(|| format!("{name} answered {text}"))
        };
        let without = read(socket)?;
        insert(socket, &run, 0, "apart-org")?;
        let with = read(socket)?;
        told.push((case, [without, with]));
    }
    Ok(told)
}

/// Prints, of each case, whether its answer is one with the row and without it.
fn alike(apart: &[Told]) -> bool {
    apart.iter().fold(true, |pass, (case, [without, with])| {
        println!(
            "gate {}",
            serde_json::json!({
                "gate": format!("{case}, is answered alike on the wire whether or not a row its caller may not see exists (principles.Authorization)"),
                "pass": without == with,
                "facts": { "without": without, "with": with },
            })
        );
        pass && without == with
    })
}

/// Prints whether each read marked the rows it did not return as its spec rule says.
fn marked(marks: &Marks) -> bool {
    let expected = [None, Some("unique"), Some("both"), Some("scan"), None];
    let pass = marks.len() == expected.len()
        && marks
            .iter()
            .zip(expected)
            .all(|((_, value, mark), expected)| value == "same" && mark.as_str() == expected);
    let facts: Vec<_> = marks
        .iter()
        .map(|(case, value, mark)| {
            serde_json::json!({ "case": case, "answer": value, "marks": mark, "one bit": !mark.is_null() })
        })
        .collect();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a read's answer marks the rows it read and did not return by a scan or a `unique` that found them, as a scan where it threw over two, and one read by id not at all (docs/spec/sync/pages.yaml, Unreturned; principles.Authorization)",
            "pass": pass,
            "facts": facts,
        })
    );
    pass
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Withheld, String> {
    let mut socket = Socket::open(program)?;
    let mut driven = Driven::opened(pack, &dir.join("exists"), true, &|_| Ok(()))?;
    socket.answer(&mut driven)?;
    socket.write(
        "reads:insert",
        &serde_json::json!({ "run": RUN, "n": 0, "body": BODY }),
    )?;
    let id = socket
        .rows("reads")?
        .iter()
        .find(|row| row["run"] == RUN)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the row was not written")?;
    socket.heard = Some(Vec::new());
    driven.published = Some(Vec::new());
    let watch = 1;
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(
            CallKind::Query,
            "reads:exists",
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(0.0)),
            ]),
        ),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let first = answered_true(&driven, watch);
    socket.write(
        "reads:bump",
        &serde_json::json!({ "run": RUN, "n": 0, "body": REWRITTEN }),
    )?;
    socket.answer(&mut driven)?;
    let second = answered_true(&driven, watch);
    let heard = socket.heard.take().unwrap_or_default();
    let shown = projected(&mut driven, &mut socket)?;
    let marks = marks(&mut socket)?;
    let apart = told_apart(&mut socket)?;
    socket.close();
    let redacted = redacted(pack, program, &dir.join("redacted"))?;
    let mut moved_by = Moved::new();
    for query in [
        "literal",
        "assigned",
        "dropped",
        "getter",
        "replaced",
        "unlisted",
        "installed",
        "disowned",
        "included",
    ] {
        let held = moved(pack, program, &dir.join(query), &format!("notes:{query}"))?;
        moved_by.push((query, held));
    }
    let mut boxed_by = Boxed::new();
    for query in ["boxed", "wrapped", "twice", "owned", "nested"] {
        let held = boxed(pack, program, &dir.join(query), &format!("notes:{query}"))?;
        boxed_by.push((query, held));
    }
    Ok(Withheld {
        marks,
        apart,
        once: onced(pack, program, dir)?,
        hidden: hidden(pack, program, &dir.join("hidden"))?,
        shown,
        redacted,
        moved: moved_by,
        boxed: boxed_by,
        named: (first && second).then(|| {
            heard
                .iter()
                .filter(|frame| {
                    frame.contains(id.as_str()) || frame.contains(BODY) || frame.contains(REWRITTEN)
                })
                .count()
        }),
    })
}

/// docs/spec/mutations/online.yaml, Unheld: what a get, a patch, a replace and a delete by id of
/// rows another device inserted, which this device holds none of, do on it offline, and what the
/// deployment holds of them once it is online: the calls the device ran itself, the run's rows,
/// and the writes refused.
fn decided(pack: &str, program: &str, dir: &Path) -> Result<(usize, Vec<String>, usize), String> {
    let mut socket = Socket::open(program)?;
    let mut writer = Driven::apart(pack, &dir.join("writer"))?;
    socket.answer(&mut writer)?;
    let run = || ("run", Value::String(DECIDED.to_owned()));
    let body = |body: &str| ("body", Value::String(body.to_owned()));
    let mut ids = Vec::new();
    for n in 0..4 {
        let row = object(&[run(), ("n", Value::Float64(f64::from(n))), body(BODY)]);
        ids.push(
            writer
                .call(CallKind::Mutation, "reads:insert", &row)?
                .ok_or("reads:insert did not settle")?,
        );
        socket.answer(&mut writer)?;
    }
    let [got, patched, replaced, dropped] =
        <[Value; 4]>::try_from(ids).map_err(|_| "four rows were not inserted".to_owned())?;
    socket.seat(1);
    let mut driven = Driven::apart(pack, &dir.join("reader"))?;
    socket.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(&mut driven)?;
    let calls = [
        (
            "reads:seen",
            object(&[("id", got), run(), ("n", Value::Float64(10.0))]),
        ),
        ("reads:edit", object(&[("id", patched), body("patched")])),
        (
            "reads:swap",
            object(&[
                ("id", replaced),
                run(),
                ("n", Value::Float64(2.0)),
                body("replaced"),
            ]),
        ),
        ("reads:drop", object(&[("id", dropped)])),
    ];
    let mut ran = 0;
    for (name, args) in calls {
        ran += usize::from(!matches!(
            driven.call(CallKind::Mutation, name, &args),
            Ok(None)
        ));
    }
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(&mut driven)?;
    let mut rows: Vec<String> = socket
        .rows("reads")?
        .iter()
        .filter(|row| row["run"] == DECIDED)
        .map(|row| format!("{}:{}", row["n"], row["body"].as_str().unwrap_or_default()))
        .collect();
    rows.sort_unstable();
    let rejected = socket.rejected()?.len();
    socket.close();
    Ok((ran, rows, rejected))
}

/// Prints whether mutations over rows another device inserted are the deployment's to decide.
fn deferred(pack: &str, program: &str, dir: &Path) -> bool {
    let measured = decided(pack, program, dir);
    let landed = [
        format!("0:{BODY}"),
        format!("10:{BODY}"),
        "1:patched".to_owned(),
        "2:replaced".to_owned(),
    ];
    let pass = match &measured {
        Ok((ran, rows, rejected)) => *ran == 0 && rows == &landed && *rejected == 0,
        Err(error) => {
            eprintln!("withheld decided: {error}");
            false
        }
    };
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a get, patch, replace or delete by id of a row another device inserted, which this device does not hold, runs nothing on it and is the deployment's to decide, which applies each as plain Convex does (docs/spec/mutations/online.yaml, Unheld)",
            "pass": pass,
            "facts": { "ran here, rows, refused": format!("{measured:?}") },
        })
    );
    pass
}

/// Prints whether a by-id read of a row another device inserted answers as its spec rule says.
fn named(pack: &str, program: &str, dir: &Path) -> bool {
    let elsewhere = elsewhere(pack, program, dir);
    let pass = match &elsewhere {
        Ok([online, offline, own]) => {
            let present = |held| format!("{:?}", Some(Ok::<_, String>(Value::Boolean(held))));
            *online == present(true) && *offline == present(true) && *own == present(false)
        }
        Err(error) => {
            eprintln!("withheld elsewhere: {error}");
            false
        }
    };
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a query that reads by id a row another device inserted and returns none of it answers the deployment's copy, online and offline, never its run over a store without the row, and one that reads the device's own refused insert reads it absent (docs/spec/queries/watches.yaml, Named)",
            "pass": pass,
            "facts": { "online, offline, own refused": format!("{elsewhere:?}") },
        })
    );
    pass
}

/// The gates over rows another device inserted: a query's ([`named`]) and mutations'
/// ([`deferred`]).
fn foreign(pack: &str, program: &str, dir: &Path) -> bool {
    named(pack, program, &dir.join("elsewhere")) & deferred(pack, program, &dir.join("decided"))
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale withheld <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("withheld"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    let returned = listed(pack, program, &dir);
    let uncovered: Result<Vec<_>, String> = ["reads:flagged", "reads:counted", "reads:counting"]
        .iter()
        .map(|query| {
            Ok((
                *query,
                uncovered(pack, program, &dir.join(query.replace(':', "-")), query)?,
            ))
        })
        .collect();
    let read_back = read_back(pack, program, &dir.join("reopened"));
    let ranged = ranged::run(pack, program, &dir);
    let told = told(pack, program, &dir) & foreign(pack, program, &dir);
    let held = thrown(pack, program, &dir, RERUNS)
        .and_then(|small| Ok((small, thrown(pack, program, &dir, 10 * RERUNS)?)));
    std::fs::remove_dir_all(&dir).ok();
    let held = match held {
        Ok(held) => held,
        Err(error) => {
            eprintln!("withheld thrown: {error}");
            return ExitCode::FAILURE;
        }
    };
    let kept = held.1 <= 2 * held.0.max(1);
    println!(
        "{}",
        gate(
            "withheld",
            "edit holds a watch keeps once its query reran offline over n newer rows, each read and thrown over",
            "edit holds",
            (u64::from(RERUNS), u64::from(10 * RERUNS)),
            held,
            "<= 2x",
            kept,
        )
    );
    let withheld = match measured {
        Ok(withheld) => withheld,
        Err(error) => {
            eprintln!("withheld: {error}");
            return ExitCode::FAILURE;
        }
    };
    let marked = marked(&withheld.marks) & alike(&withheld.apart);
    let pass = withheld.named == Some(0)
        && withheld.shown
        && withheld.redacted
        && withheld.moved.iter().all(|(_, held)| *held)
        && withheld.boxed.iter().all(|(_, held)| *held)
        && withheld.once.iter().all(|(_, held)| *held)
        && withheld.hidden == Some(0);
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a boolean over a row it never returns names the row in no frame, and a whole row's watch shows the device's own write that projects it, as a row with a replaced collaborative value's, or with an equal literal it never read, an assigned value or a deleted field, shows the device's own write, and a row joining what a boolean read and did not return hands the device no update (docs/spec/sync/pages.yaml, Unreturned; docs/spec/queries/watches.yaml, Unreturned)",
            "pass": pass,
            "facts": { "named": withheld.named, "shown": withheld.shown, "redacted": withheld.redacted, "moved": withheld.moved.iter().copied().collect::<std::collections::BTreeMap<_, _>>(), "boxed": withheld.boxed.iter().copied().collect::<std::collections::BTreeMap<_, _>>(), "once": withheld.once.iter().copied().collect::<std::collections::BTreeMap<_, _>>(), "hidden": withheld.hidden },
        })
    );
    let uncovered = match uncovered {
        Ok(shown) => shown,
        Err(error) => {
            eprintln!("withheld uncovered: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut covered = true;
    for (query, [before, offline, online]) in &uncovered {
        let held = if *query == "reads:flagged" {
            let off = Some(Ok(Value::String("off".to_owned())));
            *before == off && *offline == off && *online == Some(Ok(Value::Float64(1.0)))
        } else {
            counted(before.as_ref(), "off", 0.0)
                && counted(offline.as_ref(), "off", 0.0)
                && counted(online.as_ref(), "on", 1.0)
        };
        covered &= held;
        println!(
            "gate {}",
            serde_json::json!({
                "gate": format!("{query}: a device's own offline write that turns a query to an index range the deployment's run never read, where the deployment holds a row the device lacks, keeps the deployment's last answer until the next lands, never a run over the rows the device holds (docs/spec/queries/watches.yaml, Unreturned, Holds; principles.Deterministic)"),
                "pass": held,
                "facts": { "before": format!("{before:?}"), "offline": format!("{offline:?}"), "online": format!("{online:?}") },
            })
        );
    }
    if pass && kept && covered && marked && returned && read_back && ranged && told {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
