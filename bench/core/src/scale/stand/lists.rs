//! Loads, edits, withheld ends, seams and shared lists.

use super::super::device::{Driven, request};
use binding::{CallKind, CoreEffect, CoreInput};
use kernel::Queued;
use std::path::Path;
use value::Value;

use super::{
    Deployment, Items, PAGE, Paged, READ, RUN, Refused, Withheld, answered, answering, asked,
    checked, continued, hidden, identified, listed, object, opened, ordered, repaged, rows,
    sequenced, shown_args, started, watched,
};

pub(super) fn through(
    driven: &mut Driven,
    deployment: &mut Deployment,
    count: u32,
) -> Result<u32, String> {
    let mut cursor = Value::Null;
    let mut pages = 0;
    loop {
        pages += 1;
        let answer = watched(driven, deployment, pages, cursor)?;
        let Some(next) = continued(&answer)? else {
            return Ok(pages);
        };
        cursor = next;
        if pages > count {
            return Err("the list never ended".to_owned());
        }
    }
}

pub(super) struct Loads {
    pub(in super::super) most: u64,
    pub(in super::super) runs: u64,
    pub(in super::super) pages: u64,
    pub(in super::super) bounded: u64,
    pub(in super::super) causes: [u64; 4],
    pub(in super::super) edit: u64,
    pub(in super::super) stale: u64,
    pub(in super::super) showing: u64,
    pub(in super::super) answered: u64,
    pub(in super::super) between: u64,
    pub(in super::super) refusing: u64,
    pub(in super::super) published: u64,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Push {
    Answered,
    Refused,
    Offline,
}

/// The visible row a device edits once the list is loaded.
#[derive(Clone, Copy)]
pub(super) enum Edit {
    First,
    Middle,
    Last,
}

impl Edit {
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Middle => "middle",
            Self::Last => "last",
        }
    }

    pub(super) const fn answered(self) -> (Self, Push) {
        (self, Push::Answered)
    }

    pub(super) fn row(self, count: u32) -> u32 {
        let visible = |at: &u32| !hidden(*at);
        match self {
            Self::First => (0..count).find(visible),
            Self::Middle => (count / 2..count).find(visible),
            Self::Last => (0..count).rev().find(visible),
        }
        .unwrap_or(0)
    }
}

/// `loads` at `n` and at `10 * n` rows, their stores `label` with `-n` and `-10n` in `dir`.
pub(super) fn pair(
    (pack, dir, label): (&str, &Path, &str),
    n: u32,
    at: (Edit, Push),
    ends: usize,
) -> Result<(Loads, Loads), String> {
    Ok((
        loads(pack, &dir.join(format!("{label}-n")), n, at, ends)?,
        loads(pack, &dir.join(format!("{label}-10n")), 10 * n, at, ends)?,
    ))
}

/// docs/spec/sync/pages.yaml, Stand: the runs each `loadMore` of a list ending on `ends` withheld
/// rows takes, those a next page's end owed the page before it, and what shows a device edit.
pub(super) fn loads(
    pack: &str,
    dir: &Path,
    count: u32,
    (edit, push): (Edit, Push),
    ends: usize,
) -> Result<Loads, String> {
    let (mut driven, mut deployment, _) = identified(pack, dir, count, ends > 0)?;
    deployment.ends = ends;
    let first = watched(&mut driven, &mut deployment, 1, Value::Null)?;
    let mut cursor = continued(&first)?.ok_or("the list ended on its first page")?;
    let (mut most, mut runs, mut pages, mut causes) = (0, 0, 1, [0; 4]);
    loop {
        pages += 1;
        let before = driven.core.watch_runs();
        let from = driven.core.watch_causes().len();
        let answer = watched(&mut driven, &mut deployment, pages, cursor)?;
        let ran = driven.core.watch_runs() - before;
        most = most.max(ran);
        runs += ran;
        for (watch, cause) in &driven.core.watch_causes()[from..] {
            let at = match (*watch == pages, *watch + 1 == pages, cause) {
                (true, _, Queued::Opened) => 0,
                (true, _, Queued::Owed | Queued::Landed) => 1,
                (false, true, _) => 2,
                _ => 3,
            };
            causes[at] += 1;
        }
        let Some(next) = continued(&answer)? else {
            let before = driven.core.watch_runs();
            let since = driven.published.as_ref().map_or_default(Vec::len);
            driven.call(
                CallKind::Mutation,
                "watch:bump",
                &object(vec![
                    ("run", Value::String(RUN.to_owned())),
                    ("n", Value::Float64(f64::from(edit.row(count)))),
                    ("body", Value::String("bumped".to_owned())),
                ]),
            )?;
            let row = edit.row(count);
            let showing = (1..=pages)
                .filter(|page| shows(&driven, *page, row).is_some())
                .count();
            let shown: Vec<u32> = (1..=pages)
                .filter(|page| shows(&driven, *page, row).is_some())
                .collect();
            let stale = shown
                .iter()
                .filter(|page| shows(&driven, **page, row).is_some_and(|shown| shown != "bumped"))
                .count();
            let published = driven
                .published
                .iter()
                .flatten()
                .skip(since)
                .filter(|publication| {
                    publication
                        .subscribers
                        .iter()
                        .any(|watch| shown.contains(watch))
                })
                .count();
            let edit_runs = driven.core.watch_runs() - before;
            let (between, refusing, forever) = pushed(
                &mut driven,
                &mut deployment,
                (&shown, row),
                (push, ends > 0),
            )?;
            return Ok(Loads {
                answered: u64::try_from(forever).unwrap_or(u64::MAX),
                between: u64::try_from(between).unwrap_or(u64::MAX),
                refusing: u64::try_from(refusing).unwrap_or(u64::MAX),
                published: u64::try_from(published).unwrap_or(u64::MAX),
                stale: u64::try_from(stale).unwrap_or(u64::MAX),
                showing: u64::try_from(showing).unwrap_or(u64::MAX),
                most,
                runs,
                pages: u64::from(pages - 1),
                bounded: driven.core.watch_bounded(),
                causes,
                edit: edit_runs,
            });
        };
        cursor = next;
        if pages > count {
            return Err("the list never ended".to_owned());
        }
    }
}

/// What shows a device edit of `row` while its push is `push`: the pages still on its old content
/// between the push answer and the copy, those refused offline, and those that never lift.
pub(super) fn pushed(
    driven: &mut Driven,
    deployment: &mut Deployment,
    (shown, row): (&[u32], u32),
    (push, held): (Push, bool),
) -> Result<(usize, usize, usize), String> {
    let (mut between, mut refusing, mut forever) = (0, 0, 0);
    if !held {
        return Ok((between, refusing, forever));
    }
    let left = |driven: &Driven, body: &str| {
        shown
            .iter()
            .filter(|page| shows(driven, **page, row).as_deref() != Some(body))
            .count()
    };
    match push {
        Push::Answered | Push::Offline => {
            if push == Push::Offline {
                driven.drive(vec![CoreInput::Network { online: false }])?;
                driven.wire.clear();
                refusing = shown
                    .iter()
                    .filter(|page| shows(driven, **page, row).is_none())
                    .count();
                driven.drive(vec![CoreInput::Network { online: true }])?;
            }
            deployment.patches.push_back((row, "bumped".to_owned()));
            deployment.answer(driven)?;
            if !deployment.patches.is_empty() {
                return Err("the device sent no push of its edit".to_owned());
            }
            between = left(driven, "bumped");
            let updates = deployment.edit(row, "bumped");
            deployment.transition(driven, &updates)?;
            forever = left(driven, "bumped");
        }
        Push::Refused => {
            deployment.answer(driven)?;
            let updates = deployment.edit(row, "other");
            deployment.transition(driven, &updates)?;
            forever = left(driven, "other");
        }
    }
    Ok((between, refusing, forever))
}

pub(super) fn shows(driven: &Driven, watch: u32, at: u32) -> Option<String> {
    let answer = answered(driven, watch)?;
    let id = Value::String(Deployment::id(at));
    answer
        .get("page")
        .unwrap_or(&answer)
        .as_array()?
        .iter()
        .find(|row| row.get("_id") == Some(&id))?
        .get("body")?
        .as_str()
        .map(str::to_owned)
}

/// docs/spec/queries/watches.yaml, Paged: the watches showing other content of a row than the
/// store holds once another device changed only its content.
pub(super) fn edited(pack: &str, dir: &Path, count: u32, merged: bool) -> Result<u64, String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    let pages = through(&mut driven, &mut deployment, count)?;
    let ends = deployment.ends();
    let at = *ends.get(ends.len() / 2).ok_or("the list has one page")?;
    let detail = pages + 1;
    let args = object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("lo", Value::Float64(f64::from(at))),
        ("hi", Value::Float64(f64::from(at + 1))),
    ]);
    deployment.edited.insert(at, "edited".to_owned());
    driven.drive(vec![CoreInput::Watch {
        watch: detail,
        provider: 0,
        request: request(CallKind::Query, "watch:window", &args),
        hosted: true,
    }])?;
    let body = if merged {
        let mut frames = Vec::new();
        for effect in std::mem::take(&mut driven.wire) {
            match effect {
                CoreEffect::Send { message, .. } => {
                    if let Some(text) = deployment.reply(&message)? {
                        frames.push(CoreInput::Frame {
                            socket: deployment.socket,
                            text: text.into(),
                        });
                    }
                }
                other => driven.wire.push(other),
            }
        }
        let updates = deployment.edit(at, "edited again");
        frames.push(deployment.framed(&updates));
        driven.drive(frames)?;
        deployment.answer(&mut driven)?;
        "edited again"
    } else {
        deployment.answer(&mut driven)?;
        let updates = deployment.edit(at, "edited");
        deployment.transition(&mut driven, &updates)?;
        "edited"
    };
    let listed = (1..=pages).filter(|page| shows(&driven, *page, at).is_some());
    if listed.count() == 0 {
        return Err("no page shows the edited row".to_owned());
    }
    let stale = (1..=pages)
        .filter(|page| shows(&driven, *page, at).is_some_and(|shown| shown != body))
        .count()
        + usize::from(shows(&driven, detail, at).as_deref() != Some(body));
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let stored = driven
        .call(CallKind::Query, "watch:window", &args)?
        .and_then(|rows| {
            rows.as_array()?
                .first()?
                .get("body")?
                .as_str()
                .map(str::to_owned)
        });
    if stored.as_deref() != Some(body) {
        return Err(format!("the store holds {stored:?} of the edited row"));
    }
    Ok(u64::try_from(stale).unwrap_or(u64::MAX))
}

/// docs/spec/queries/pagination.yaml, Position: the deployment deletes every row of the second
/// page while the pages past it are held, online, or while the device is closed, which reopens
/// offline over its copies and then connects.
pub(super) fn emptied(pack: &str, dir: &Path, count: u32, reload: bool) -> Result<Refused, String> {
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    let pages = through(&mut driven, &mut deployment, count)?;
    let gone: Vec<f64> = deployment.second().into_iter().map(f64::from).collect();
    let mut shown = shown(count);
    shown.retain(|n| !gone.contains(n));
    let rows: Vec<u32> = deployment.second();
    if !reload {
        let updates = deployment.delete(&rows)?;
        deployment.transition(&mut driven, &updates)?;
        return deleted(&driven, pages, &shown);
    }
    let step = driven.step;
    driven
        .core
        .close(super::super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    let host = driven.ended();
    deployment.delete(&rows)?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(host, &db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let mut cursor = Value::Null;
    for page in 1..=pages {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        match continued(&answer)? {
            Some(next) => cursor = next,
            None => break,
        }
    }
    driven.drive(vec![CoreInput::Network { online: true }])?;
    deployment.answer(&mut driven)?;
    deleted(&driven, pages, &shown)
}

pub(super) fn deleted(driven: &Driven, pages: u32, shown: &[f64]) -> Result<Refused, String> {
    let (listed, loading) = answering(driven, pages)?;
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

pub(super) fn shown(count: u32) -> Vec<f64> {
    (0..count)
        .filter(|at| !hidden(*at))
        .map(f64::from)
        .collect()
}

/// docs/spec/queries/watches.yaml, Unreturned
pub(super) fn withheld(pack: &str, dir: &Path, count: u32) -> Result<Withheld, String> {
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    deployment.ends = 1;
    let pages = through(&mut driven, &mut deployment, count)?;
    let shown = shown(count);
    let online = checked(&listed(&driven, pages)?, &shown);
    let mut cursors = vec![Value::Null];
    for page in 1..pages {
        let answer = answered(&driven, page).ok_or("a page answered nothing online")?;
        cursors.push(continued(&answer)?.ok_or("a page before the last is done")?);
    }
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let (again_paged, mut refused) = repaged(&mut driven, &mut deployment, pages)?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(format!("{RUN}-elsewhere"))),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(8.0)),
        ]),
    )?;
    let (written, again) = answering(&driven, pages)?;
    refused += again;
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
    for (page, cursor) in (1..).zip(cursors) {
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
    }
    let (reloaded, again) = answering(&driven, pages)?;
    refused += again;
    let offline = [again_paged, written, reloaded]
        .iter()
        .map(|listed| checked(listed, &shown))
        .fold((0, 0, 0), |sum, venue| {
            (sum.0 + venue.0, sum.1 + venue.1, sum.2 + venue.2)
        });
    Ok(Withheld {
        online,
        offline,
        refused,
    })
}

/// How a venue's pages end: the rows each page short of the last withholds, how many of them,
/// from the first, the device then holds whole, and whether it inserted them itself.
#[derive(Clone, Copy)]
pub(super) struct Ends {
    pub(in super::super) items: Items,
    pub(in super::super) withheld: usize,
    pub(in super::super) held: usize,
    pub(in super::super) own: bool,
    pub(in super::super) split: bool,
}

impl Ends {
    pub(super) const fn one(items: Items) -> Self {
        Self {
            items,
            withheld: 1,
            held: 1,
            own: false,
            split: false,
        }
    }
}

/// docs/spec/queries/watches.yaml, Upgraded
pub(super) fn held(pack: &str, dir: &Path, count: u32, ends: Ends) -> Result<Kept, String> {
    let (mut driven, mut deployment, _) = identified(pack, dir, count, ends.own)?;
    deployment.ends = ends.withheld;
    deployment.items = ends.items;
    if ends.split {
        deployment.split = deployment.halving();
    }
    if ends.own {
        let inserted = deployment.ends();
        deployment.inserts = inserted.iter().copied().collect();
        for at in inserted {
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
            deployment.answer(&mut driven)?;
        }
        if !deployment.inserts.is_empty() {
            return Err("the device's inserts never settled".to_owned());
        }
    }
    let pages = through(&mut driven, &mut deployment, count)?;
    let (mut held, mut unheld) = (Vec::new(), Vec::new());
    for (at, row) in deployment.withheld.iter().enumerate() {
        if at % ends.withheld < ends.held {
            held.push(*row);
        } else {
            unheld.push(*row);
        }
    }
    for (watch, at) in (pages + 1..).zip(&held) {
        let args = object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("lo", Value::Float64(f64::from(*at))),
            ("hi", Value::Float64(f64::from(*at + 1))),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, "watch:window", &args),
            hosted: true,
        }])?;
        deployment.answer(&mut driven)?;
    }
    Ok(Kept {
        driven,
        deployment,
        pages,
        held,
        unheld,
    })
}

pub(super) struct Kept {
    pub(in super::super) driven: Driven,
    pub(in super::super) deployment: Deployment,
    pub(in super::super) pages: u32,
    pub(in super::super) held: Vec<u32>,
    pub(in super::super) unheld: Vec<u32>,
}

/// docs/spec/queries/watches.yaml, Upgraded
pub(super) fn upgraded(pack: &str, dir: &Path, count: u32, ends: Ends) -> Result<Withheld, String> {
    let reversed = ends.items == Items::Reversed;
    let Kept {
        mut driven,
        mut deployment,
        pages,
        held,
        unheld,
    } = held(pack, dir, count, ends)?;
    let first = held
        .first()
        .copied()
        .ok_or("no page ended on a withheld row")?;
    let mut shown = shown(count);
    let online = checked(&ordered(&driven, pages, reversed)?.0, &shown);
    let copies = (1..=pages)
        .map(|page| {
            answered(&driven, page)
                .map(|answer| rows(&answer))
                .transpose()
        })
        .collect::<Result<Vec<_>, String>>()?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let inserted = f64::from(first) + 0.5;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(8.0)),
            ("from", Value::Float64(inserted)),
        ]),
    )?;
    shown.push(inserted);
    shown.sort_by(f64::total_cmp);
    shown.retain(|n| {
        !unheld
            .iter()
            .any(|at| f64::from(*at).to_bits() == n.to_bits())
    });
    let (offline, refused) = ordered(&driven, pages, reversed)?;
    if !unheld.is_empty() {
        for (page, copy) in (1..).zip(copies) {
            let copy = copy.unwrap_or_default();
            if answered(&driven, page).is_none() {
                shown.retain(|n| {
                    n.to_bits() != inserted.to_bits()
                        && copy.iter().all(|row| row.to_bits() != n.to_bits())
                });
            }
        }
    }
    Ok(Withheld {
        online,
        offline: checked(&offline, &shown),
        refused,
    })
}

/// docs/spec/sync/pages.yaml, Stand: another device moves the first page's withheld row, held
/// whole, past the page after it; then a write offline in each of the first three pages runs them.
pub(super) fn shifted(pack: &str, dir: &Path, count: u32) -> Result<Refused, String> {
    let Kept {
        mut driven,
        mut deployment,
        pages,
        held,
        ..
    } = held(pack, dir, count, Ends::one(Items::Plain))?;
    let (Some(row), Some(past)) = (held.first().copied(), held.get(2).copied()) else {
        return Err("too few pages ended on a withheld row".to_owned());
    };
    let to = f64::from(past) + 0.25;
    deployment.shift(&mut driven, row, to)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let mut shown = shown(count);
    shown.retain(|n| n.to_bits() != f64::from(row).to_bits());
    shown.push(to);
    for at in held.iter().take(3) {
        let inserted = f64::from(*at) + 0.5;
        driven.call(
            CallKind::Mutation,
            "watch:seed",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("count", Value::Float64(1.0)),
                ("bytes", Value::Float64(8.0)),
                ("from", Value::Float64(inserted)),
            ]),
        )?;
        shown.push(inserted);
    }
    shown.sort_by(f64::total_cmp);
    let (listed, loading) = answering(&driven, pages)?;
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, &shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

/// docs/spec/sync/pages.yaml, Stand: a page split, or held twice and one closed, past a moved stand.
pub(super) fn seam(pack: &str, dir: &Path, count: u32, split: bool) -> Result<Refused, String> {
    let Kept {
        mut driven,
        mut deployment,
        pages,
        held,
        ..
    } = held(
        pack,
        dir,
        count,
        Ends {
            split,
            ..Ends::one(Items::Plain)
        },
    )?;
    let (Some(row), Some(end)) = (held.first().copied(), held.get(1).copied()) else {
        return Err("too few pages ended on a withheld row".to_owned());
    };
    let before = (1..=pages)
        .find(|page| {
            answered(&driven, *page)
                .and_then(|answer| rows(&answer).ok())
                .is_some_and(|rows| rows.last() == Some(&f64::from(row)))
        })
        .ok_or("no page ends on the first withheld row")?;
    let page = before + 1;
    let continues = |driven: &Driven, page: u32| {
        answered(driven, page)
            .as_ref()
            .map(continued)
            .transpose()?
            .flatten()
            .ok_or_else(|| format!("page {page} has no end"))
    };
    let (start, stop) = (continues(&driven, before)?, continues(&driven, page)?);
    let extra = pages + u32::try_from(held.len()).unwrap_or(u32::MAX) + 1;
    let mut order: Vec<u32> = (1..=pages).collect();
    let to = if split {
        let half = answered(&driven, page)
            .and_then(|answer| answer.get("splitCursor").cloned())
            .filter(|half| matches!(half, Value::String(_)))
            .ok_or("the page was not split")?;
        let at = deployment.split.ok_or("the deployment split no page")?;
        asked(
            &mut driven,
            &mut deployment,
            extra,
            vec![("cursor", start), ("endCursor", half.clone())],
        )?;
        asked(
            &mut driven,
            &mut deployment,
            extra + 1,
            vec![("cursor", half), ("endCursor", stop)],
        )?;
        let at_page = usize::try_from(page - 1).unwrap_or(usize::MAX);
        order.splice(at_page..=at_page, [extra, extra + 1]);
        driven.drive(vec![CoreInput::Unwatch { watch: page }])?;
        f64::from(at) + 0.25
    } else {
        asked(
            &mut driven,
            &mut deployment,
            extra,
            vec![("cursor", start), ("id", Value::Float64(2.0))],
        )?;
        driven.drive(vec![CoreInput::Unwatch { watch: extra }])?;
        f64::from(end) + 0.25
    };
    deployment.answer(&mut driven)?;
    deployment.shift(&mut driven, row, to)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let mut shown = shown(count);
    shown.retain(|n| n.to_bits() != f64::from(row).to_bits());
    shown.push(to);
    let at = order
        .iter()
        .position(|watch| *watch == before)
        .ok_or("the page before left the list")?;
    for watch in order.iter().skip(at).take(3) {
        shown.extend(inside(&mut driven, *watch)?);
    }
    shown.sort_by(f64::total_cmp);
    let (listed, loading) = sequenced(&driven, &order, false)?;
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, &shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

/// Inserts a row inside the page `watch` lists, offline, which runs it.
pub(super) fn inside(driven: &mut Driven, watch: u32) -> Result<Option<f64>, String> {
    let listed = answered(driven, watch)
        .map(|answer| rows(&answer))
        .transpose()?
        .unwrap_or_default();
    let inserted = match listed.as_slice() {
        [first, second, ..] => (first + second) / 2.0,
        [first] => first - 0.5,
        [] => return Ok(None),
    };
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(8.0)),
            ("from", Value::Float64(inserted)),
        ]),
    )?;
    Ok(Some(inserted))
}

/// docs/spec/sync/pages.yaml, Stand
pub(super) fn moved(pack: &str, dir: &Path, count: u32) -> Result<Refused, String> {
    let Kept {
        mut driven,
        mut deployment,
        pages,
        held,
        ..
    } = held(pack, dir, count, Ends::one(Items::Plain))?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let mut shown = shown(count);
    let moves = [
        (RUN, f64::from(count) + 0.25),
        ("elsewhere", 0.0),
        (RUN, -0.5),
    ];
    for (at, (into, to)) in held.iter().zip(moves) {
        driven.call(
            CallKind::Mutation,
            "watch:move",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(f64::from(*at))),
                ("into", Value::String(into.to_owned())),
                ("to", Value::Float64(to)),
            ]),
        )?;
        shown.retain(|n| n.to_bits() != f64::from(*at).to_bits());
        if into == RUN {
            shown.push(to);
        }
    }
    shown.sort_by(f64::total_cmp);
    let (listed, loading) = answering(&driven, pages)?;
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, &shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

pub(super) fn list(
    driven: &mut Driven,
    deployment: &mut Deployment,
    first: u32,
    size: u32,
    id: Option<f64>,
) -> Result<Vec<u32>, String> {
    let (mut cursor, mut pages) = (Value::Null, Vec::new());
    loop {
        let watch = first + u32::try_from(pages.len()).unwrap_or(u32::MAX);
        pages.push(watch);
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(
                CallKind::Query,
                Items::Plain.query(),
                &sized(size, id, vec![("cursor", cursor)]),
            ),
            hosted: true,
        }])?;
        deployment.answer(driven)?;
        let answer =
            answered(driven, watch).ok_or_else(|| format!("page {watch} answered nothing"))?;
        let Some(next) = continued(&answer)? else {
            return Ok(pages);
        };
        cursor = next;
        if pages.len() > usize::try_from(deployment.count).unwrap_or(usize::MAX) {
            return Err("the list never ended".to_owned());
        }
    }
}

pub(super) fn sized(size: u32, id: Option<f64>, options: Vec<(&str, Value)>) -> Value {
    let mut paged = vec![
        ("numItems", Value::Float64(f64::from(size))),
        ("maximumRowsRead", Value::Float64(f64::from(4 * size))),
    ];
    paged.extend(id.map(|id| ("id", Value::Float64(id))));
    paged.extend(options);
    object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("paginationOpts", object(paged)),
    ])
}

pub(super) fn hold(
    driven: &mut Driven,
    deployment: &mut Deployment,
    first: u32,
) -> Result<(), String> {
    for (watch, at) in (first..).zip(deployment.withheld.clone()) {
        let args = object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("lo", Value::Float64(f64::from(at))),
            ("hi", Value::Float64(f64::from(at + 1))),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, "watch:window", &args),
            hosted: true,
        }])?;
        deployment.answer(driven)?;
    }
    Ok(())
}

/// Lists of 4 and 6 rows a page, and the row ending a page of both, moved between their next ends.
pub(super) struct Shared {
    pub(in super::super) driven: Driven,
    pub(in super::super) deployment: Deployment,
    pub(in super::super) short: Vec<u32>,
    pub(in super::super) long: Vec<u32>,
    pub(in super::super) at: usize,
    pub(in super::super) moved: u32,
    pub(in super::super) to: f64,
}

pub(super) fn sharing(pack: &str, dir: &Path, count: u32) -> Result<Shared, String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    deployment.ends = 1;
    let short = list(&mut driven, &mut deployment, 1, PAGE, None)?;
    let long = list(&mut driven, &mut deployment, 1001, PAGE + 2, None)?;
    hold(&mut driven, &mut deployment, 2001)?;
    let lasts = |driven: &Driven, pages: &[u32]| -> Vec<Option<f64>> {
        pages
            .iter()
            .map(|page| {
                answered(driven, *page)
                    .and_then(|answer| rows(&answer).ok())
                    .and_then(|rows| rows.last().copied())
            })
            .collect()
    };
    let (ends, longer) = (lasts(&driven, &short), lasts(&driven, &long));
    let (row, to, at) = ends
        .windows(2)
        .enumerate()
        .find_map(|(at, pair)| {
            let (row, next) = (pair[0]?, pair[1]?);
            let from = longer.iter().position(|end| *end == Some(row))?;
            let further = longer.get(from + 1).copied().flatten()?;
            (further > next + 0.5).then_some((row, next + 0.25, at))
        })
        .ok_or("no row ends a page of both lists")?;
    let moved = deployment
        .withheld
        .iter()
        .copied()
        .find(|withheld| f64::from(*withheld).to_bits() == row.to_bits())
        .ok_or("the row both lists end on is not withheld")?;
    Ok(Shared {
        driven,
        deployment,
        short,
        long,
        at,
        moved,
        to,
    })
}

impl Shared {
    pub(super) fn shown(&self) -> Vec<f64> {
        let mut shown = shown(self.deployment.count);
        shown.retain(|n| n.to_bits() != f64::from(self.moved).to_bits());
        shown.push(self.to);
        shown
    }

    pub(super) fn counted(&self, pages: &[u32], shown: &[f64]) -> Result<Refused, String> {
        let (listed, loading) = sequenced(&self.driven, pages, false)?;
        let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
        Ok(Refused {
            listed: checked(&listed, shown),
            loading,
            foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
        })
    }

    pub(super) fn offline(&mut self) -> Result<(), String> {
        self.deployment
            .shift(&mut self.driven, self.moved, self.to)?;
        self.driven
            .drive(vec![CoreInput::Network { online: false }])?;
        self.deployment.answer(&mut self.driven)
    }

    pub(super) fn after(&self, page: u32) -> Result<Value, String> {
        answered(&self.driven, page)
            .as_ref()
            .map(continued)
            .transpose()?
            .flatten()
            .ok_or_else(|| format!("page {page} has no end"))
    }
}

/// docs/spec/sync/pages.yaml, Stand
pub(super) fn lists(pack: &str, dir: &Path, count: u32) -> Result<[Refused; 2], String> {
    let mut shared = sharing(pack, dir, count)?;
    shared.offline()?;
    let mut shown = shared.shown();
    for watch in shared.short.clone().iter().skip(shared.at).take(3) {
        shown.extend(inside(&mut shared.driven, *watch)?);
    }
    shown.sort_by(f64::total_cmp);
    Ok([
        shared.counted(&shared.short, &shown)?,
        shared.counted(&shared.long, &shown)?,
    ])
}

/// docs/spec/sync/pages.yaml, Stand
pub(super) fn siblings(
    pack: &str,
    dir: &Path,
    count: u32,
    halved: bool,
) -> Result<Refused, String> {
    let mut shared = sharing(pack, dir, count)?;
    let (before, after) = (shared.short[shared.at], shared.short[shared.at + 1]);
    let (start, stop) = (shared.after(before)?, shared.after(after)?);
    if halved {
        shared
            .driven
            .drive(vec![CoreInput::Unwatch { watch: after }])?;
        shared.deployment.answer(&mut shared.driven)?;
    }
    shared.offline()?;
    if halved {
        shared.driven.drive(vec![CoreInput::Watch {
            watch: 3001,
            provider: 0,
            request: request(
                CallKind::Query,
                Items::Plain.query(),
                &sized(
                    PAGE,
                    Some(2.0),
                    vec![("cursor", start), ("endCursor", stop)],
                ),
            ),
            hosted: true,
        }])?;
    } else {
        shared
            .driven
            .drive(vec![CoreInput::Unwatch { watch: after }])?;
    }
    shared.deployment.answer(&mut shared.driven)?;
    let mut shown = shared.shown();
    shown.sort_by(f64::total_cmp);
    shared.counted(&shared.long, &shown)
}

/// docs/spec/sync/pages.yaml, Stand
pub(super) fn crowded(
    pack: &str,
    dir: &Path,
    count: u32,
    lists: u32,
) -> Result<(u64, u64), String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    deployment.ends = 1;
    let mut firsts = Vec::new();
    for at in 0..lists {
        let first = 1 + 1000 * at;
        list(
            &mut driven,
            &mut deployment,
            first,
            PAGE,
            Some(f64::from(at + 1)),
        )?;
        firsts.push(first);
    }
    hold(&mut driven, &mut deployment, 900_001)?;
    let (runs, closed) = (driven.core.watch_runs(), driven.core.watch_closed());
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    inside(&mut driven, firsts[0] + 2)?;
    Ok((
        driven.core.watch_runs() - runs,
        driven.core.watch_closed() - closed,
    ))
}

pub(super) fn paged(pack: &str, dir: &Path, count: u32) -> Result<Paged, String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    let pages = through(&mut driven, &mut deployment, count)?;
    let shown = shown(count);
    let online = checked(&listed(&driven, pages)?, &shown);
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let offline = checked(&listed(&driven, pages)?, &shown);
    let mut inserted = shown;
    let gaps = std::iter::once(-1.0).chain(
        (READ..count)
            .filter(|at| hidden(*at) && !hidden(at - 1))
            .map(|at| f64::from(at) + 0.5),
    );
    for at in gaps {
        driven.call(
            CallKind::Mutation,
            "watch:seed",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("count", Value::Float64(1.0)),
                ("bytes", Value::Float64(8.0)),
                ("from", Value::Float64(at)),
            ]),
        )?;
        inserted.push(at);
    }
    let written = checked(&listed(&driven, pages)?, &inserted);
    Ok(Paged {
        early: u64::from(deployment.pages().saturating_sub(pages)),
        venues: [online, offline, written],
        behind: deployment.behind,
        unstood: deployment.unstood,
    })
}
