//! Paged answers, their reloads and rereads.

use super::super::device::{Driven, request};
use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use value::Value;

use super::{Deployment, Items, Listed, PAGE, READ, RUN, hidden, listing, object, shown, through};

pub(super) fn answered(driven: &Driven, watch: u32) -> Option<Value> {
    driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
}

pub(super) fn listed(driven: &Driven, pages: u32) -> Result<Vec<f64>, String> {
    let mut listed = Vec::new();
    for page in 1..=pages {
        let answer =
            answered(driven, page).ok_or_else(|| format!("page {page} answers nothing"))?;
        listed.extend(rows(&answer).map_err(|error| format!("page {page}: {error}"))?);
    }
    Ok(listed)
}

pub(super) fn repaged(
    driven: &mut Driven,
    deployment: &mut Deployment,
    pages: u32,
) -> Result<(Vec<f64>, u64), String> {
    let mut cursor = Value::Null;
    for page in 1..=pages {
        let held = answered(driven, page);
        driven.drive(vec![CoreInput::Watch {
            watch: page,
            provider: 0,
            request: request(
                CallKind::Query,
                deployment.items.query(),
                &shown_args(cursor),
            ),
            hosted: true,
        }])?;
        deployment.answer(driven)?;
        let next = answered(driven, page).or(held);
        cursor = match next.as_ref().map(continued).transpose()?.flatten() {
            Some(next) => next,
            None => break,
        };
    }
    answering(driven, pages)
}

pub(super) fn answering(driven: &Driven, pages: u32) -> Result<(Vec<f64>, u64), String> {
    ordered(driven, pages, false)
}

pub(super) fn ordered(
    driven: &Driven,
    pages: u32,
    reversed: bool,
) -> Result<(Vec<f64>, u64), String> {
    sequenced(driven, &(1..=pages).collect::<Vec<_>>(), reversed)
}

pub(super) fn sequenced(
    driven: &Driven,
    pages: &[u32],
    reversed: bool,
) -> Result<(Vec<f64>, u64), String> {
    let (mut listed, mut refused) = (Vec::new(), 0);
    for &page in pages {
        match answered(driven, page) {
            Some(answer) => {
                let mut rows = rows(&answer).map_err(|error| format!("page {page}: {error}"))?;
                if reversed {
                    rows.reverse();
                }
                listed.extend(rows);
            }
            None => refused += 1,
        }
    }
    Ok((listed, refused))
}

pub(super) fn checked(listed: &[f64], shown: &[f64]) -> (u64, u64, u64) {
    let twice = listed
        .iter()
        .enumerate()
        .filter(|(at, n)| listed[..*at].contains(n))
        .count();
    let missed = shown.iter().filter(|n| !listed.contains(n)).count();
    let back = listed.windows(2).filter(|pair| pair[1] < pair[0]).count();
    let count = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
    (count(twice), count(missed), count(back))
}

pub(super) struct Paged {
    pub(in super::super) early: u64,
    pub(in super::super) venues: [(u64, u64, u64); 3],
    pub(in super::super) behind: u32,
    pub(in super::super) unstood: u32,
}

pub(super) fn watched(
    driven: &mut Driven,
    deployment: &mut Deployment,
    page: u32,
    cursor: Value,
) -> Result<Value, String> {
    asked(driven, deployment, page, vec![("cursor", cursor)])
}

pub(super) fn paginated(options: Vec<(&str, Value)>) -> Value {
    let mut paged = vec![
        ("numItems", Value::Float64(f64::from(PAGE))),
        ("maximumRowsRead", Value::Float64(f64::from(READ))),
    ];
    paged.extend(options);
    object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("paginationOpts", object(paged)),
    ])
}

pub(super) fn shown_args(cursor: Value) -> Value {
    paginated(vec![("cursor", cursor)])
}

pub(super) fn asked(
    driven: &mut Driven,
    deployment: &mut Deployment,
    page: u32,
    options: Vec<(&str, Value)>,
) -> Result<Value, String> {
    driven.drive(vec![CoreInput::Watch {
        watch: page,
        provider: 0,
        request: request(
            CallKind::Query,
            deployment.items.query(),
            &paginated(options),
        ),
        hosted: true,
    }])?;
    deployment.answer(driven)?;
    answered(driven, page).ok_or_else(|| format!("page {page} answered nothing"))
}

pub(super) fn continued(answer: &Value) -> Result<Option<Value>, String> {
    if answer.get("isDone") == Some(&Value::Boolean(true)) {
        return Ok(None);
    }
    answer
        .get("continueCursor")
        .cloned()
        .map(Some)
        .ok_or_else(|| "a page has no continueCursor".to_owned())
}

pub(super) fn started(driven: &mut Driven, root: &str, online: bool) -> Result<(), String> {
    if let Some(failure) = driven.install(root.to_owned(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let call = driven.next_call();
    let start = CoreInput::Start {
        call,
        options: super::super::device::remote_options(root)?,
    };
    let jobs = CoreInput::Jobs { local: true };
    driven.drive(if online {
        vec![jobs, start]
    } else {
        vec![CoreInput::Network { online: false }, jobs, start]
    })
}

pub(super) fn opened(
    pack: &str,
    dir: &Path,
    count: u32,
) -> Result<(Driven, Deployment, String), String> {
    identified(pack, dir, count, false)
}

/// [`opened`], its deployment answering the device's pushes when `identified`.
pub(super) fn identified(
    pack: &str,
    dir: &Path,
    count: u32,
    identified: bool,
) -> Result<(Driven, Deployment, String), String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Deployment {
        count,
        socket: 0,
        version: 0,
        seen: 0,
        served: super::super::driver::Served::default(),
        behind: 0,
        unstood: 0,
        unstood_ends: false,
        ends: 0,
        withheld: Vec::new(),
        identified,
        items: Items::Plain,
        query_set: 0,
        inserts: VecDeque::new(),
        patches: VecDeque::new(),
        windows: Vec::new(),
        opens: Vec::new(),
        moved: BTreeMap::new(),
        split: None,
        asked: Vec::new(),
        deleted: BTreeSet::new(),
        edited: BTreeMap::new(),
        mints: BTreeMap::new(),
    };
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    Ok((driven, deployment, root))
}

/// docs/spec/queries/pagination.yaml, Complete: pages opened offline past the ones held online.
pub(super) fn unheld(
    pack: &str,
    dir: &Path,
    count: u32,
    held: u32,
) -> Result<((u64, u64, u64), u64), String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    let mut cursor = Value::Null;
    for page in 1..=held {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before going offline")?;
    }
    let stored = listed(&driven, held)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let mut pages = held;
    while pages <= held + count {
        pages += 1;
        let answer = watched(&mut driven, &mut deployment, pages, cursor)?;
        let Some(next) = continued(&answer)? else {
            break;
        };
        cursor = next;
    }
    Ok((
        checked(&listed(&driven, pages)?, &stored),
        u64::from(pages - held - 1),
    ))
}

/// docs/spec/queries/pagination.yaml, Complete: pages reopened offline, then a row deleted; and
/// the pages among them that answered done offline, none of whose copies is done (Short).
pub(super) fn reloaded(
    pack: &str,
    dir: &Path,
    count: u32,
) -> Result<((u64, u64, u64), u64), String> {
    const HELD: u32 = 3;
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    let mut cursor = Value::Null;
    for page in 1..=HELD {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before the reload")?;
    }
    let mut held = listed(&driven, HELD)?;
    let step = driven.step;
    driven
        .core
        .close(super::super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    let host = driven.ended();
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(host, &db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let mut cursor = Value::Null;
    let mut second = None;
    let mut done = 0;
    for page in 1..=HELD {
        let answer = watched(&mut driven, &mut deployment, page, cursor.clone())?;
        if page == 2 {
            second = answer
                .get("page")
                .and_then(Value::as_array)
                .and_then(|rows| rows.first())
                .and_then(|row| row.get("n"))
                .and_then(|n| match n {
                    Value::Float64(n) => Some(*n),
                    _ => None,
                });
        }
        match continued(&answer)? {
            Some(next) => cursor = next,
            None => done += 1,
        }
    }
    let dropped = second.ok_or("the reloaded second page lists no row")?;
    driven.call(
        CallKind::Mutation,
        "watch:drop",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(dropped)),
        ]),
    )?;
    held.retain(|n| n.to_bits() != dropped.to_bits());
    Ok((checked(&listed(&driven, HELD)?, &held), done))
}

/// docs/spec/queries/pagination.yaml, Refused: pages opened offline past the ones held online, the
/// first ending on a row this device inserted, then online, where the deployment refuses it.
pub(super) fn refused(
    pack: &str,
    dir: &Path,
    count: u32,
    held: u32,
    withheld: bool,
) -> Result<Refused, String> {
    let (mut driven, mut deployment, _) = identified(pack, dir, count, true)?;
    deployment.ends = usize::from(withheld);
    let mut cursor = Value::Null;
    for page in 1..=held {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before going offline")?;
    }
    let from = listed(&driven, held)?.last().copied().unwrap_or_default();
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(f64::from(PAGE + 1))),
            ("bytes", Value::Float64(8.0)),
            ("from", Value::Float64(from + 0.5)),
        ]),
    )?;
    let mut pages = held;
    loop {
        pages += 1;
        let answer = watched(&mut driven, &mut deployment, pages, cursor)?;
        let Some(next) = continued(&answer)? else {
            break;
        };
        cursor = next;
        if pages > count {
            return Err("the offline list never ended".to_owned());
        }
    }
    driven.drive(vec![CoreInput::Network { online: true }])?;
    deployment.answer(&mut driven)?;
    while let Some(next) = answered(&driven, pages)
        .as_ref()
        .map(continued)
        .transpose()?
        .flatten()
    {
        pages += 1;
        driven.drive(vec![CoreInput::Watch {
            watch: pages,
            provider: 0,
            request: request(CallKind::Query, deployment.items.query(), &shown_args(next)),
            hosted: true,
        }])?;
        deployment.answer(&mut driven)?;
        if pages > 2 * count {
            return Err("the online list never ended".to_owned());
        }
    }
    let (listed, loading) = answering(&driven, pages)?;
    let shown = shown(count);
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, &shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

pub(super) struct Refused {
    pub(in super::super) listed: Listed,
    pub(in super::super) loading: u64,
    pub(in super::super) foreign: u64,
}

pub(super) fn rows(answer: &Value) -> Result<Vec<f64>, String> {
    answer
        .get("page")
        .and_then(Value::as_array)
        .ok_or("a page answers no page")?
        .iter()
        .map(|row| match row.get("n") {
            Some(Value::Float64(n)) => Ok(*n),
            _ => Err("a page lists a row with no `n`".to_owned()),
        })
        .collect()
}

/// docs/spec/queries/pagination.yaml, Taken: a page reloaded offline with no copy of its own
/// answers the longer copy a split's first half left from its start.
pub(super) fn taken(pack: &str, dir: &Path, count: u32) -> Result<(u64, u64, u64), String> {
    const SPANNED: u32 = 3;
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    deployment.unstood_ends = true;
    let mut cursor = Value::Null;
    for page in 1..=SPANNED {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before the split")?;
    }
    let half = asked(
        &mut driven,
        &mut deployment,
        SPANNED + 1,
        vec![("cursor", Value::Null), ("endCursor", cursor)],
    )?;
    let held = rows(&half)?;
    driven.drive(
        (1..=SPANNED)
            .map(|watch| CoreInput::Unwatch { watch })
            .collect(),
    )?;
    deployment.answer(&mut driven)?;
    let step = driven.step;
    driven
        .core
        .close(super::super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    let host = driven.ended();
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(host, &db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let mut cursor = Value::Null;
    let mut pages = 0;
    loop {
        pages += 1;
        let options = vec![("cursor", cursor), ("id", Value::Float64(2.0))];
        let answer = asked(&mut driven, &mut deployment, pages, options)?;
        let Some(next) = continued(&answer)? else {
            break;
        };
        cursor = next;
        if pages > count {
            return Err("the reloaded list never ended".to_owned());
        }
    }
    Ok(checked(&listed(&driven, pages)?, &held))
}

pub(super) struct Reread {
    pub(in super::super) pages: u64,
    pub(in super::super) rows: u64,
    pub(in super::super) changed: u64,
    pub(in super::super) loading: u64,
    pub(in super::super) traced: u64,
    pub(in super::super) operations: u64,
    pub(in super::super) listed: Listed,
}

/// The page `watch` last published, or `None` while its last publication is not a value.
pub(super) fn published(driven: &Driven, watch: u32) -> Option<Vec<Value>> {
    let publication = driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))?;
    match &publication.answer {
        Some(CoreAnswer::Returned { value }) => Value::decode(value)
            .ok()?
            .get("page")
            .and_then(Value::as_array)
            .map(<[Value]>::to_vec),
        _ => None,
    }
}

pub(super) fn insert(
    driven: &mut Driven,
    deployment: &mut Deployment,
    at: u32,
) -> Result<(), String> {
    deployment.inserts.push_back(at);
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(0.0)),
            ("from", Value::Float64(f64::from(at))),
        ]),
    )?;
    deployment.answer(driven)?;
    if !deployment.inserts.is_empty() || deployment.mints.is_empty() {
        return Err("the device's insert never settled".to_owned());
    }
    Ok(())
}

pub(super) fn halve(
    driven: &mut Driven,
    deployment: &mut Deployment,
    asks: &mut Vec<(u32, Vec<(&str, Value)>)>,
    pages: u32,
) -> Result<(), String> {
    let at = (1..=pages)
        .find(|page| {
            answered(driven, *page)
                .and_then(|answer| answer.get("splitCursor").cloned())
                .is_some_and(|half| matches!(half, Value::String(_)))
        })
        .ok_or("the deployment split no page")?;
    let split = answered(driven, at).ok_or("the split page answered nothing")?;
    let half = split
        .get("splitCursor")
        .cloned()
        .ok_or("the split page has no half")?;
    let end = continued(&split)?.ok_or("the split page is done")?;
    let place = usize::try_from(at - 1).unwrap_or(usize::MAX);
    let start = asks
        .get(place)
        .and_then(|(_, options)| options.first())
        .map(|(_, cursor)| cursor.clone())
        .ok_or("the split page was never asked")?;
    let halves = [
        (
            pages + 1,
            vec![("cursor", start), ("endCursor", half.clone())],
        ),
        (pages + 2, vec![("cursor", half), ("endCursor", end)]),
    ];
    for (watch, options) in &halves {
        asked(driven, deployment, *watch, options.clone())?;
    }
    driven.drive(vec![CoreInput::Unwatch { watch: at }])?;
    deployment.answer(driven)?;
    asks.splice(place..=place, halves);
    Ok(())
}

/// docs/spec/queries/watches.yaml, Online: a list held over several pages, one of them split, a
/// row this device inserted and the deployment answered, and a row the deployment deleted, read
/// again after the store reopens offline, each page answered by the copy it retained.
pub(super) fn reread(pack: &str, dir: &Path, count: u32) -> Result<Reread, String> {
    let (mut driven, mut deployment, root) = identified(pack, dir, count, true)?;
    deployment.split = deployment.halving();
    let ends = deployment.ends();
    let mut open =
        (0..count).filter(|at| !hidden(*at) && !ends.contains(at) && Some(*at) != deployment.split);
    let (Some(own), Some(gone)) = (open.next(), open.nth(3)) else {
        return Err("too few rows to insert one and delete another".to_owned());
    };
    insert(&mut driven, &mut deployment, own)?;
    let pages = through(&mut driven, &mut deployment, count)?;
    let mut asks: Vec<(u32, Vec<(&str, Value)>)> = Vec::new();
    let mut cursor = Value::Null;
    for page in 1..=pages {
        asks.push((page, vec![("cursor", cursor.clone())]));
        let answer = answered(&driven, page).ok_or("a page answered nothing")?;
        if let Some(next) = continued(&answer)? {
            cursor = next;
        }
    }
    halve(&mut driven, &mut deployment, &mut asks, pages)?;
    let updates = deployment.delete(&[gone])?;
    deployment.transition(&mut driven, &updates)?;
    let mut held = Vec::new();
    for (watch, _) in &asks {
        held.push(published(&driven, *watch).ok_or("a held page answers nothing")?);
    }
    let step = driven.step;
    driven
        .core
        .close(super::super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    let host = driven.ended();
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(host, &db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    driven.heard = Some(Vec::new());
    let before = driven.core.store_operations();
    let inputs = asks
        .iter()
        .map(|(watch, options)| CoreInput::Watch {
            watch: *watch,
            provider: 0,
            request: request(
                CallKind::Query,
                deployment.items.query(),
                &paginated(options.clone()),
            ),
            hosted: true,
        })
        .collect();
    driven.drive(inputs)?;
    let operations = driven.core.store_operations() - before;
    let (mut changed, mut loading, mut listed) = (0, 0, Vec::new());
    for ((watch, _), held) in asks.iter().zip(&held) {
        let Some(page) = published(&driven, *watch) else {
            loading += 1;
            continue;
        };
        changed += held
            .iter()
            .zip(&page)
            .filter(|(held, page)| held != page)
            .count()
            + held.len().abs_diff(page.len());
        listed.extend(page.iter().filter_map(|row| match row.get("n") {
            Some(Value::Float64(n)) => Some(*n),
            _ => None,
        }));
    }
    let traced = driven
        .heard
        .iter()
        .flatten()
        .filter(|effect| matches!(effect, CoreEffect::Trace { .. }))
        .count();
    let mut expected = shown(count);
    expected.retain(|n| n.to_bits() != f64::from(gone).to_bits());
    let count = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
    Ok(Reread {
        pages: count(asks.len()),
        rows: count(held.iter().map(Vec::len).sum()),
        changed: count(changed),
        loading,
        traced: count(traced),
        operations,
        listed: checked(&listed, &expected),
    })
}

/// docs/spec/queries/watches.yaml, Online
pub(super) fn rereads(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        reread(pack, &dir.join("reread-n"), n)?,
        reread(pack, &dir.join("reread-10n"), 10 * n)?,
    );
    let each = |reread: &Reread| reread.operations / reread.pages.max(1);
    println!(
        "stand {n} and {} rows: {} and {} pages holding {} and {} rows reopened offline, read back in {} and {} store operations ({} and {} a page)",
        10 * n,
        few.pages,
        many.pages,
        few.rows,
        many.rows,
        few.operations,
        many.operations,
        each(&few),
        each(&many)
    );
    let item = "Online";
    let venue = "pages reopened offline over a split, an own insert and a deleted row";
    let mut pass = listing(item, venue, n, few.listed, many.listed);
    for (name, unit, small, large) in [
        (
            "rows answered other than held",
            "rows",
            few.changed,
            many.changed,
        ),
        (
            "held pages answering nothing",
            "pages",
            few.loading,
            many.loading,
        ),
        ("store refusals traced", "traces", few.traced, many.traced),
    ] {
        pass &= super::super::none(
            item,
            &format!("{name}, {venue}"),
            unit,
            u64::from(n),
            small,
            large,
        );
    }
    pass &= super::super::flat(
        item,
        &format!("store operations a page, {venue}"),
        "operations",
        u64::from(n),
        each(&few),
        each(&many),
    );
    Ok(pass)
}
