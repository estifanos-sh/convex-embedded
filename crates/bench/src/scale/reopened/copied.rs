//! Copied records, answers, asleep stores, frontiers, walks and overlaps.

use super::super::fold::rich;
use remote::Command;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use storage::{EmbeddedStore, Value};

use super::{
    Answers, Calls, Compared, Counted, Ended, Played, Pushes, ROW, Setup, Then, leave, pull, read,
    scope, text, written,
};

#[derive(Clone, Copy)]
pub(super) enum Record {
    Field(&'static str),
    Plain,
}

pub(super) struct Copied {
    pub(in super::super) name: &'static str,
    pub(in super::super) records: &'static [Record],
    pub(in super::super) copy: &'static [(i64, Option<&'static str>)],
    pub(in super::super) refused: &'static [i64],
    pub(in super::super) stamped: &'static [i64],
    pub(in super::super) late: Option<(&'static str, Option<&'static str>)>,
    pub(in super::super) settled: &'static str,
    pub(in super::super) same: bool,
    pub(in super::super) then: Then,
}

pub(super) const COPIES: [Copied; 17] = [
    Copied {
        name: "at its counter",
        records: &[Record::Field("xab"), Record::Field("cxab")],
        copy: &[(1, Some("xaT"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "cxaT",
    },
    Copied {
        name: "below a reclaimed row",
        records: &[Record::Plain, Record::Field("xab"), Record::Field("cxab")],
        copy: &[(1, Some("xaS")), (2, Some("xaST"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "cxaST",
    },
    Copied {
        name: "no row in the field",
        records: &[Record::Field("xab"), Record::Field("cxab")],
        copy: &[(1, None)],
        refused: &[],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "cxa",
    },
    Copied {
        name: "past the field's own record",
        records: &[Record::Plain, Record::Plain, Record::Field("xab")],
        copy: &[(1, Some("xaS")), (2, Some("xaST"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "xaSTb",
    },
    Copied {
        name: "under a reclaimed row",
        records: &[Record::Plain, Record::Field("xab")],
        copy: &[(1, Some("xaS")), (2, None)],
        refused: &[],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "xaS",
    },
    Copied {
        name: "below a refused row",
        records: &[Record::Field("xab"), Record::Field("cxab")],
        copy: &[(1, Some("xaT"))],
        refused: &[2],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "xaT",
    },
    Copied {
        name: "below a refused row, a later record merged",
        records: &[Record::Field("xab"), Record::Field("cxab")],
        copy: &[(1, Some("xaT"))],
        refused: &[2],
        stamped: &[],
        late: Some(("cxaT", None)),
        same: false,
        then: Then::Nothing,
        settled: "cxaT",
    },
    Copied {
        name: "under a receipt",
        records: &[
            Record::Field("xab"),
            Record::Field("xabc"),
            Record::Field("xabcd"),
        ],
        copy: &[(1, Some(""))],
        refused: &[],
        stamped: &[2],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "xabcd",
    },
    Copied {
        name: "under a receipt, a later record acked",
        records: &[
            Record::Field("xab"),
            Record::Field("xabc"),
            Record::Field("xabcd"),
        ],
        copy: &[(1, Some(""))],
        refused: &[],
        stamped: &[2],
        late: Some(("cxabcd", Some(""))),
        same: false,
        then: Then::Nothing,
        settled: "cxabcd",
    },
    Copied {
        name: "under a receipt, a later record reclaimed",
        records: &[
            Record::Field("xab"),
            Record::Field("xabc"),
            Record::Field("xabcd"),
        ],
        copy: &[(1, Some(""))],
        refused: &[],
        stamped: &[2],
        late: Some(("cxabcd", Some("xabcdL"))),
        same: false,
        then: Then::Nothing,
        settled: "xabcdL",
    },
    Copied {
        name: "at its counter, the copy minting its ids, a moved record naming them",
        records: &[Record::Field("xab"), Record::Field("xabc")],
        copy: &[(1, Some("xaT"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Nothing,
        settled: "xaTc",
    },
    Copied {
        name: "at its counter, the copy minting its ids, a moved record deleting across its inserts",
        records: &[
            Record::Field("xab"),
            Record::Field("xabc"),
            Record::Field("xabcd"),
            Record::Field("x"),
        ],
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Nothing,
        settled: "xUTV",
    },
    Copied {
        name: "deleting across its inserts, then typed while the moved records wait",
        records: DELETING,
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Typed,
        settled: "xUTVW",
    },
    Copied {
        name: "deleting across its inserts, the second moved record refused",
        records: DELETING,
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Refused,
        settled: "xaUTdV",
    },
    Copied {
        name: "deleting across its inserts, a third writer's rows carried",
        records: DELETING,
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Third,
        settled: "xUTVQQQ",
    },
    Copied {
        name: "moved before the copy's ids, typed, the second moved record and the typed one refused",
        records: &[
            Record::Field("xab"),
            Record::Field("xabc"),
            Record::Field("Pxabc"),
            Record::Field("QPxabc"),
        ],
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Shadowed,
        settled: "PxaUTV",
    },
    Copied {
        name: "deleting across its inserts, a live twin's carried row naming a moved one",
        records: DELETING,
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Twin,
        settled: "xUTVL",
    },
];

pub(super) const DELETING: &[Record] = &[
    Record::Field("xab"),
    Record::Field("xabc"),
    Record::Field("xabcd"),
    Record::Field("x"),
];

/// docs/spec/sync/reclaim.yaml, Reclaimed, Rotate, Wait
pub(super) fn copied(
    dir: &Path,
    (index, case): (usize, &Copied),
    awake: bool,
    early: bool,
) -> Result<(Compared, Option<u64>, usize), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let name = format!("copied-{index}-{awake}-{early}");
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:get"])?;
    played.calls = Some(Calls {
        early,
        ..Calls::default()
    });
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    if !awake {
        played.scoped(5, leave("notes:get"))?;
    }
    if let Some(calls) = played.calls.as_mut() {
        calls.reclaims = case.copy.iter().copied().collect();
        calls.refused = case.refused.iter().copied().collect();
        calls.stamped = case.stamped.iter().copied().collect();
        calls.same = case.same;
        calls.then = case.then;
    }
    for (at, record) in case.records.iter().enumerate() {
        let id = format!("m{}", at + 1);
        match record {
            Record::Field(value) => super::super::lacked::rich(&reader, &id, ROW, value)?,
            Record::Plain => super::super::lacked::plain(&reader, &id, ROW)?,
        }
    }
    played.scoped(7, pull())?;
    if early {
        if !awake {
            played.scoped(9, scope(&["notes:get"], &[]))?;
        }
        played.tails()?;
        played.answered()?;
    }
    played.scoped(11, pull())?;
    played.scoped(13, pull())?;
    if matches!(case.then, Then::Typed | Then::Shadowed) {
        let Some(seen) = shown(&reader)?.as_ref().map(text) else {
            return Err("no body is shown".to_owned());
        };
        super::super::lacked::rich(&reader, "m5", ROW, &format!("{seen}W"))?;
        played.scoped(23, pull())?;
        played.later()?;
        played.scoped(25, pull())?;
    }
    if let Some((value, copy)) = case.late {
        if let Some(calls) = played.calls.as_mut() {
            calls.late = copy.map(|copy| ("m9", Some(copy)));
        }
        super::super::lacked::rich(&reader, "m9", ROW, value)?;
        played.scoped(17, pull())?;
        played.scoped(19, pull())?;
        played.answered()?;
        played.scoped(21, pull())?;
    }
    if !early && !awake {
        played.scoped(15, scope(&["notes:get"], &[]))?;
    }
    played.tails()?;
    if case.then == Then::Shadowed {
        played.later()?;
        played.scoped(27, pull())?;
        played.tails()?;
    }
    reader.fields().forget();
    played.other(&format!("{}Z", case.settled))?;
    played.tails()?;
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    let shown = match image {
        Some(Value::Object(row)) => row.get("body").cloned(),
        _ => None,
    };
    let unstated = played.calls.as_ref().map_or_default(|calls| calls.unstated);
    let moved = played.calls.as_ref().and_then(|calls| calls.moved);
    let current = reader
        .fields()
        .writer()
        .map_err(|error| error.to_string())?;
    let spends = reader
        .fields()
        .spent(&("notes".to_owned(), ROW.to_owned(), "body".to_owned()))
        .map_err(|error| error.to_string())?;
    let spent = spends
        .iter()
        .filter(|(writer, _)| Some(*writer) != current)
        .count();
    Ok((
        (shown, played.rendered(), unstated, played.ended),
        moved,
        spent,
    ))
}

/// docs/spec/sync/reclaim.yaml, Rotate, Cost
pub(super) fn answered(dir: &Path, n: usize, then: Then) -> Result<(Compared, Counted), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let chained = then == Then::Chained;
    let crowded = then == Then::Crowded;
    let name = format!("answered-{n}-{chained}-{crowded}");
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:get"])?;
    played.calls = Some(Calls {
        same: true,
        then,
        ..Calls::default()
    });
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    played.scoped(5, leave("notes:get"))?;
    if let Some(calls) = played.calls.as_mut() {
        calls.reclaims = (1..=n)
            .map(|at| {
                let copy: &'static str =
                    Box::leak(format!("xa{}", "T".repeat(at)).into_boxed_str());
                (i64::try_from(at).unwrap_or(i64::MAX), Some(copy))
            })
            .collect();
    }
    let mut value = String::from("xa");
    for at in 1..=2 * n {
        value.push(if at <= n { 'b' } else { 'c' });
        super::super::lacked::rich(&reader, &format!("m{at}"), ROW, &value)?;
    }
    let operations = || reader.maintenance().counters().operations;
    let before = (
        reader.fields().replayed(),
        reader.fields().retried(),
        operations(),
        reader.fields().walked(),
    );
    played.scoped(7, pull())?;
    played.scoped(11, pull())?;
    played.scoped(13, pull())?;
    played.scoped(15, scope(&["notes:get"], &[]))?;
    played.tails()?;
    reader.fields().forget();
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    let shown = match image {
        Some(Value::Object(row)) => row.get("body").cloned(),
        _ => None,
    };
    let entries = played.entries();
    let unstated = played.calls.as_ref().map_or_default(|calls| calls.unstated);
    Ok((
        (shown, played.rendered(), unstated, played.ended),
        (
            reader.fields().replayed() - before.0,
            reader.fields().retried() - before.1,
            operations() - before.2,
            reader.fields().walked() - before.3,
            entries,
        ),
    ))
}

#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
pub(super) fn answered_gate(dir: &Path) -> Result<bool, String> {
    let (
        ((small, small_log, _, small_ended), (replayed, retried, at, _, _)),
        ((large, large_log, _, large_ended), (replayed_m, retried_m, at_m, _, _)),
    ) = (
        answered(dir, 4, Then::Nothing)?,
        answered(dir, 40, Then::Nothing)?,
    );
    println!(
        "H1 answered: {replayed} and {replayed_m} rows replayed, {retried} and {retried_m} parked rows retried, {at} and {at_m} store operations ({} and {} per moved answer) at 4 and 40 records, shown {small:?} and {large:?}, ended {small_ended:?} and {large_ended:?}",
        at / 4,
        at_m / 40
    );
    let same = small.is_some()
        && small.as_ref() == small_log.as_ref().ok()
        && large.is_some()
        && large.as_ref() == large_log.as_ref().ok();
    let linear = |at: u64, at_m: u64| at_m <= 10 * at.max(1);
    let pass = same
        && small_ended.is_none()
        && large_ended.is_none()
        && linear(replayed, replayed_m)
        && linear(retried, retried_m)
        && linear(at, at_m);
    println!(
        "{}",
        super::super::gate(
            "H1",
            "answered: a copy's rows below the rows moved past them, asleep",
            "store operations",
            (4, 40),
            (at, at_m),
            "<= 10x, rows replayed and parked rows retried <= 10x, the log rendered, no driver ended",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/sync/reclaim.yaml, Copies, Cost: each moved row's bound names the copy's row naming
/// the moved row before it, a chain as deep as the rows moved.
#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
pub(super) fn chained_gate(dir: &Path) -> Result<bool, String> {
    let (
        ((small, small_log, _, small_ended), (replayed, retried, _, _, _)),
        ((large, large_log, _, large_ended), (replayed_m, retried_m, _, _, _)),
    ) = (
        answered(dir, 4, Then::Chained)?,
        answered(dir, 40, Then::Chained)?,
    );
    println!(
        "H1 chained: {replayed} and {replayed_m} rows replayed, {retried} and {retried_m} parked rows retried at 4 and 40 records, shown {small:?} and {large:?}, ended {small_ended:?} and {large_ended:?}"
    );
    let same = small.is_some()
        && small.as_ref() == small_log.as_ref().ok()
        && large.is_some()
        && large.as_ref() == large_log.as_ref().ok();
    let linear = |at: u64, at_m: u64| at_m <= 10 * at.max(1);
    let pass = same
        && small_ended.is_none()
        && large_ended.is_none()
        && linear(replayed, replayed_m)
        && linear(retried, retried_m);
    println!(
        "{}",
        super::super::gate(
            "H1",
            "chained: a live copy's row between each two moved rows, naming the first",
            "parked rows retried",
            (4, 40),
            (retried, retried_m),
            "<= 10x, rows replayed <= 10x, the log rendered, no driver ended",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/sync/reclaim.yaml, Cost: the chain with a writer of its own beside each copy row,
/// each parked on its own counter of a writer whose rows fold one at a time.
#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
pub(super) fn parked_gate(dir: &Path) -> Result<bool, String> {
    let (
        ((small, small_log, _, small_ended), (replayed, retried, _, walked, named)),
        ((large, large_log, _, large_ended), (replayed_m, retried_m, _, walked_m, named_m)),
    ) = (
        answered(dir, 4, Then::Crowded)?,
        answered(dir, 40, Then::Crowded)?,
    );
    println!(
        "H1 parked: {replayed} and {replayed_m} rows replayed, {retried} and {retried_m} parked rows retried of {named} and {named_m} counters the log's rows name, {walked} and {walked_m} waits walked at 4 and 40 records, shown {small:?} and {large:?}, ended {small_ended:?} and {large_ended:?}"
    );
    let same = small.is_some()
        && small.as_ref() == small_log.as_ref().ok()
        && large.is_some()
        && large.as_ref() == large_log.as_ref().ok();
    let linear = |at: u64, at_m: u64| at_m <= 10 * at.max(1);
    let pass = same
        && small_ended.is_none()
        && large_ended.is_none()
        && linear(replayed, replayed_m)
        && u64::try_from(named).is_ok_and(|named| retried <= named)
        && u64::try_from(named_m).is_ok_and(|named| retried_m <= named)
        && linear(walked, walked_m);
    println!(
        "{}",
        super::super::gate(
            "H1",
            "parked: a writer of its own beside each live copy's row, parked on the chain",
            "waits walked",
            (4, 40),
            (walked, walked_m),
            "<= 10x, rows replayed <= 10x, parked rows retried <= the counters the log names, the log rendered, no driver ended",
            pass
        )
    );
    Ok(pass)
}

pub(super) fn shown(reader: &EmbeddedStore) -> Result<Option<Value>, String> {
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    Ok(match image {
        Some(Value::Object(row)) => row.get("body").cloned(),
        _ => None,
    })
}

/// docs/spec/sync/reclaim.yaml, Ahead
pub(super) fn ahead(dir: &Path, busy: bool) -> Result<Compared, String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let name = format!("copied-ahead-{busy}");
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:get"])?;
    played.calls = Some(Calls {
        early: busy,
        ..Calls::default()
    });
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    let writer = played
        .calls
        .as_ref()
        .and_then(|calls| calls.writer)
        .ok_or("no batch named a writer")?;
    if busy {
        if let Some(calls) = played.calls.as_mut() {
            calls.reclaims.insert(1, None);
        }
        super::super::lacked::rich(&reader, "m1", ROW, "xab")?;
        played.scoped(7, pull())?;
    }
    let spent = played
        .calls
        .as_ref()
        .map_or_else(Vec::new, |calls| calls.spent.clone());
    let counter = if busy { 3 } else { 2 };
    played.copied(writer, counter, ("xaT", 500 + counter * 8), &spent)?;
    played.tails()?;
    let Some(seen) = shown(&reader)?.as_ref().map(text) else {
        return Err("no body is shown".to_owned());
    };
    super::super::lacked::rich(&reader, "m2", ROW, &format!("c{seen}"))?;
    played.scoped(9, pull())?;
    played.answered()?;
    played.scoped(11, pull())?;
    played.scoped(13, pull())?;
    played.tails()?;
    let unstated = played.calls.as_ref().map_or_default(|calls| calls.unstated);
    Ok((shown(&reader)?, played.rendered(), unstated, played.ended))
}

/// docs/spec/storage/fields/cost.md, Resident
pub(super) fn stands(dir: &Path) -> Result<(usize, usize), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "stands", setup, &["notes:get"])?;
    played.calls = Some(Calls::default());
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    let reading = reader.fields().reads();
    played.scoped(5, leave("notes:get"))?;
    Ok((reading, reader.fields().reads()))
}

/// docs/spec/mutations/online.yaml, Barrier; docs/spec/sync/reclaim.yaml, Rotate
pub(super) fn retired(dir: &Path) -> Result<[usize; 6], String> {
    let setup = Setup {
        pages: 1,
        reach: Some(1),
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "retired", setup, &["notes:get"])?;
    played.calls = Some(Calls {
        reclaims: BTreeMap::from([(2, None)]),
        ..Calls::default()
    });
    written(&mut played, &reader, "m0", "xa")?;
    let before = played.settlements;
    super::super::lacked::rich(&reader, "m1", ROW, "xab")?;
    super::super::lacked::plain(&reader, "m2", ROW)?;
    played.scoped(7, pull())?;
    played.scoped(9, pull())?;
    super::super::lacked::plain(&reader, "m3", ROW)?;
    played.scoped(11, pull())?;
    played.scoped(13, pull())?;
    played.tails()?;
    let writers = played.calls.as_ref().map_or_default(|calls| {
        calls
            .replicas
            .iter()
            .map(|(writer, _)| writer)
            .collect::<BTreeSet<_>>()
            .len()
    });
    let (read, owed) = (played.rereads, played.settlements);
    played.bounded()?;
    played.tails()?;
    Ok([
        before,
        writers,
        read,
        owed,
        played.rereads - read,
        played.settlements,
    ])
}

pub(super) struct Asleep {
    pub(in super::super) left: usize,
    pub(in super::super) calls: usize,
    pub(in super::super) followed: usize,
    pub(in super::super) fresh: bool,
    pub(in super::super) moved: usize,
    pub(in super::super) shown: Option<Value>,
    pub(in super::super) log: Result<Value, String>,
    pub(in super::super) ended: Ended,
}

/// docs/spec/sync/push.yaml, Serial and Settles; docs/spec/sync/reclaim.yaml, Rotate
pub(super) fn asleep(dir: &Path) -> Result<Asleep, String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "asleep", setup, &["notes:get"])?;
    played.scoped(3, leave("notes:get"))?;
    let left = played.followed();
    played.calls = Some(Calls {
        reclaims: BTreeMap::from([(1, None)]),
        ..Calls::default()
    });
    super::super::lacked::rich(&reader, "m1", ROW, "xa")?;
    played.scoped(5, pull())?;
    super::super::lacked::rich(&reader, "m2", ROW, "xab")?;
    super::super::lacked::rich(&reader, "m3", ROW, "cxab")?;
    played.scoped(7, pull())?;
    played.scoped(9, pull())?;
    let followed = played.followed();
    let replicas = played
        .calls
        .as_ref()
        .map_or_else(Vec::new, |calls| calls.replicas.clone());
    played.scoped(11, scope(&["notes:get"], &[]))?;
    played.tails()?;
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    let shown = match image {
        Some(Value::Object(row)) => row.get("body").cloned(),
        _ => None,
    };
    let first = replicas.first().map(|(writer, _)| *writer);
    let (fresh, moved) = replicas.last().map_or((false, 0), |(writer, moved)| {
        (Some(*writer) != first, *moved)
    });
    Ok(Asleep {
        left,
        calls: replicas.len(),
        followed,
        fresh,
        moved,
        shown,
        log: played.rendered(),
        ended: played.ended,
    })
}

#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
pub(super) fn rotations_gate(dir: &Path) -> Result<bool, String> {
    let [before, writers, read, owed, later, landed] = retired(dir)?;
    let played = asleep(dir)?;
    let same = played.shown.as_ref() == played.log.as_ref().ok();
    println!(
        "H1 retired: {before} owed before, {writers} writers, {read} page reads once rotated, {owed} owed after it, {later} page reads once bounded again, {landed} owed once bounded again; asleep: {} feed reads once left, {} calls while its entry waited, {} feed reads through them, fresh writer {}, {} moved, shown {:?}, the log renders {:?}, ended {:?}",
        played.left,
        played.calls,
        played.followed,
        played.fresh,
        played.moved,
        played.shown,
        played.log,
        played.ended
    );
    let mut held = true;
    for (name, measured, expected) in [
        ("retired: answered, its rows unbrought: owed", before, 1),
        ("retired: the store rotated", writers, 2),
        ("retired: rotated: no page read again", read, 0),
        ("retired: rotated, its rows unbrought: still owed", owed, 1),
        ("retired: bounded again: no page read again", later, 0),
        ("retired: its rows brought: idle", landed, 0),
        ("asleep: left, feeds followed", played.left, 0),
        (
            "asleep: rotated under its entry, feeds followed",
            played.followed,
            0,
        ),
        ("asleep: calls past an outstanding entry", played.calls, 3),
        ("asleep: records the fresh writer carried", played.moved, 1),
        (
            "asleep: calls under the retired writer",
            usize::from(!played.fresh),
            0,
        ),
        (
            "asleep: held again, the row against the log",
            usize::from(!same),
            0,
        ),
        (
            "asleep: the driver ended",
            usize::from(played.ended.is_some()),
            0,
        ),
    ] {
        let pass = measured == expected;
        println!(
            "{}",
            super::super::gate(
                "H1",
                name,
                "counted",
                (1, 1),
                (measured, measured),
                &format!("= {expected}"),
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
pub(super) fn copied_gate(dir: &Path) -> Result<bool, String> {
    let (reading, left) = stands(dir)?;
    println!("H1 feed reads the store holds: {reading} standing, {left} once it ended");
    let mut held = (reading, left) == (1, 0);
    for busy in [false, true] {
        let name = format!(
            "copy's row ahead, {}",
            if busy { "a push out" } else { "no push out" }
        );
        let (shown, log, unstated, ended) = ahead(dir, busy)?;
        let wanted = rich("cxaT");
        let same = shown.as_ref() == Some(&wanted) && log.as_ref().ok() == Some(&wanted);
        println!(
            "H1 {name}: shown {shown:?}, the log renders {log:?}, {unstated} unstated, ended {ended:?}"
        );
        held &= same && unstated == 0 && ended.is_none();
    }
    for (index, case) in COPIES.iter().enumerate() {
        for (awake, early) in [(true, false), (false, false), (true, true), (false, true)] {
            let ((shown, log, unstated, ended), moved, spent) =
                copied(dir, (index, case), awake, early)?;
            let fresh = case.late.is_some_and(|(_, copy)| copy.is_none());
            let receipt = case.stamped.iter().max().map_or_default(|at| {
                let named = moved.unwrap_or(0);
                usize::from(named <= u64::try_from(*at).unwrap_or(0))
            });
            let name = format!(
                "copy's row {}: {}, feed {} rotation",
                case.name,
                if awake { "awake" } else { "asleep" },
                if early { "before" } else { "after" }
            );
            let wanted = rich(&format!("{}Z", case.settled));
            let same = shown.as_ref() == Some(&wanted) && log.as_ref().ok() == Some(&wanted);
            println!(
                "H1 {name}: shown {shown:?}, the log renders {log:?}, {unstated} unstated, ended {ended:?}, a moved row names its first writer through {moved:?}, {spent} spends held"
            );
            let mut lines = vec![
                ("the row against the log", usize::from(!same), 0),
                ("a moved row naming less than its receipt", receipt, 0),
                ("frontiers naming no row", unstated, 0),
                ("the driver ended", usize::from(ended.is_some()), 0),
            ];
            if fresh {
                lines.push(("spends held once the fresh writer's row passed", spent, 0));
            }
            for (what, measured, expected) in lines {
                let pass = measured == expected;
                println!(
                    "{}",
                    super::super::gate(
                        "H1",
                        &format!("{name}: {what}"),
                        "counted",
                        (1, 1),
                        (measured, measured),
                        &format!("= {expected}"),
                        pass
                    )
                );
                held &= pass;
            }
        }
    }
    Ok(held)
}

/// docs/spec/fields/feeds.yaml, Tail
pub(super) fn frontier(dir: &Path, n: u64) -> Result<u64, String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("frontier-{n}"), setup, &["notes:get"])?;
    played.calls = Some(Calls::default());
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    for counter in 1..=n {
        played.other_at("y", counter)?;
        played.tails()?;
    }
    super::super::lacked::rich(&reader, "m1", ROW, "xab")?;
    played.scoped(7, pull())?;
    played.tails()?;
    played
        .calls
        .as_ref()
        .and_then(|calls| calls.others.last().copied())
        .ok_or_else(|| "no record named the second writer".to_owned())
}

pub(super) fn frontier_gate(dir: &Path) -> Result<bool, String> {
    const N: u64 = 8;
    let (small, large) = (frontier(dir, N)?, frontier(dir, 10 * N)?);
    let pass = small == N && large == 10 * N;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "frontier: another writer's counter a record names",
            "behind that writer's last row, with none in flight",
            (N, 10 * N),
            (N - small.min(N), 10 * N - large.min(10 * N)),
            "= 0",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/fields/feeds.yaml, Walked
pub(super) fn walked(dir: &Path) -> Result<[usize; 5], String> {
    let setup = Setup {
        pages: 1,
        answers: Answers::Walked,
        pushes: Pushes::Merged,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "walked", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    let first = played.reads;
    played.tails()?;
    let stood = played.reads - first;
    let value = format!("{value}z");
    written(&mut played, &reader, "m2", &value)?;
    let landed = played.reads - first - stood;
    Ok([
        first,
        stood,
        landed,
        played.pushed,
        usize::from(read(&reader)? == "readable"),
    ])
}

pub(super) fn walked_gate(dir: &Path) -> Result<bool, String> {
    let [first, stood, landed, pushed, readable] = walked(dir)?;
    println!(
        "H1 walked: {first} reads to the first answer, {stood} once it answered more unread, {landed} once a device write landed, {pushed} writes pushed, the row readable {readable}"
    );
    let mut held = true;
    for (name, measured, expected, pass) in [
        (
            "walked: reads once the field answered more unread",
            stood,
            "<= 1",
            stood <= 1,
        ),
        (
            "walked: reads once a device write landed",
            landed,
            "<= 1",
            landed <= 1,
        ),
        (
            "walked: the row reads its value",
            readable,
            "= 1",
            readable == 1,
        ),
        (
            "walked: both device writes pushed",
            pushed,
            "= 2",
            pushed == 2,
        ),
    ] {
        println!(
            "{}",
            super::super::gate(
                "H1",
                name,
                "rows reads",
                (1, 1),
                (measured, measured),
                expected,
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/fields/feeds.yaml, Tail
pub(super) fn overlap(dir: &Path, n: usize) -> Result<(usize, usize), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("overlap-{n}"), setup, &["notes:get"])?;
    played.calls = Some(Calls::default());
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    let place = ("notes".to_owned(), ROW.to_owned(), "body".to_owned());
    let cursor = |reader: &EmbeddedStore| -> Result<i64, String> {
        Ok(reader
            .fields()
            .followed()
            .map_err(|error| error.to_string())?
            .iter()
            .find(|follow| {
                (&follow.table, &follow.row, &follow.field) == (&place.0, &place.1, &place.2)
            })
            .and_then(|follow| follow.cursor)
            .map_or_default(|cursor| cursor.ts))
    };
    let before = cursor(&reader)?;
    let mut carried = 0;
    for counter in 1..=n {
        played.other_at("y", u64::try_from(counter).unwrap_or(0))?;
        let updates: Vec<String> = played
            .feeds
            .keys()
            .map(|query| played.tail(*query, true))
            .collect();
        carried += 2 * updates
            .iter()
            .map(|update| update.matches(r#"{"row":"#).count())
            .sum::<usize>();
        played.transition(&updates);
        played.transition(&updates);
        played.drain()?;
    }
    let moved = usize::try_from(cursor(&reader)? - before).unwrap_or(0);
    Ok((carried, moved))
}

/// docs/spec/fields/feeds.yaml, Tail: another device's edits, each rerunning the page's watch,
/// whose tail reads from the cursor the watch names to the log's end.
pub(super) fn reran(dir: &Path, n: usize) -> Result<(usize, usize, usize), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("reran-{n}"), setup, &["notes:get"])?;
    played.calls = Some(Calls::default());
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    played.whole = true;
    let place = ("notes".to_owned(), ROW.to_owned(), "body".to_owned());
    let cursor = |reader: &EmbeddedStore| -> Result<i64, String> {
        Ok(reader
            .fields()
            .followed()
            .map_err(|error| error.to_string())?
            .iter()
            .find(|follow| {
                (&follow.table, &follow.row, &follow.field) == (&place.0, &place.1, &place.2)
            })
            .and_then(|follow| follow.cursor)
            .map_or_default(|cursor| cursor.ts))
    };
    let before = cursor(&reader)?;
    let reads = played.reads;
    let mut carried = 0;
    for counter in 1..=n {
        played.other_at("y", u64::try_from(counter).unwrap_or(0))?;
        let updates: Vec<String> = played
            .feeds
            .keys()
            .map(|query| played.tail(*query, true))
            .collect();
        carried += updates
            .iter()
            .map(|update| update.matches(r#"{"row":"#).count())
            .sum::<usize>();
        played.transition(&updates);
        played.drain()?;
    }
    let moved = usize::try_from(cursor(&reader)? - before).unwrap_or(0);
    Ok((carried, moved, played.reads - reads))
}

/// docs/spec/fields/feeds.yaml, Tail: edits whose rerun answer moves the row and its tail; the
/// reads subscribed after, and how many named the cursor of the read before them.
pub(super) fn subscribed(dir: &Path, n: usize) -> Result<(usize, usize, usize), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) =
        Played::open(dir, &format!("subscribed-{n}"), setup, &["notes:get"])?;
    played.calls = Some(Calls::default());
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    let (watches, asked) = (played.watches, played.follows.len());
    let mut answered = 0;
    for counter in 1..=n {
        answered += played.moving("y", u64::try_from(counter).unwrap_or(0))?;
        played.drain()?;
    }
    let repeated = played.follows[asked.saturating_sub(1)..]
        .windows(2)
        .filter(|pair| pair[0] == pair[1])
        .count();
    Ok((played.watches - watches, answered, repeated))
}

/// docs/spec/sync/pages.yaml, Untaken: an answer moving the row and its tail read before a delete
/// settled since, its entry left before the page is read again and entered once more: the rows
/// reads after it, whether its page is watched, and whether a result is still held as unwritten.
pub(super) fn untaken(dir: &Path) -> Result<(usize, bool, bool), String> {
    let setup = Setup {
        pages: 1,
        count: 2,
        pushes: Pushes::Merged,
        hosted: true,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "untaken", setup, &["notes:get"])?;
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    super::super::lacked::plain(&reader, "m1", ROW)?;
    played.deleting.clone_from(&played.hosted);
    played.call(
        11,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    played.transition(&[]);
    played.drain()?;
    played.moving("z", 1)?;
    played.hosted = None;
    let watches = played.watches;
    played.call(20, leave("notes:get"));
    played.drain()?;
    played.scoped(22, scope(&["notes:get"], &[]))?;
    let stall = played.driver.stall();
    Ok((
        played.watches - watches,
        stall.contains(" watched=true") && !stall.contains("unwatched=true"),
        stall.contains("fresh=true"),
    ))
}

pub(super) fn subscribed_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 8;
    let (small, large) = (subscribed(dir, N)?, subscribed(dir, 10 * N)?);
    let (entered, watched, unwritten) = untaken(dir)?;
    println!(
        "H1 subscribed: {} answers, {} rows reads subscribed, {} naming the cursor before them; {} answers, {}, {}; an untaken answer left and entered again: {entered} rows reads, watched {watched}, a result held unwritten {unwritten}",
        small.1, small.0, small.2, large.1, large.0, large.2
    );
    let pass = small.0 == small.1
        && large.0 == large.1
        && small.2 == 0
        && large.2 == 0
        && watched
        && !unwritten;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "subscribed: rows reads an answer moving its row and tail",
            "rows reads",
            (
                u64::try_from(small.1).unwrap_or(0),
                u64::try_from(large.1).unwrap_or(0)
            ),
            (small.0, large.0),
            "= 1 an answer, none naming the cursor it replaces; an untaken page entered again watched",
            pass
        )
    );
    Ok(pass)
}

pub(super) fn reran_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 8;
    let (small, large) = (reran(dir, N)?, reran(dir, 10 * N)?);
    println!(
        "H1 reran: {N} edits, {} rows carried, {} filed, {} watches; {} edits, {} rows carried, {} filed, {} watches",
        small.0,
        small.1,
        small.2,
        10 * N,
        large.0,
        large.1,
        large.2
    );
    let carried = small.1 == N && large.1 == 10 * N && small.0 * large.1 == large.0 * small.1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "reran: rows a rerun's tail carried a row filed",
            "rows carried over rows filed",
            (
                u64::try_from(N).unwrap_or(0),
                u64::try_from(10 * N).unwrap_or(0)
            ),
            (small.0 / small.1.max(1), large.0 / large.1.max(1)),
            "equal at n and 10n, every row filed",
            carried
        )
    );
    let churn = small.2 <= N && large.2 <= 10 * N;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "reran: watches an edit",
            "rows reads",
            (
                u64::try_from(N).unwrap_or(0),
                u64::try_from(10 * N).unwrap_or(0)
            ),
            (small.2, large.2),
            "<= 1 an edit",
            churn
        )
    );
    Ok(carried && churn)
}

pub(super) fn overlap_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 8;
    let (small, large) = (overlap(dir, N)?, overlap(dir, 10 * N)?);
    println!(
        "H1 overlap: {N} rows, {} carried, {} filed; {} rows, {} carried, {} filed",
        small.0,
        small.1,
        10 * N,
        large.0,
        large.1
    );
    let pass = small.1 == N && large.1 == 10 * N && small.0 * large.1 == large.0 * small.1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "overlap: rows the tails carried a row filed",
            "rows carried over rows filed, each answer given twice",
            (
                u64::try_from(N).unwrap_or(0),
                u64::try_from(10 * N).unwrap_or(0)
            ),
            (small.0 / small.1.max(1), large.0 / large.1.max(1)),
            "equal at n and 10n, every row filed",
            pass
        )
    );
    Ok(pass)
}
