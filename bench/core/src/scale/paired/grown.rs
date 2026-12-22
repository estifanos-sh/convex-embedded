//! `grown <notes pack> <bench pack> <socket.mjs> [dir]`: a list held while it grows at the top,
//! as `usePaginatedQuery` holds it, a page of 64, replacing a page whose answer names a
//! `splitCursor` and asks for a split or lists more than twice its 64 rows by its two halves once
//! both answered (docs/spec/queries/pagination.yaml, Split). Three lists: the notes demo's
//! `pages:list`, as its space list holds it (`demos/notes/web/src/space-list.tsx`), whose sealed
//! titles its device reads from the deployment's copy, and the bench application's plain
//! `watch:paged` and `watch:shown`, whose `.filter()` drops a third of the rows its read takes, so
//! Convex splits it past a read row its answer may not carry (docs/spec/sync/pages.yaml, Stand), each
//! a list the device runs itself once it holds its rows (docs/spec/sync/pages.yaml, Sealed).
//!
//! The deployment seeds the list and fills [`FILL`] rows into it, each before every row before,
//! so each fill lands in the first held page. Gated (Principle 8): once the hook settles after each
//! fill, every page it holds answered, none splitting, together they list the list's first 64
//! rows and every filled one, in order and once each, and none lists more than twice its 64, so a
//! page's reads stay the page's and never the list's. The bench lists are held so again offline,
//! after their device writes a row of them, and once the device is back.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput};
use value::Value;

use super::followed::{alone, seeded};
use super::{World, object, request};

const SEEDED: usize = 1_000;
const FILL: usize = 250;
const FILLS: usize = 24;
const PAGE: u32 = 64;
/// The bench application's run its lists read.
const RUN: &str = "grown";
/// A row of the bench lists whose `n` this divides is `hidden`, which `watch:shown` drops.
const HIDDEN: i64 = 3;

/// The list the hook holds: one notes space's `pages:list`, or the bench application's
/// `watch:shown` of [`RUN`] when `filtered`, else its `watch:paged`.
enum Listed {
    Pages { space: Value },
    Watched { filtered: bool },
}

impl Listed {
    fn request(&self, opts: Value) -> CallRequest {
        match self {
            Self::Pages { space } => request(
                CallKind::Query,
                "pages:list",
                &object(&[("space", space.clone()), ("paginationOpts", opts)]),
            ),
            Self::Watched { filtered } => request(
                CallKind::Query,
                if *filtered {
                    "watch:shown"
                } else {
                    "watch:paged"
                },
                &object(&[
                    ("run", Value::String(RUN.to_owned())),
                    ("paginationOpts", opts),
                ]),
            ),
        }
    }
}

/// A page the list holds: its watch, its cursor, and the halves replacing it until both answer.
struct Held {
    watch: u32,
    cursor: Value,
    /// The halves' watches and the split cursor between them.
    halves: Option<([u32; 2], Value)>,
}

/// The last answer the core published to `watch`, decoded.
fn answer(world: &World, watch: u32) -> Option<Value> {
    world
        .peers
        .first()?
        .driven
        .published
        .as_ref()?
        .iter()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
}

/// The pages `usePaginatedQuery` holds: each page in order, and the halves opened for it.
#[derive(Default)]
struct List {
    pages: Vec<Held>,
    next: u32,
    splits: u64,
    /// The rows of the widest page that answered past twice its 64 or asked for a split, and named
    /// no `splitCursor` to split it at.
    unsplit: usize,
}

impl List {
    fn open(
        &mut self,
        cursor: Value,
        end: Option<Value>,
        listed: &Listed,
        provider: u32,
    ) -> (u32, CoreInput<'static>) {
        let watch = self.next;
        self.next += 1;
        let mut opts = vec![
            ("numItems", Value::Float64(f64::from(PAGE))),
            ("cursor", cursor),
        ];
        if let Some(end) = end {
            opts.push(("endCursor", end));
        }
        (
            watch,
            CoreInput::Watch {
                watch,
                provider,
                request: listed.request(object(&opts)),
                hosted: true,
            },
        )
    }

    /// One round of the hook over every held page: a page whose halves both answered gives way to
    /// them, and a page whose answer asks for a split opens its halves. Whether anything changed.
    fn settle(&mut self, world: &mut World, listed: &Listed) -> Result<bool, String> {
        let provider = world.peers.first().ok_or("no device")?.provider;
        let mut inputs = Vec::new();
        let mut pages = Vec::new();
        let mut changed = false;
        for page in std::mem::take(&mut self.pages) {
            if let Some(([first, second], split)) = &page.halves {
                if answer(world, *first).is_some() && answer(world, *second).is_some() {
                    inputs.push(CoreInput::Unwatch { watch: page.watch });
                    pages.push(Held {
                        watch: *first,
                        cursor: page.cursor.clone(),
                        halves: None,
                    });
                    pages.push(Held {
                        watch: *second,
                        cursor: split.clone(),
                        halves: None,
                    });
                    changed = true;
                } else {
                    pages.push(page);
                }
                continue;
            }
            let Some(answered) = answer(world, page.watch) else {
                pages.push(page);
                continue;
            };
            let rows = match answered.get("page") {
                Some(Value::Array(rows)) => rows.len(),
                _ => 0,
            };
            let asked = matches!(answered.get("pageStatus"), Some(Value::String(status)) if status == "SplitRecommended" || status == "SplitRequired");
            let (Some(split @ Value::String(_)), Some(end @ Value::String(_))) =
                (answered.get("splitCursor"), answered.get("continueCursor"))
            else {
                if asked || rows > 2 * PAGE as usize {
                    self.unsplit = self.unsplit.max(rows);
                }
                pages.push(page);
                continue;
            };
            if !asked && rows <= 2 * PAGE as usize {
                pages.push(page);
                continue;
            }
            let (first, opened) =
                self.open(page.cursor.clone(), Some(split.clone()), listed, provider);
            inputs.push(opened);
            let (second, opened) = self.open(split.clone(), Some(end.clone()), listed, provider);
            inputs.push(opened);
            self.splits += 1;
            changed = true;
            pages.push(Held {
                halves: Some(([first, second], split.clone())),
                ..page
            });
        }
        self.pages = pages;
        if !inputs.is_empty() {
            world
                .peers
                .first_mut()
                .ok_or("no device")?
                .driven
                .drive(inputs)?;
            world.settle()?;
        }
        Ok(changed)
    }
}

/// The held list once it grew: the documents its pages' runs read, the pages it holds, the most
/// rows a page listed once the hook settled, each settle after which a page was unanswered or
/// splitting or the pages did not list the list's first rows in order, and the splits.
struct Grown {
    read: u64,
    held: usize,
    widest: usize,
    faults: Vec<String>,
    splits: u64,
}

/// The ids of the first `rows` pages of space `space` outside the trash, in `pages:list`'s order:
/// last edited first, then last made, as its index orders them.
fn listed(world: &mut World, space: &str, rows: usize) -> Result<Vec<String>, String> {
    let mut pages: Vec<serde_json::Value> = world
        .socket
        .rows("pages")?
        .into_iter()
        .filter(|page| page["space"].as_str() == Some(space) && page["trashedAt"].is_null())
        .collect();
    let at = |page: &serde_json::Value, field: &str| page[field].as_f64().unwrap_or(0.0);
    pages.sort_by(|a, b| {
        at(b, "updatedAt")
            .total_cmp(&at(a, "updatedAt"))
            .then(at(b, "_creationTime").total_cmp(&at(a, "_creationTime")))
    });
    Ok(pages
        .iter()
        .take(rows)
        .filter_map(|page| page["_id"].as_str().map(str::to_owned))
        .collect())
}

/// The ids the bench list lists of [`RUN`], in `n` order, through the first page's last row of the
/// seed: every filled row the hook holds and the first page's 64; the `hidden` rows when not
/// `filtered`.
fn shown(world: &mut World, filtered: bool) -> Result<Vec<String>, String> {
    let mut rows: Vec<(f64, String)> = world
        .socket
        .rows("watch")?
        .into_iter()
        .filter(|row| {
            row["run"].as_str() == Some(RUN)
                && (!filtered || row["body"].as_str() != Some("hidden"))
        })
        .filter_map(|row| Some((row["n"].as_f64()?, row["_id"].as_str()?.to_owned())))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let last = rows
        .iter()
        .filter(|(n, _)| *n >= 0.0)
        .nth(PAGE as usize - 1)
        .map(|(n, _)| *n)
        .ok_or("the seed wrote fewer shown rows than a page")?;
    Ok(rows
        .into_iter()
        .take_while(|(n, _)| *n <= last)
        .map(|(_, id)| id)
        .collect())
}

/// Writes `count` rows of [`RUN`] from `from`, each whose `n` [`HIDDEN`] divides then `hidden`.
fn written(world: &mut World, from: i64, count: usize) -> Result<(), String> {
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": count, "bytes": 16, "from": from }),
    )?;
    let to = from + i64::try_from(count).map_err(|_| "a fill's count is an i64")?;
    for n in (from..to).filter(|n| n.rem_euclid(HIDDEN) == 0) {
        world.socket.write(
            "watch:bump",
            &serde_json::json!({ "run": RUN, "n": n, "body": "hidden" }),
        )?;
    }
    Ok(())
}

/// The first `n` of fill `fill` of a bench list: each fill's rows end where the one before's
/// begin.
fn filled(fill: usize) -> Result<i64, String> {
    i64::try_from((fill + 1) * FILL)
        .map(|rows| -rows)
        .map_err(|_| "a fill's start is an i64".to_owned())
}

impl Grown {
    /// What the hook holds once it settled, against the `expected` ids: a fault named `when` if a
    /// page is unanswered or splitting or the pages list other rows, and the widest page.
    fn held(&mut self, world: &World, list: &List, expected: &[String], when: &str) {
        let mut shown = Vec::new();
        let (mut unanswered, mut halves) = (0, Vec::new());
        for page in &list.pages {
            let answered = answer(world, page.watch);
            if answered.is_none() {
                unanswered += 1;
            }
            if let Some(([first, second], _)) = &page.halves {
                halves.push([
                    answer(world, *first).is_some(),
                    answer(world, *second).is_some(),
                ]);
            }
            if let Some(Value::Array(rows)) = answered.as_ref().and_then(|value| value.get("page"))
            {
                self.widest = self.widest.max(rows.len());
                shown.extend(rows.iter().filter_map(|row| match row.get("_id") {
                    Some(Value::String(id)) => Some(id.clone()),
                    _ => None,
                }));
            }
        }
        if unanswered > 0 || !halves.is_empty() || list.unsplit > 0 || shown != expected {
            self.faults.push(format!(
                "{when} {unanswered} held pages were unanswered, {} were splitting with their halves answered {halves:?}, the widest page that named no splitCursor listed {} rows, and they listed {} rows where the list's first {} are Convex's",
                halves.len(),
                list.unsplit,
                shown.len(),
                expected.len()
            ));
        }
    }
}

/// The list `pages:list` when `watched` is none, else the bench list, filtered or not.
fn grown(pack: &str, program: &str, dir: &Path, watched: Option<bool>) -> Result<Grown, String> {
    let (mut world, source) = if let Some(filtered) = watched {
        let mut world = alone(
            pack,
            program,
            "bench",
            &dir.join(format!("watched-{filtered}")),
        )?;
        written(&mut world, 0, SEEDED)?;
        (world, Listed::Watched { filtered })
    } else {
        let mut world = alone(pack, program, "notes", &dir.join("grown"))?;
        let (space, _) = seeded(&mut world, SEEDED)?;
        (world, Listed::Pages { space })
    };
    world.peers.first_mut().ok_or("no device")?.driven.published = Some(Vec::new());
    let provider = world.peers.first().ok_or("no device")?.provider;
    let mut list = List {
        next: 1000,
        ..List::default()
    };
    let (watch, opened) = list.open(Value::Null, None, &source, provider);
    list.pages.push(Held {
        watch,
        cursor: Value::Null,
        halves: None,
    });
    world
        .peers
        .first_mut()
        .ok_or("no device")?
        .driven
        .drive(vec![opened])?;
    world.settle()?;
    let mut grown = Grown {
        read: 0,
        held: 0,
        widest: 0,
        faults: Vec::new(),
        splits: 0,
    };
    for fill in 0..FILLS {
        let expected = match &source {
            Listed::Pages { space } => {
                let Value::String(id) = space else {
                    return Err("a space id is a string".to_owned());
                };
                world.socket.write(
                    "samples:filled",
                    &serde_json::json!({ "space": id, "from": SEEDED + fill * FILL, "count": FILL }),
                )?;
                world.settle()?;
                while list.settle(&mut world, &source)? {}
                listed(&mut world, id, PAGE as usize + FILL * (fill + 1))?
            }
            Listed::Watched { filtered } => {
                written(&mut world, filled(fill)?, FILL)?;
                world.settle()?;
                while list.settle(&mut world, &source)? {}
                shown(&mut world, *filtered)?
            }
        };
        grown.held(&world, &list, &expected, &format!("after fill {fill}"));
    }
    if let Listed::Watched { filtered } = source {
        // A shown row of the middle fill, which a page past a split holds.
        let from = filled(FILLS / 2)?;
        let n = (from..from + HIDDEN)
            .find(|n| n.rem_euclid(HIDDEN) != 0)
            .and_then(|n| i32::try_from(n).ok())
            .ok_or("a fill holds a shown row")?;
        world.network(0, false)?;
        world.loaded(
            0,
            CallKind::Mutation,
            "watch:bump",
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(f64::from(n))),
                ("body", Value::String("offline".to_owned())),
            ]),
        )?;
        while list.settle(&mut world, &source)? {}
        let expected = shown(&mut world, filtered)?;
        grown.held(&world, &list, &expected, "offline after its write");
        world.network(0, true)?;
        while list.settle(&mut world, &source)? {}
        let expected = shown(&mut world, filtered)?;
        grown.held(&world, &list, &expected, "back online");
    }
    grown.read = world.socket.kinds()?["open"]["read"].as_u64().unwrap_or(0);
    grown.held = list.pages.len();
    grown.splits = list.splits;
    world.socket.close();
    Ok(grown)
}

/// The ids of `answer`'s page, in order.
fn ids(answer: &Value) -> Vec<String> {
    match answer.get("page") {
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(|row| match row.get("_id") {
                Some(Value::String(id)) => Some(id.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Watches `opts`' page of `listed` on the device as `watch` and settles.
fn opened(
    world: &mut World,
    watch: u32,
    listed: &Listed,
    opts: &[(&str, Value)],
) -> Result<(), String> {
    let provider = world.peers.first().ok_or("no device")?.provider;
    let input = CoreInput::Watch {
        watch,
        provider,
        request: listed.request(object(opts)),
        hosted: true,
    };
    world
        .peers
        .first_mut()
        .ok_or("no device")?
        .driven
        .drive(vec![input])?;
    world.settle()
}

/// Two pages the faults of [`grown`] do not reach (docs/spec/sync/pages.yaml, Stand, Sealed), each a
/// fault when it does not hold. `watch:shown` over a run whose first 60 rows are all `hidden`: its
/// first page, reading 50, answers no row, so its `continueCursor` has no stand and stands at the read's start,
/// never a split's no place; offline, the page starting there, which no copy answers, lists the
/// shown rows another watch put in the store, and keeps listing them once its end pins and it runs
/// again (queries/pagination.yaml, Complete). And `watch:paged` of 100, opened offline beside a page
/// of 64 of the same start whose copy it answers until its own lands: back online, its
/// `splitCursor` is its own copy's, so the half the hook opens at it starts past its middle row.
fn placed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("placed"))?;
    world.peers.first_mut().ok_or("no device")?.driven.published = Some(Vec::new());
    let mut faults = Vec::new();
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 400, "bytes": 16, "from": 0 }),
    )?;
    for n in 0..60 {
        world.socket.write(
            "watch:bump",
            &serde_json::json!({ "run": RUN, "n": n, "body": "hidden" }),
        )?;
    }
    world.settle()?;
    let shown = Listed::Watched { filtered: true };
    let page = || ("numItems", Value::Float64(f64::from(PAGE)));
    opened(
        &mut world,
        2000,
        &shown,
        &[
            page(),
            ("cursor", Value::Null),
            ("maximumRowsRead", Value::Float64(50.0)),
        ],
    )?;
    let continued = answer(&world, 2000)
        .filter(|first| ids(first).is_empty())
        .and_then(|first| first.get("continueCursor").cloned())
        .ok_or("the shown list's first page answered rows or no continueCursor")?;
    let provider = world.peers.first().ok_or("no device")?.provider;
    let held = request(
        CallKind::Query,
        "watch:gated",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("lo", Value::Float64(0.0)),
            ("hi", Value::Float64(400.0)),
        ]),
    );
    world
        .peers
        .first_mut()
        .ok_or("no device")?
        .driven
        .drive(vec![CoreInput::Watch {
            watch: 1999,
            provider,
            request: held,
            hosted: true,
        }])?;
    world.settle()?;
    let mut expected: Vec<(f64, String)> = world
        .socket
        .rows("watch")?
        .into_iter()
        .filter(|row| row["run"].as_str() == Some(RUN) && row["body"].as_str() != Some("hidden"))
        .filter_map(|row| Some((row["n"].as_f64()?, row["_id"].as_str()?.to_owned())))
        .collect();
    expected.sort_by(|a, b| a.0.total_cmp(&b.0));
    let expected: Vec<String> = expected
        .into_iter()
        .take(PAGE as usize)
        .map(|(_, id)| id)
        .collect();
    world.network(0, false)?;
    opened(&mut world, 2001, &shown, &[page(), ("cursor", continued)])?;
    let listed = answer(&world, 2001).map(|next| ids(&next));
    if listed.as_ref() != Some(&expected) {
        faults.push(format!(
            "offline, the shown page after an empty first page listed {:?} rows once its end pinned, where it lists the {} shown rows the store holds",
            listed.map(|ids| ids.len()),
            expected.len()
        ));
    }
    world.network(0, true)?;
    world.settle()?;
    faults.extend(halved(&mut world)?);
    faults.extend(own(&mut world)?);
    world.socket.close();
    Ok(faults)
}

/// The page [`placed`] opens at the shown list's split with no `endCursor`, as an application
/// may, offline before any copy of it: a fault when it lists the list's first row, which the half
/// before it lists, offline or once its copy lands.
fn halved(world: &mut World) -> Result<Vec<String>, String> {
    let shown = Listed::Watched { filtered: true };
    let page = || ("numItems", Value::Float64(f64::from(PAGE)));
    opened(world, 2002, &shown, &[page(), ("cursor", Value::Null)])?;
    let first = answer(world, 2002).ok_or("the shown list's page answered nothing")?;
    let split = first
        .get("splitCursor")
        .filter(|split| matches!(split, Value::String(_)))
        .cloned()
        .ok_or("the shown list's page answered no splitCursor")?;
    let rows = ids(&first);
    let starts = |world: &World| {
        answer(world, 2003)
            .and_then(|half| ids(&half).first().cloned())
            .and_then(|id| rows.iter().position(|row| *row == id))
    };
    let mut faults = Vec::new();
    world.network(0, false)?;
    world.settle()?;
    opened(world, 2003, &shown, &[page(), ("cursor", split)])?;
    if starts(world) == Some(0) {
        faults.push("offline, the page opened at the shown list's split with no endCursor lists the list's first row, which the half before it lists".to_owned());
    }
    world.network(0, true)?;
    world.settle()?;
    let at = starts(world);
    if at.is_none_or(|at| at == 0) {
        faults.push(format!(
            "back online, the page opened at the shown list's split with no endCursor starts at the first page's row {at:?}, where it starts past the split"
        ));
    }
    let held = answer(world, 2003).map_or_default(|half| ids(&half));
    // Offline, a write to one of its rows runs the page again over its copy.
    world.network(0, false)?;
    world.loaded(
        0,
        CallKind::Mutation,
        "watch:bump",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(100.0)),
            ("body", Value::String("offline".to_owned())),
        ]),
    )?;
    world.settle()?;
    let kept = answer(world, 2003).map_or_default(|half| ids(&half));
    if held.is_empty() || kept != held {
        faults.push(format!(
            "offline after a write to its row, the page opened at the shown list's split with no endCursor listed {} rows, where it keeps the {} its copy holds",
            kept.len(),
            held.len()
        ));
    }
    world.network(0, true)?;
    world.settle()?;
    Ok(faults)
}

/// The page of 100 [`placed`] names, a fault when its split is not its own copy's.
fn own(world: &mut World) -> Result<Option<String>, String> {
    let page = || ("numItems", Value::Float64(f64::from(PAGE)));
    let paged = Listed::Watched { filtered: false };
    opened(world, 3000, &paged, &[page(), ("cursor", Value::Null)])?;
    world.network(0, false)?;
    let wide = || ("numItems", Value::Float64(100.0));
    opened(world, 3001, &paged, &[wide(), ("cursor", Value::Null)])?;
    world.network(0, true)?;
    world.settle()?;
    let own = answer(world, 3001).ok_or("the page of 100 answered nothing back online")?;
    let rows = ids(&own);
    let (Some(split @ Value::String(_)), Some(end @ Value::String(_))) = (
        own.get("splitCursor").cloned(),
        own.get("continueCursor").cloned(),
    ) else {
        return Err("the page of 100 answered no splitCursor back online".to_owned());
    };
    opened(
        world,
        3002,
        &paged,
        &[wide(), ("cursor", split), ("endCursor", end)],
    )?;
    let starts = answer(world, 3002).and_then(|half| ids(&half).first().cloned());
    if starts.as_ref() == rows.get(rows.len() / 2 + 1) {
        return Ok(None);
    }
    Ok(Some(format!(
        "back online, the half the page of 100 splits at starts at its row {:?}, where it starts past its middle row {}",
        starts.and_then(|id| rows.iter().position(|row| *row == id)),
        rows.len() / 2
    )))
}

/// Holds one list, as [`grown`] names it, and reports it: whether it held.
fn report(name: &str, pack: &str, program: &str, dir: &Path, watched: Option<bool>) -> bool {
    let outcome = grown(pack, program, dir, watched);
    let grown = match outcome {
        Ok(grown) => grown,
        Err(error) => {
            eprintln!("RED {name}: {error}");
            return false;
        }
    };
    println!(
        "{name} {}",
        serde_json::json!({ "fills": FILLS, "documents read": grown.read, "pages held": grown.held, "widest page": grown.widest, "faults": grown.faults.len(), "splits": grown.splits })
    );
    if grown.faults.is_empty() && grown.widest <= 2 * PAGE as usize {
        println!("{name}: held");
        return true;
    }
    for fault in grown.faults.iter().take(3) {
        eprintln!("RED {name}: {fault}");
    }
    if grown.widest > 2 * PAGE as usize {
        eprintln!(
            "RED {name}: once the hook settled a held page listed {} rows, where it lists at most {}",
            grown.widest,
            2 * PAGE
        );
    }
    false
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(notes), Some(bench), Some(program)) = (args.first(), args.get(1), args.get(2)) else {
        eprintln!("usage: bench-core scale grown <notes pack> <bench pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args
        .get(3)
        .map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )
        .join(format!("grown-{}", std::process::id()));
    let notes = report("grown", notes, program, &dir, None);
    let paged = report("grown paged", bench, program, &dir, Some(false));
    let shown = report("grown filtered", bench, program, &dir, Some(true));
    let placed = match placed(bench, program, &dir) {
        Ok(faults) if faults.is_empty() => {
            println!("grown placed: held");
            true
        }
        Ok(faults) => {
            for fault in faults {
                eprintln!("RED grown placed: {fault}");
            }
            false
        }
        Err(error) => {
            eprintln!("RED grown placed: {error}");
            false
        }
    };
    std::fs::remove_dir_all(&dir).ok();
    if notes && paged && shown && placed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
