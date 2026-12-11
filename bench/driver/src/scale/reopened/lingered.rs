//! Reopens, lags, moves, lingering writes and their gate.

use super::super::fold::logged;
use remote::{Command, RemoteScope};
use sequence::Writer;
use sequence::fold::{Fold, Op, Row};
use std::path::Path;
use std::sync::Arc;
use storage::{EmbeddedStore, Value};
use value::Object;

use super::{Answers, BODY, Ended, Played, Pushes, ROW, Setup, pull, subscription};

/// The text of a value of the field log's kind, its first item's.
pub fn text(value: &Value) -> String {
    match value {
        Value::Array(items) => match items.first() {
            Some(Value::Object(item)) => match item.get("text") {
                Some(Value::String(text)) => text.clone(),
                _ => String::new(),
            },
            _ => String::new(),
        },
        _ => String::new(),
    }
}

pub fn seed() -> Result<String, String> {
    let writer = Writer::deployment();
    let mut log = Fold::new(super::super::fold::logged_kind(), Fold::TOP);
    let frontier = log.frontier();
    let ops = log
        .write(None, (&writer, 1), (&writer, 1), &logged(BODY))
        .map_err(|error| error.to_string())?;
    let row = Row {
        writer,
        counter: 1,
        stamp: 1,
        frontier,
        ops,
    };
    Ok(super::super::driver::base64(&row.encode()))
}

pub fn rows(count: u64) -> Result<Vec<String>, String> {
    let writer = Writer::deployment();
    let mut log = Fold::new(super::super::fold::logged_kind(), Fold::TOP);
    let mut clock = 1;
    let mut text = String::new();
    let mut rows = Vec::new();
    for counter in 1..=count {
        text.push('x');
        let frontier = log.frontier();
        let written = super::super::fold::edited(log.value(None).ok().as_ref(), &text);
        let ops = log
            .write(None, (&writer, counter), (&writer, clock), &written)
            .map_err(|error| error.to_string())?;
        clock += ops.iter().map(Op::minted).sum::<u64>();
        log.settle(&writer, counter, counter)
            .map_err(|error| error.to_string())?;
        let row = Row {
            writer,
            counter,
            stamp: counter,
            frontier,
            ops,
        };
        rows.push(super::super::driver::base64(&row.encode()));
    }
    Ok(rows)
}

pub fn fresh(
    dir: &Path,
    name: &str,
    setup: Setup,
) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
    let (store, entropy) = super::super::driver::store(dir, name)?;
    let mut schema = crate::fixture::device::logged();
    for table in &mut schema.tables {
        let mut def = (**table).clone();
        for field in &mut def.merge_fields {
            field.optional = setup.optional;
        }
        *table = Arc::new(def);
    }
    super::super::driver::prepare(&store, &schema)
        .and_then(|()| store.identity().write("unauthenticated", None, None))
        .map_err(|error| error.to_string())?;
    Ok((store, entropy))
}

pub fn read(store: &EmbeddedStore) -> Result<&'static str, String> {
    let image = store
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    if image.is_none() {
        return Ok("absent");
    }
    Ok(if image.is_some_and(|row| row.get("body").is_some()) {
        "readable"
    } else {
        "pending"
    })
}

pub fn leave(function: &str) -> Command {
    Command::Scope(RemoteScope {
        leave: vec![subscription(function)],
        ..RemoteScope::default()
    })
}

pub fn scope(hold: &[&str], release: &[&str]) -> Command {
    Command::Scope(RemoteScope {
        hold: hold.iter().map(|function| subscription(function)).collect(),
        release: release
            .iter()
            .map(|function| subscription(function))
            .collect(),
        leave: Vec::new(),
    })
}

/// docs/spec/fields/log.yaml, Followed
pub fn reopen(dir: &Path) -> Result<([&'static str; 4], [bool; 2], usize), String> {
    let (mut played, reader) = Played::open(dir, "reopened", Setup::default(), &["notes:list"])?;
    let manifest = read(&reader)?;
    played.rows.clear();
    played.scoped(3, scope(&["notes:get"], &[]))?;
    let opened = read(&reader)?;
    let landed = played.named();
    played.scoped(5, scope(&[], &["notes:get"]))?;
    let closed = read(&reader)?;
    played.rows.clear();
    played.scoped(7, scope(&["notes:get"], &[]))?;
    let reopened = read(&reader)?;
    let whole = played
        .rows
        .iter()
        .filter(|row| row.fields.is_empty())
        .count();
    Ok((
        [manifest, opened, closed, reopened],
        [landed, played.named()],
        whole,
    ))
}

pub fn started(dir: &Path) -> Result<(usize, usize), String> {
    let setup = Setup {
        optional: true,
        ..Setup::default()
    };
    let (mut played, _reader) = Played::open(dir, "started", setup, &["notes:list"])?;
    played.rows.clear();
    played.scoped(3, scope(&["notes:get"], &[]))?;
    Ok(played.moves())
}

/// docs/spec/fields/sequencer.yaml, Lag
pub fn lagged(dir: &Path) -> Result<[usize; 3], String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        reach: Some(1),
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "lagged", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    let (pushed, answered) = (played.pushed, played.settlements);
    played.bounded()?;
    Ok([pushed, answered, played.settlements])
}

/// docs/spec/fields/log.yaml, Reread
pub fn unmoved(dir: &Path, name: &str, undo: bool) -> Result<[usize; 7], String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        reach: Some(1),
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, name, setup, &["notes:get"])?;
    let value = played.body();
    written(&mut played, &reader, "m1", &format!("{value}y"))?;
    if undo {
        written(&mut played, &reader, "m2", &value)?;
    }
    let (owed, naming, before) = (played.settlements, played.owned.len(), played.rereads);
    played.passed()?;
    Ok([
        played.pushed,
        owed,
        naming,
        before,
        played.rereads,
        played.known,
        played.settlements,
    ])
}

/// docs/spec/fields/log.yaml, Feed
pub fn changed(dir: &Path) -> Result<[usize; 2], String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        reach: Some(1),
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "changed", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.bounded()?;
    Ok([played.rereads, played.settlements])
}

/// docs/spec/fields/log.yaml, Flipped
pub fn flipped(dir: &Path) -> Result<[usize; 3], String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        reach: Some(1),
        flips: true,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "flipped", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.passed()?;
    Ok([played.rereads, played.settlements, played.revisions])
}

pub fn attached(dir: &Path) -> Result<[usize; 3], String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        reach: Some(1),
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "attached", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.scoped(5, leave("notes:get"))?;
    let left = played.settlements;
    played.scoped(7, scope(&["notes:get"], &[]))?;
    let back = played.settlements;
    played.bounded()?;
    Ok([left, back, played.settlements])
}

/// docs/spec/fields/log.yaml, Seeded
/// docs/spec/sync/pages.yaml, Closed
pub fn sealed(dir: &Path) -> Result<[usize; 6], String> {
    let setup = Setup {
        sealing: true,
        pushes: Pushes::Merged,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "sealed", setup, &["notes:get"])?;
    written(&mut played, &reader, "m1", "hellox")?;
    let (asked, waiting) = (played.sealed.len(), played.pushed);
    played.scoped(5, leave("notes:get"))?;
    let lingering = played.followed();
    played.release()?;
    let (pushed, left) = (played.pushed, played.followed());
    played.scoped(7, scope(&["notes:get"], &[]))?;
    Ok([asked, waiting, lingering, pushed, left, played.followed()])
}

pub fn landed(dir: &Path, count: usize, optional: bool) -> Result<[(u64, usize); 2], String> {
    let setup = Setup {
        count,
        optional,
        ..Setup::default()
    };
    let (mut played, reader) =
        Played::open(dir, &format!("landed-{count}-{optional}"), setup, &[])?;
    let operations = || reader.maintenance().counters().operations;
    let before = operations();
    played.scoped(3, scope(&["notes:get"], &[]))?;
    let first = (operations() - before, played.moves().0);
    let before = operations();
    played.scoped(5, scope(&["notes:one"], &[]))?;
    Ok([first, (operations() - before, played.moves().0)])
}

/// docs/spec/sync/auth/switch.yaml, Ends
pub fn moved(dir: &Path) -> Result<(Ended, &'static str), String> {
    let (mut played, reader) = Played::open(dir, "moved", Setup::default(), &["notes:list"])?;
    let manifest = read(&reader)?;
    let identity = value::Value::Object(Object::from_iter([(
        "tokenIdentifier".to_owned(),
        value::Value::String("signed".to_owned()),
    )]));
    reader
        .identity()
        .write("user|signed", Some(&identity), None)
        .map_err(|error| error.to_string())?;
    played.call(3, pull());
    played.drain()?;
    Ok((played.ended, manifest))
}

/// A first write of the row's field, the one thing that follows it (docs/spec/fields/log.yaml,
/// Followed), and the turn that reads its feed.
pub fn written(
    played: &mut Played,
    store: &EmbeddedStore,
    id: &str,
    value: &str,
) -> Result<(), String> {
    super::super::lacked::logged(store, id, ROW, value)?;
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()
}

/// docs/spec/sync/pages.yaml, Closed
pub fn lingered(dir: &Path, n: usize, wide: bool, left: bool) -> Result<(u64, u64), String> {
    let mut order = (0..n).collect::<Vec<_>>();
    let answers = if wide { n } else { 8 };
    if wide {
        order.sort_by_key(|at| storage::reference("notes", &format!("r{at}"), "body"));
    }
    let names = if wide {
        vec!["notes:get".to_owned()]
    } else {
        (0..n).map(|at| format!("notes:at{at}")).collect()
    };
    let functions = names.iter().map(String::as_str).collect::<Vec<_>>();
    let setup = Setup {
        pages: 3,
        count: if wide { n } else { 1 },
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(
        dir,
        &format!("lingered-{n}-{wide}-{left}"),
        setup,
        &functions,
    )?;
    let value = format!("{}y", played.body());
    played.room = 0;
    played.quiet = true;
    played.opens = usize::MAX;
    let first = order[0];
    super::super::lacked::logged(&reader, &format!("m{first}"), &format!("r{first}"), &value)?;
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    for at in order.into_iter().skip(1) {
        super::super::lacked::logged(&reader, &format!("m{at}"), &format!("r{at}"), &value)?;
    }
    played.call(
        10,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    if left {
        played.scoped(
            11,
            Command::Scope(RemoteScope {
                leave: functions
                    .iter()
                    .map(|function| subscription(function))
                    .collect(),
                ..RemoteScope::default()
            }),
        )?;
    }
    let mut spent = 0;
    for _ in 0..answers {
        spent += played.answer_held(&reader)?;
    }
    Ok((spent / answers as u64, played.pushed as u64))
}

/// docs/spec/sync/pages.yaml, Closed: the pages still lingering and asleep once `moved` has
/// happened to a page left while a record of its field waits.
pub fn left_by(
    dir: &Path,
    name: &str,
    moved: fn(&mut Played) -> Result<(), String>,
) -> Result<(usize, usize), String> {
    let sealing = name.ends_with("forgotten");
    let setup = Setup {
        sealing,
        pages: if sealing { 0 } else { 3 },
        pushes: if sealing {
            Pushes::Merged
        } else {
            Pushes::Unanswered
        },
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, name, setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.scoped(5, leave("notes:get"))?;
    moved(&mut played)?;
    let stall = played.driver.stall();
    Ok((
        stall.matches("lingering=true").count(),
        stall.matches("dormant=true").count(),
    ))
}

/// docs/spec/sync/pages.yaml, Closed: a page left with one record unanswered, then a second
/// field of it going unanswered (`landed`: a write to a landed field; `grown`: a watch that adds
/// a row), then the first answered.
pub fn kept_by(dir: &Path, name: &str) -> Result<(usize, usize), String> {
    let grown = name.ends_with("grown");
    let setup = Setup {
        pages: 3,
        pushes: Pushes::Unanswered,
        count: 1 + usize::from(!grown),
        ..Setup::default()
    };
    let functions = if grown {
        vec!["notes:get", "notes:at1"]
    } else {
        vec!["notes:get"]
    };
    let (mut played, reader) = Played::open(dir, name, setup, &functions)?;
    played.room = 0;
    played.quiet = true;
    let value = format!("{}y", played.body());
    let write = |played: &mut Played, id: &str, row: &str| -> Result<(), String> {
        super::super::lacked::logged(&reader, id, row, &value)?;
        played.call(
            9,
            Command::Pull {
                local_progress: true,
            },
        );
        played.drain()
    };
    if name.ends_with("-landed") {
        write(&mut played, "m1", "r1")?;
        played.answer_held(&reader)?;
    }
    write(&mut played, "m2", ROW)?;
    played.scoped(5, leave("notes:get"))?;
    if grown {
        write(&mut played, "m3", "r1")?;
        played.count = 2;
        played.handed()?;
    } else {
        write(&mut played, "m3", "r1")?;
    }
    played.answer_held(&reader)?;
    let stall = played.driver.stall();
    Ok((
        stall.matches("lingering=true").count(),
        stall.matches("dormant=true").count(),
    ))
}

/// docs/spec/sync/pages.yaml, Closed: a page in use whose landed field is answered, written, then
/// left.
pub fn written_then_left(dir: &Path, same_turn: bool) -> Result<(usize, usize), String> {
    let setup = Setup {
        pages: 3,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(
        dir,
        &format!("kept-written-{same_turn}"),
        setup,
        &["notes:get"],
    )?;
    played.room = 0;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.answer_held(&reader)?;
    played.tails()?;
    if same_turn {
        super::super::lacked::logged(&reader, "m2", ROW, &format!("{value}z"))?;
    } else {
        written(&mut played, &reader, "m2", &format!("{value}z"))?;
    }
    played.scoped(5, leave("notes:get"))?;
    let stall = played.driver.stall();
    Ok((
        stall.matches("lingering=true").count(),
        stall.matches("dormant=true").count(),
    ))
}

pub fn emptied(played: &mut Played) -> Result<(), String> {
    let empty = serde_json::json!({
        "members": [],
        "changes": [],
        "files": [],
        "result": {"page": [], "isDone": true, "continueCursor": "c"},
        "resultRows": [],
        "resultHash": "empty"
    });
    let mut updates = Vec::new();
    let requests = played
        .feeds
        .iter()
        .map(|(query, (request, _))| (*query, request.clone()))
        .collect::<Vec<_>>();
    for (query, request) in requests {
        played.served.repage(&request, empty.clone());
        if let Some(answer) = played.served.answer(query, &request) {
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                answer?
            ));
        }
    }
    played.transition(&updates);
    played.drain()
}

pub fn let_go(played: &mut Played) -> Result<(), String> {
    played.answers = Answers::Walked;
    let updates = played
        .feeds
        .keys()
        .map(|query| played.tail(*query, true))
        .collect::<Vec<_>>();
    played.transition(&updates);
    played.drain()
}

pub fn lagged_ops(dir: &Path, n: usize) -> Result<u64, String> {
    let setup = Setup {
        pages: 3,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("lagged-{n}"), setup, &["notes:get"])?;
    played.room = 0;
    played.quiet = true;
    let value = format!("{}y", played.body());
    for at in 0..n {
        super::super::lacked::logged(&reader, &format!("m{at}"), ROW, &value)?;
        played.call(
            9,
            Command::Pull {
                local_progress: true,
            },
        );
        played.drain()?;
    }
    for _ in 0..n {
        played.answer_held(&reader)?;
    }
    let place = ("notes".to_owned(), ROW.to_owned(), "body".to_owned());
    let before = reader.maintenance().counters().operations;
    reader
        .fields()
        .pending(&place)
        .map_err(|error| error.to_string())?;
    Ok(reader.maintenance().counters().operations - before)
}

pub fn lingered_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 100;
    let mut held = true;
    for (wide, n, unit, name) in [
        (
            false,
            N,
            "store operations a push answer",
            "lingered: a push answer, pages left with records unanswered",
        ),
        (
            true,
            N / 5,
            "store operations a push answer",
            "lingered: a push answer, one wide page left, beyond the watch a page in use holds",
        ),
    ] {
        let beyond = |n: usize| -> Result<(u64, u64), String> {
            let (left, kept) = (
                lingered(dir, n, wide, true)?,
                lingered(dir, n, wide, false)?,
            );
            Ok((left.0.saturating_sub(if wide { kept.0 } else { 0 }), left.1))
        };
        let (small, large) = (beyond(n)?, beyond(10 * n)?);
        println!(
            "H8 lingered, wide {wide}: {n} rows, {} {unit}, {} pushes sent; {} rows, {} {unit}, {} pushes sent",
            small.0,
            small.1,
            10 * n,
            large.0,
            large.1
        );
        held &= super::super::flat("H8", name, unit, n as u64, small.0, large.0);
    }
    let (small, large) = (lagged_ops(dir, N)?, lagged_ops(dir, 10 * N)?);
    held &= super::super::flat(
        "H8",
        "unanswered: a field whose answered records its feed has not carried",
        "store operations a check",
        N as u64,
        small,
        large,
    );
    for (name, moved, expected) in [
        (
            "dropped",
            emptied as fn(&mut Played) -> Result<(), String>,
            (0, 1),
        ),
        ("forgotten", let_go, (0, 1)),
    ] {
        let (lingering, asleep) = left_by(dir, &format!("left-{name}"), moved)?;
        let pass = (lingering, asleep) == expected;
        println!(
            "{}",
            super::super::gate(
                "H8",
                &format!("lingered: a page whose field is {name}"),
                "pages lingering",
                (1, 1),
                (lingering, lingering),
                &format!("= {}, {} asleep", expected.0, expected.1),
                pass
            )
        );
        held &= pass;
    }
    for name in [
        "kept-landed",
        "kept-grown",
        "kept-written",
        "kept-same-turn",
    ] {
        let (lingering, asleep) = if name == "kept-written" || name == "kept-same-turn" {
            written_then_left(dir, name == "kept-same-turn")?
        } else {
            kept_by(dir, name)?
        };
        let pass = (lingering, asleep) == (1, 0);
        println!(
            "{}",
            super::super::gate(
                "H8",
                &format!("lingered: a page keeps lingering, a field going unanswered ({name})"),
                "pages lingering",
                (1, 1),
                (lingering, lingering),
                "= 1, 0 asleep",
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}
