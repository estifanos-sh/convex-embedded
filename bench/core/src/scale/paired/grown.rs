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
//! page's reads stay the page's and never the list's, and no half is answered whole a row under a
//! print it borrowed from its page, a merged row's included (docs/spec/sync/pages.yaml, Known,
//! Lent).
//! The bench lists are held so again offline,
//! after their device writes a row of them, and once the device is back. The notes list is held
//! once more with a fill every [`EVERY`] turns of the device and the deployment whether or not the
//! halves the hook opened answered, as the web demo's fill writes every 0.64 s, gated on each split
//! the hook opens completing by the next fill (queries/pagination.yaml, Halved). A second holder of
//! a done page whose copy already landed, opened once the first answered, is gated on answering the
//! copy's `splitCursor` as the first holder does, and so is a late holder of the page pinned at the
//! first answer's end, once that pinned page's copy landed, opened in the turn the device edits a
//! row it lists, so its first run reads that pending write (Halved).
//!
//! Pages chained offline from a page the store answers done, at its provisional end, are gated on
//! starting where that page ends once its copy lands, each list's at its own page's end, and again
//! as another page of that start pins further on and closes (queries/pagination.yaml, Provisional,
//! Repin); and a page starting at an end that names a withheld row is gated on running again the
//! page ending there and the other starting there as it pins its own, and on starting where it did
//! once another device moves that row past its end (sync/pages.yaml, Stand).
//!
//! Three held pages are gated on tiling the list still once the session they were subscribed in ends
//! under them, by a reset, a corrupt store, a reopened one, a stopped replication or a sign-in as
//! another user, rows landing in the first meanwhile (queries/pagination.yaml, Journal); a list of
//! withheld rows, on naming the digest of them in no other user's session (sync/pages.yaml,
//! Unreturned); and a done page closed in a live session, on opening again unpinned.
//!
//! A page opened on a device holding none of its rows, the page after it, and the first again
//! offline over its copy are each gated on one run. A page reopened offline whose handler reads a row
//! the device inserted since is gated on showing it, though its copy ends where its own run does.
//!
//! Four rows of what a watch asks for: a text naming another device's row by its hosted id is gated
//! on naming it as it is filed once it lands; a call naming two cursors, on asking the
//! deployment for nothing; and a page released and held again in one step, on changing no query
//! set, but once where its end pin moved (runtime/dispatch.yaml, Localized, Formed, Scoped).
//!
//! A page of a function of the device alone is gated on answering the pair its own read scanned
//! whether or not its handler returned it, in a watch the deployment could serve and in one it
//! could not (queries/pagination.yaml, Split); and a run answering a page's landed copy, on
//! decoding its value once (runtime/dispatch.yaml, Served).
//!
//! The notes list pinned at its first page's end, one fill and ten landing in one answer, is gated
//! on the device resolving a row's hosted id at most once in each transaction that reads it
//! (principles.yaml, Cost).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput};
use value::Value;

use super::super::queried::modified;
use super::followed::{alone, seeded};
use super::{Driven, Peer, World, object, request, token};
use crate::scale::scratch;

const SEEDED: usize = 1_000;
const FILL: usize = 250;
const FILLS: usize = 24;
const PAGE: u32 = 64;
/// The bench application's run its lists read.
const RUN: &str = "grown";
/// A row of the bench lists whose `n` this divides is `hidden`, which `watch:shown` drops.
const HIDDEN: i64 = 3;
/// The turns of the device and the deployment between two fills that land while the hook splits.
const EVERY: usize = 3;

/// How the fills land: each once the hook settled after the last, or every [`EVERY`] turns.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Writes {
    Settled,
    Continuous,
}

/// The list the hook holds: one notes space's `pages:list`, or the bench application's
/// `watch:shown` of [`RUN`] when `filtered`, else its `watch:paged`.
enum Listed {
    Pages {
        space: Value,
    },
    Watched {
        filtered: bool,
    },
    /// The bench application's `watch:heads` of [`RUN`].
    Heads,
    /// The bench application's `watch:brief` of [`RUN`].
    Brief,
    /// The bench application's `watch:marked` of [`RUN`].
    Marked,
}

impl Listed {
    fn request(&self, opts: Value) -> CallRequest {
        match self {
            Self::Pages { space } => request(
                CallKind::Query,
                "pages:list",
                &object(&[("space", space.clone()), ("paginationOpts", opts)]),
            ),
            Self::Watched { .. } | Self::Heads | Self::Brief | Self::Marked => request(
                CallKind::Query,
                match self {
                    Self::Watched { filtered: true } => "watch:shown",
                    Self::Heads => "watch:heads",
                    Self::Brief => "watch:brief",
                    Self::Marked => "watch:marked",
                    _ => "watch:paged",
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
    /// The halves' watches, the split cursor between them and the fill after which they opened.
    halves: Option<([u32; 2], Value, usize)>,
}

impl Held {
    /// Its watch, and its halves'.
    fn watches(&self) -> impl Iterator<Item = u32> + '_ {
        let halves = self.halves.iter().flat_map(|(halves, _, _)| *halves);
        std::iter::once(self.watch).chain(halves)
    }
}

/// The last answer the core published to `watch`, decoded.
pub(super) fn answer(world: &World, watch: u32) -> Option<Value> {
    answers(world, [watch]).remove(&watch)
}

/// The last answer the core published to each of `watches`, decoded, found in one walk of what it
/// published, newest first: a watch never answered, or whose last answer is no value, has none.
pub(super) fn answers(
    world: &World,
    watches: impl IntoIterator<Item = u32>,
) -> BTreeMap<u32, Value> {
    let mut sought: BTreeSet<u32> = watches.into_iter().collect();
    let mut found = BTreeMap::new();
    let mut published = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flatten()
        .rev();
    while !sought.is_empty()
        && let Some(publication) = published.next()
    {
        for subscriber in &publication.subscribers {
            if sought.remove(subscriber)
                && let Some(CoreAnswer::Returned { value }) = &publication.answer
                && let Ok(value) = Value::decode(value)
            {
                found.insert(*subscriber, value);
            }
        }
    }
    found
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
    /// The fills landed so far.
    fill: usize,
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
    /// them, and a page whose answer asks for a split opens its halves, the world then settled
    /// where `quiet`. Whether anything changed.
    fn settle(&mut self, world: &mut World, listed: &Listed, quiet: bool) -> Result<bool, String> {
        let provider = world.peers.first().ok_or("no device")?.provider;
        let mut inputs = Vec::new();
        let mut pages = Vec::new();
        let mut changed = false;
        let answered = answers(world, self.pages.iter().flat_map(Held::watches));
        for page in std::mem::take(&mut self.pages) {
            if let Some(([first, second], split, _)) = &page.halves {
                if answered.contains_key(first) && answered.contains_key(second) {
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
            let Some(answered) = answered.get(&page.watch) else {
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
                halves: Some(([first, second], split.clone(), self.fill)),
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
            if quiet {
                world.settle()?;
            }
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
    /// The rows a half that borrowed its held page's prints was answered whole under a print it
    /// borrowed (docs/spec/sync/pages.yaml, Known, Lent).
    resent: u64,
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
        let answers = answers(world, list.pages.iter().flat_map(Held::watches));
        for page in &list.pages {
            let answered = answers.get(&page.watch);
            if answered.is_none() {
                unanswered += 1;
            }
            if let Some(([first, second], _, _)) = &page.halves {
                halves.push([answers.contains_key(first), answers.contains_key(second)]);
            }
            if let Some(Value::Array(rows)) = answered.and_then(|value| value.get("page")) {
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

/// The list `pages:list` when `watched` is none, else the bench list, filtered or not, its fills
/// landing as `writes` names.
fn grown(
    pack: &str,
    program: &str,
    dir: &Path,
    watched: Option<bool>,
    writes: Writes,
) -> Result<Grown, String> {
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
        let name = match writes {
            Writes::Settled => "grown",
            Writes::Continuous => "grown-continuous",
        };
        let mut world = alone(pack, program, "notes", &dir.join(name))?;
        let (space, _) = seeded(&mut world, SEEDED)?;
        (world, Listed::Pages { space })
    };
    world.peers.first_mut().ok_or("no device")?.driven.published = Some(Vec::new());
    let provider = world.peers.first().ok_or("no device")?.provider;
    let loaned = remote::LOANED.load(std::sync::atomic::Ordering::Relaxed);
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
        resent: 0,
    };
    let mut resting = vec![false; world.peers.len()];
    for fill in 0..FILLS {
        match &source {
            Listed::Pages { space } => {
                let Value::String(id) = space else {
                    return Err("a space id is a string".to_owned());
                };
                world.socket.write(
                    "samples:filled",
                    &serde_json::json!({ "space": id, "from": SEEDED + fill * FILL, "count": FILL }),
                )?;
            }
            Listed::Watched { .. } | Listed::Heads | Listed::Brief | Listed::Marked => {
                written(&mut world, filled(fill)?, FILL)?;
            }
        }
        list.fill = fill;
        if writes == Writes::Continuous {
            for _ in 0..EVERY {
                world.round(&mut resting)?;
                list.settle(&mut world, &source, false)?;
            }
            for page in &list.pages {
                if let Some(&(_, _, opened)) =
                    page.halves.as_ref().filter(|(_, _, opened)| *opened < fill)
                {
                    grown.faults.push(format!(
                        "after fill {fill} the split the hook opened after fill {opened} had not completed"
                    ));
                }
            }
            continue;
        }
        world.settle()?;
        while list.settle(&mut world, &source, true)? {}
        let expected = expected(&mut world, &source, fill + 1)?;
        grown.held(&world, &list, &expected, &format!("after fill {fill}"));
    }
    if writes == Writes::Continuous && grown.faults.is_empty() {
        world.settle()?;
        while list.settle(&mut world, &source, true)? {}
        let expected = expected(&mut world, &source, FILLS)?;
        grown.held(&world, &list, &expected, "once the fills stopped");
    }
    if let Listed::Watched { filtered } = source {
        offline(&mut world, &mut list, filtered, &mut grown)?;
    }
    grown.read = world.socket.kinds()?["open"]["read"].as_u64().unwrap_or(0);
    grown.held = list.pages.len();
    grown.splits = list.splits;
    grown.resent = remote::LOANED.load(std::sync::atomic::Ordering::Relaxed) - loaned;
    world.socket.close();
    Ok(grown)
}

/// The bench list [`grown`] held, held again offline after its device writes a shown row of the
/// middle fill, which a page past a split holds, and once the device is back.
fn offline(
    world: &mut World,
    list: &mut List,
    filtered: bool,
    grown: &mut Grown,
) -> Result<(), String> {
    let source = Listed::Watched { filtered };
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
    while list.settle(world, &source, true)? {}
    let expected = shown(world, filtered)?;
    grown.held(world, list, &expected, "offline after its write");
    world.network(0, true)?;
    while list.settle(world, &source, true)? {}
    let expected = shown(world, filtered)?;
    grown.held(world, list, &expected, "back online");
    Ok(())
}

/// The ids the hook lists of `source` once `fills` fills landed.
fn expected(world: &mut World, source: &Listed, fills: usize) -> Result<Vec<String>, String> {
    match source {
        Listed::Pages { space } => {
            let Value::String(id) = space else {
                return Err("a space id is a string".to_owned());
            };
            listed(world, id, PAGE as usize + FILL * fills)
        }
        Listed::Watched { filtered } => shown(world, *filtered),
        Listed::Heads | Listed::Brief | Listed::Marked => shown(world, false),
    }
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
    let input = held(world, watch, listed.request(object(opts)))?;
    driven(world)?.drive(vec![input])?;
    world.settle()
}

/// The device's core.
fn driven(world: &mut World) -> Result<&mut Driven, String> {
    Ok(&mut world.peers.first_mut().ok_or("no device")?.driven)
}

/// The device's own provider holding `request` as `watch`.
fn held(world: &World, watch: u32, request: CallRequest) -> Result<CoreInput<'static>, String> {
    Ok(CoreInput::Watch {
        watch,
        provider: world.peers.first().ok_or("no device")?.provider,
        request,
        hosted: true,
    })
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
    faults.extend(required(&mut world)?);
    faults.extend(statused(&mut world)?);
    faults.extend(flagged(&mut world)?);
    faults.extend(scanned(&mut world)?);
    world.socket.close();
    Ok(faults)
}

/// The `n`s `watch`'s last answer lists, in order.
fn numbers(world: &World, watch: u32) -> Option<Vec<i64>> {
    numbered(&answer(world, watch)?)
}

/// The `n`s `answered` lists, in order.
fn numbered(answered: &Value) -> Option<Vec<i64>> {
    let rows = answered.get("page").and_then(Value::as_array)?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the seed writes each row's `n` a small whole number"
    )]
    let n = |row: &Value| match row.get("n") {
        Some(Value::Float64(n)) => Some(*n as i64),
        _ => None,
    };
    rows.iter().map(n).collect()
}

/// `watch`'s last `continueCursor`.
fn continued(world: &World, watch: u32) -> Result<Value, String> {
    answer(world, watch)
        .and_then(|page| page.get("continueCursor").cloned())
        .ok_or_else(|| format!("page {watch} answered no continueCursor"))
}

/// The options of a page of `items` from `cursor`, of the list whose pagination `id` is `list`.
fn paging(items: u32, cursor: Value, list: u32) -> [(&'static str, Value); 3] {
    [
        ("numItems", Value::Float64(f64::from(items))),
        ("cursor", cursor),
        ("id", Value::Float64(f64::from(list))),
    ]
}

/// Pages chained offline from a provisional end over a run of 12 rows, each a fault where it does
/// not start at its own list's first page's end once the device is back, and after a wider page of
/// the first list's start opens and closes (docs/spec/queries/pagination.yaml, Provisional, Repin).
fn chained(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("chained"))?;
    world.peers.first_mut().ok_or("no device")?.driven.published = Some(Vec::new());
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 12, "bytes": 16, "from": 0 }),
    )?;
    let paged = Listed::Watched { filtered: false };
    world.network(0, false)?;
    opened(&mut world, 4000, &paged, &paging(4, Value::Null, 1))?;
    opened(&mut world, 4001, &paged, &paging(6, Value::Null, 2))?;
    let (first, second) = (continued(&world, 4000)?, continued(&world, 4001)?);
    if first != second {
        return Err("two empty pages of one read answered two provisional ends".to_owned());
    }
    opened(&mut world, 4002, &paged, &paging(100, first, 1))?;
    opened(&mut world, 4003, &paged, &paging(100, second, 2))?;
    let mut faults = Vec::new();
    let mut lists = |world: &World, when: &str, expected: &[(u32, std::ops::Range<i64>)]| {
        let answers = answers(world, expected.iter().map(|(watch, _)| *watch));
        for (watch, rows) in expected {
            let listed = answers.get(watch).and_then(numbered);
            if listed.as_deref() != Some(&rows.clone().collect::<Vec<_>>()) {
                faults.push(format!(
                    "{when}, page {watch} listed {} where it lists rows {} to {}",
                    serde_json::json!(listed),
                    rows.start,
                    rows.end
                ));
            }
        }
    };
    world.network(0, true)?;
    world.settle()?;
    lists(
        &world,
        "back online",
        &[(4000, 0..4), (4002, 4..12), (4001, 0..6), (4003, 6..12)],
    );
    opened(&mut world, 4004, &paged, &paging(8, Value::Null, 1))?;
    lists(
        &world,
        "beside a wider first page",
        &[(4004, 0..8), (4002, 8..12), (4003, 6..12)],
    );
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.driven
        .drive(vec![CoreInput::Unwatch { watch: 4004 }])?;
    world.settle()?;
    lists(
        &world,
        "once the wider first page closed",
        &[(4000, 0..4), (4002, 4..12), (4003, 6..12)],
    );
    world.socket.close();
    Ok(faults)
}

/// What ends the session a held list's pages were subscribed in, its application still running.
#[derive(Debug, Clone, Copy)]
enum Ends {
    /// The deployment's state is reset, so the device empties its store (docs/spec/sync/reset.md, Epoch).
    Reset,
    /// The store's engine reads corrupt bytes, so the core empties it (docs/spec/storage/end.md, Corrupt).
    Corrupt,
    /// The store's durable sync fails, so the core reopens it as it stands (docs/spec/storage/end.md, Sync).
    Unsynced,
    /// The host stops replicating and starts again.
    Stopped,
    /// The host stops replicating and starts again with another deployment answering, whose code reads no journal this one sealed (docs/spec/sync/reset.md, Foreign).
    Foreign,
    /// The application signs in as another user, whose partition the store moves to
    /// (docs/spec/sync/auth/partitions.yaml, Answered).
    Switched,
    /// The process ends, and a fresh one lists the pages offline from the copies its store keeps
    /// before it is online (docs/spec/queries/pagination.yaml, Complete).
    Relaunched(Wrote),
}

/// The last writer of the rows a relaunched device's pages list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrote {
    /// Another client.
    Another,
    /// The device itself, each write confirmed before its process ended.
    Confirmed,
    /// The device itself, its edit of a row of each page still unsent as its process ended.
    Unsent,
    /// Another client, the device's edit of a row of each page still unsent as its process ended.
    Edited,
    /// As [`Self::Edited`], the first page grown two rows past its 4 and its last the row edited, so
    /// the page's own 4 leave out that row and one unedited.
    Passed,
    /// As [`Self::Unsent`], the fresh process in reach from its start, its edits sent and unanswered
    /// until the pages stand.
    Unanswered,
}

impl Ends {
    /// The rows the device edited before its process ended, one of each page.
    const fn edited(self) -> Option<[i32; 3]> {
        match self {
            Self::Relaunched(Wrote::Unsent | Wrote::Edited | Wrote::Unanswered) => {
                Some([11, 15, 19])
            }
            Self::Relaunched(Wrote::Passed) => Some([13, 15, 19]),
            _ => None,
        }
    }

    /// How many rows more than one land in the first page before the end.
    const fn lead(self) -> i32 {
        if matches!(self, Self::Relaunched(Wrote::Passed)) {
            1
        } else {
            0
        }
    }
}

/// The moment of [`tiled`] before any edit.
const UNEDITED: &str = "before the end";

/// The row of the second page another client deletes while a relaunched device's process is ended, so
/// a page unpinned takes the next page's first in its place.
const GONE: i64 = 16;

/// The `n`s of the rows the pages list with the device's edit in them, in order.
fn edits(world: &World) -> Vec<i64> {
    HELD.iter()
        .filter_map(|watch| answer(world, *watch))
        .flat_map(|page| {
            let rows = page.get("page").and_then(Value::as_array);
            let edited = rows
                .into_iter()
                .flatten()
                .filter(|row| row.get("body").and_then(Value::as_str) == Some("edited"));
            edited.cloned().collect::<Vec<_>>()
        })
        .filter_map(|row| match row.get("n") {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the seed writes each row's `n` a small whole number"
            )]
            Some(Value::Float64(n)) => Some(*n as i64),
            _ => None,
        })
        .collect()
}

/// The watches holding [`tiled`]'s three pages, in order.
const HELD: [u32; 3] = [7000, 7001, 7002];

/// What `watch:seed` takes to write `count` rows from `from`.
fn seeding(from: i32, count: i32) -> serde_json::Value {
    serde_json::json!({ "run": RUN, "count": count, "bytes": 16, "from": from })
}

/// Writes rows 10 to 29 as `ends` has them written: by another client, or by the device itself.
fn sown(world: &mut World, ends: Ends) -> Result<(), String> {
    if matches!(
        ends,
        Ends::Relaunched(Wrote::Another | Wrote::Edited | Wrote::Passed)
    ) {
        world.socket.write("watch:seed", &seeding(10, 20))?;
    } else {
        world.loaded(
            0,
            CallKind::Mutation,
            "watch:seed",
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("count", Value::Float64(20.0)),
                ("bytes", Value::Float64(16.0)),
                ("from", Value::Float64(10.0)),
            ]),
        )?;
    }
    Ok(())
}

/// Opens [`HELD`]'s pages of 4, each at the end of the one before.
fn paged_through(world: &mut World) -> Result<(), String> {
    let listed = Listed::Watched { filtered: false };
    let mut start = Value::Null;
    for watch in HELD {
        opened(world, watch, &listed, &paging(4, start, 1))?;
        start = continued(world, watch)?;
    }
    Ok(())
}

/// Ends the session as `ends` says, row 8 landing meanwhile, and [`GONE`] deleted while a process is
/// ended, and begins the next, `stands` hearing
/// each moment between that the pages must tile, and the row the first then starts at.
fn end(
    world: &mut World,
    ends: Ends,
    stands: &mut dyn FnMut(&World, &str, i64),
) -> Result<(), String> {
    let device = driven(world)?;
    match ends {
        Ends::Reset | Ends::Switched | Ends::Relaunched(_) => {}
        Ends::Corrupt => device.corrupted(),
        Ends::Unsynced => device.unsynced(),
        Ends::Stopped | Ends::Foreign => device.replicate(false)?,
    }
    world
        .socket
        .write("watch:seed", &seeding(8 - ends.lead(), 1))?;
    if matches!(ends, Ends::Relaunched(_)) {
        let gone = serde_json::json!({ "run": RUN, "n": GONE });
        world.socket.write("watch:drop", &gone)?;
    }
    match ends {
        Ends::Reset => world.socket.rotate()?,
        Ends::Corrupt | Ends::Unsynced => driven(world)?.drive(Vec::new())?,
        Ends::Stopped => driven(world)?.replicate(true)?,
        Ends::Foreign => {
            world.socket.rename("another")?;
            driven(world)?.replicate(true)?;
        }
        Ends::Switched => switch(world, "bob")?,
        Ends::Relaunched(wrote) => {
            if let Some(edited) = ends.edited() {
                world.network(0, false)?;
                for n in edited {
                    let edit = object(&[
                        ("run", Value::String(RUN.to_owned())),
                        ("n", Value::Float64(f64::from(n))),
                        ("body", Value::String("edited".to_owned())),
                    ]);
                    world.loaded(0, CallKind::Mutation, "watch:bump", &edit)?;
                }
                stands(world, "edited out of reach", 9);
            }
            if wrote == Wrote::Unanswered {
                world.socket.withhold("watch:bump");
                world.restart_between(0, true, &|_| Ok(()))?;
                paged_through(world)?;
                world.settle()?;
                stands(world, "relaunched in reach", 8);
                let peer = world.peers.first_mut().ok_or("no device")?;
                world.socket.seat(peer.session);
                world.socket.unwithhold(&mut peer.driven)?;
            } else {
                world.restart_between(0, false, &|_| Ok(()))?;
                paged_through(world)?;
                stands(world, "relaunched offline", 9);
                world.network(0, true)?;
            }
        }
    }
    Ok(())
}

/// Three pages of 4 of `watch:paged`, each started at the end of the one before and held as
/// `usePaginatedQuery` holds them, over a run of 20 rows; one row lands before the first page's
/// rows, and another while the session ends as each of [`Ends`]: a fault where the pages then do
/// not list the run's rows in order, once each, each page to the end it answered first, save a first
/// page met by another deployment, which opens as a new list's does, or where the
/// first page, closed while replicating and then while stopped before a reset empties the store,
/// keeps that end once a new list opens it (docs/spec/queries/pagination.yaml, Journal).
fn tiled(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let whole = Listed::Watched { filtered: false };
    let reopened = |world: &mut World| opened(world, HELD[0], &whole, &paging(4, Value::Null, 1));
    let mut faults = Vec::new();
    for ends in [
        Ends::Reset,
        Ends::Corrupt,
        Ends::Unsynced,
        Ends::Stopped,
        Ends::Foreign,
        Ends::Switched,
        Ends::Relaunched(Wrote::Another),
        Ends::Relaunched(Wrote::Confirmed),
        Ends::Relaunched(Wrote::Unsent),
        Ends::Relaunched(Wrote::Edited),
        Ends::Relaunched(Wrote::Passed),
        Ends::Relaunched(Wrote::Unanswered),
    ] {
        let mut world = alone(pack, program, "bench", &dir.join(format!("tiled-{ends:?}")))?;
        world.peers.first_mut().ok_or("no device")?.driven.published = Some(Vec::new());
        sown(&mut world, ends)?;
        world.settle()?;
        paged_through(&mut world)?;
        world
            .socket
            .write("watch:seed", &seeding(9 - ends.lead(), 1 + ends.lead()))?;
        world.settle()?;
        let mut lists = |world: &World, when: &str, expected: [std::ops::Range<i64>; 3]| {
            let heard = expected.first().is_some_and(|first| first.start < 9);
            let gone = heard && matches!(ends, Ends::Relaunched(_));
            let lead = i64::from(ends.lead());
            let expected = expected.map(|page| {
                let end = if page.end < 14 {
                    page.end - lead
                } else {
                    page.end
                };
                let start = if page.start < 14 {
                    page.start - lead
                } else {
                    page.start
                };
                (start..end)
                    .filter(|n| !(gone && *n == GONE))
                    .collect::<Vec<i64>>()
            });
            let listed = HELD.map(|watch| numbers(world, watch).unwrap_or_default());
            let edited: Vec<i64> = ends
                .edited()
                .into_iter()
                .flatten()
                .map(i64::from)
                .filter(|n| expected.iter().any(|page| page.contains(n)))
                .collect();
            if listed != expected {
                faults.push(format!("{ends:?}: {when}, the pages listed {listed:?}"));
            }
            let shown = edits(world);
            if when != UNEDITED && shown != edited {
                faults.push(format!(
                    "{ends:?}: {when}, the pages showed the edits of {shown:?}, not {edited:?}"
                ));
            }
        };
        lists(&world, UNEDITED, [9..14, 14..18, 18..22]);
        end(&mut world, ends, &mut |world, when, first| {
            lists(world, when, [first..14, 14..18, 18..22]);
        })?;
        world.settle()?;
        let first = if matches!(ends, Ends::Foreign) {
            8..12
        } else {
            8..14
        };
        lists(&world, "after it", [first, 14..18, 18..22]);
        driven(&mut world)?.drive(vec![CoreInput::Unwatch { watch: HELD[0] }])?;
        world.settle()?;
        reopened(&mut world)?;
        lists(
            &world,
            "its first page closed and opened again",
            [8..12, 14..18, 18..22],
        );
        let device = driven(&mut world)?;
        device.replicate(false)?;
        device.drive(vec![CoreInput::Unwatch { watch: HELD[0] }])?;
        world
            .socket
            .write("watch:seed", &seeding(7 - ends.lead(), 1))?;
        world.socket.rotate()?;
        driven(&mut world)?.replicate(true)?;
        world.settle()?;
        reopened(&mut world)?;
        lists(
            &world,
            "its first page closed while replication was stopped before a reset and opened again",
            [7..11, 14..18, 18..22],
        );
        world.socket.close();
    }
    Ok(faults)
}

/// A page of 4 pinned past its 4 by a row landing in it, whose journal the deployment can read no
/// more once its process ended, relaunched twice: a fault where the second process sends the
/// journal the deployment refused the first again, so the page answers no row
/// (docs/spec/queries/pagination.yaml, Journal).
fn resealed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("resealed"))?;
    driven(&mut world)?.published = Some(Vec::new());
    let seed = |from: i32, count: i32| serde_json::json!({ "run": RUN, "count": count, "bytes": 16, "from": from });
    world.socket.write("watch:seed", &seed(1, 8))?;
    let whole = Listed::Watched { filtered: false };
    let page = paging(4, Value::Null, 1);
    opened(&mut world, 7300, &whole, &page)?;
    world.socket.write("watch:seed", &seed(0, 1))?;
    world.settle()?;
    let mut faults = Vec::new();
    let pinned = numbers(&world, 7300);
    if pinned.as_deref() != Some(&[0, 1, 2, 3, 4]) {
        faults.push(format!(
            "the page listed {pinned:?} before its process ended"
        ));
    }
    world.socket.reseal()?;
    for _ in 0..2 {
        world.restart_between(0, true, &|_| Ok(()))?;
        opened(&mut world, 7300, &whole, &page)?;
    }
    let listed = numbers(&world, 7300);
    if listed.as_deref() != Some(&[0, 1, 2, 3]) {
        faults.push(format!(
            "relaunched once more after its journal was refused, the page listed {listed:?}, where it opens unpinned"
        ));
    }
    world.socket.close();
    Ok(faults)
}

/// Signs the device's application in as `user`.
fn switch(world: &mut World, user: &str) -> Result<(), String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.token = token(user);
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Auth {
        call,
        provider: peer.provider,
        source: true,
        fresh: true,
    }])
}

/// The first subscription to `path` the device sends as `end` runs, as text: of the session it then
/// connects, where it connects one.
fn subscribed(
    world: &mut World,
    path: &str,
    end: &dyn Fn(&mut World) -> Result<(), String>,
) -> Result<String, String> {
    world.socket.heard = Some(Vec::new());
    world.socket.hearing = Some(world.peers.first().ok_or("no device")?.session);
    end(world)?;
    world.settle()?;
    world.socket.hearing = None;
    let frames: Vec<serde_json::Value> = world
        .socket
        .heard
        .take()
        .unwrap_or_default()
        .iter()
        .filter_map(|text| serde_json::from_str(text).ok())
        .collect();
    let connected = frames.iter().position(|frame| frame["type"] == "Connect");
    frames
        .iter()
        .skip(connected.unwrap_or_default())
        .filter(|frame| frame["type"] == "ModifyQuerySet")
        .flat_map(|frame| {
            frame["modifications"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|change| change.to_string())
        .find(|change| change.contains(path))
        .ok_or_else(|| format!("the device never subscribed to {path} again"))
}

/// A page of `watch:heads`, whose rows name their `n` alone and so are withheld, over rows another
/// watch holds whole, while replication stops and starts and then while the application signs in as
/// another user: a fault unless the page's first open after the one names the digest its run took
/// and after the other names no digest and no slot, that digest being of rows the user before was
/// disclosed (docs/spec/sync/pages.yaml, Unreturned; docs/spec/sync/auth/partitions.yaml, Session).
fn switched(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("switched"))?;
    driven(&mut world)?.published = Some(Vec::new());
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 12, "bytes": 16, "from": 0 }),
    )?;
    let whole = Listed::Watched { filtered: false };
    opened(&mut world, 7100, &whole, &paging(100, Value::Null, 1))?;
    opened(&mut world, 7101, &Listed::Heads, &paging(4, Value::Null, 2))?;
    let mut faults = Vec::new();
    let kept = subscribed(&mut world, "watch:heads", &|world| {
        driven(world)?.replicate(false)?;
        driven(world)?.replicate(true)
    })?;
    if !kept.contains("\"withheld\"") {
        faults.push(format!(
            "replication started again, the page opened with no digest: {kept}"
        ));
    }
    let crossed = subscribed(&mut world, "watch:heads", &|world| switch(world, "bob"))?;
    if crossed.contains("\"withheld\"") || crossed.contains("\"slot\"") {
        faults.push(format!(
            "signed in as another user, the page opened with the digest of the user before: {crossed}"
        ));
    }
    let listed = numbers(&world, 7101);
    if listed.as_deref() != Some(&[0, 1, 2, 3]) {
        faults.push(format!(
            "signed in as another user, the page listed {listed:?}"
        ));
    }
    world.socket.close();
    Ok(faults)
}

/// A done page of 4 over 3 rows, which grows with the rows landing past it, closed while its session
/// lives and opened again as a new list opens it: a fault unless it subscribes with no journal and
/// then ends at its 4 (docs/spec/queries/pagination.yaml, Journal).
fn closed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("closed"))?;
    driven(&mut world)?.published = Some(Vec::new());
    let seed = |from: i32, count: i32| serde_json::json!({ "run": RUN, "count": count, "bytes": 16, "from": from });
    world.socket.write("watch:seed", &seed(0, 3))?;
    let whole = Listed::Watched { filtered: false };
    let page = paging(4, Value::Null, 1);
    opened(&mut world, 7200, &whole, &page)?;
    world.socket.write("watch:seed", &seed(3, 4))?;
    world.settle()?;
    let grown = numbers(&world, 7200);
    driven(&mut world)?.drive(vec![CoreInput::Unwatch { watch: 7200 }])?;
    world.settle()?;
    let sent = subscribed(&mut world, "watch:paged", &|world| {
        opened(world, 7201, &whole, &page)
    })?;
    let again = numbers(&world, 7201);
    world.socket.close();
    if sent.contains("\"journal\"") {
        return Ok(vec![format!(
            "a page closed and opened again subscribed with the journal it closed with: {sent}"
        )]);
    }
    if grown.as_deref() == Some(&[0, 1, 2, 3, 4, 5, 6]) && again.as_deref() == Some(&[0, 1, 2, 3]) {
        return Ok(Vec::new());
    }
    Ok(vec![format!(
        "a done page listed {grown:?} grown and {again:?} closed and opened again, where it lists rows 0 to 6 and then 0 to 3"
    )])
}

/// A page of `watch:heads`, whose rows name their `n` alone and so are withheld, over a run of 12
/// rows another watch holds whole; the page chained from it offline at its provisional end; back
/// online, a page of another list starting at the end its copy landed and one asked to end there
/// by its `endCursor`; and then one more starting there: a fault unless all four run again as that
/// page pins its own (docs/spec/sync/pages.yaml, Stand).
fn withheld(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("withheld"))?;
    world.peers.first_mut().ok_or("no device")?.driven.published = Some(Vec::new());
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 12, "bytes": 16, "from": 0 }),
    )?;
    world.network(0, false)?;
    opened(&mut world, 5000, &Listed::Heads, &paging(4, Value::Null, 1))?;
    let end = continued(&world, 5000)?;
    opened(&mut world, 5001, &Listed::Heads, &paging(3, end, 1))?;
    world.network(0, true)?;
    world.settle()?;
    let whole = Listed::Watched { filtered: false };
    opened(&mut world, 5003, &whole, &paging(100, Value::Null, 3))?;
    let end = continued(&world, 5000)?;
    opened(&mut world, 5004, &Listed::Heads, &paging(5, end.clone(), 4))?;
    let [items, start, list] = paging(4, Value::Null, 5);
    let half = [items, start, ("endCursor", end.clone()), list];
    opened(&mut world, 5005, &Listed::Heads, &half)?;
    let peer = world.peers.first().ok_or("no device")?;
    let before = peer.driven.core.watch_causes().len();
    opened(&mut world, 5002, &Listed::Heads, &paging(2, end, 2))?;
    let core = &world.peers.first().ok_or("no device")?.driven.core;
    let again: Vec<Option<u32>> = core
        .watch_causes()
        .iter()
        .skip(before)
        .filter(|(_, cause)| matches!(cause, kernel::Queued::Bounded))
        .map(|(watch, _)| Some(*watch))
        .collect();
    let mut faults = Vec::new();
    for (at, page) in [
        (5000, "ending"),
        (5001, "chained"),
        (5004, "starting"),
        (5005, "asked to end"),
    ] {
        if !again.contains(&core.watch_of(at)) {
            faults.push(format!(
                "the page {page} at a withheld row did not run again as another page starting there pinned"
            ));
        }
    }
    for (at, rows) in [
        (5000, 0..4),
        (5001, 4..7),
        (5002, 4..6),
        (5004, 4..9),
        (5005, 0..4),
    ] {
        let listed = numbers(&world, at);
        if listed.as_deref() != Some(&rows.collect::<Vec<_>>()) {
            faults.push(format!(
                "page {at} about a withheld row listed {}",
                serde_json::json!(listed)
            ));
        }
    }
    world.socket.close();
    Ok(faults)
}

/// A page of `watch:brief` ending on a row it withholds past the ones it carries, and the page
/// starting there, over a run of 12 rows another watch holds whole; another device then moves that row past the second page's end,
/// and offline this one inserts a row into the second page, so it runs there again: a fault unless
/// it lists that row among its own, starting where it did, for the row's key is past the end of a page starting at that cursor
/// (docs/spec/sync/pages.yaml, Stand).
fn passed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("passed"))?;
    driven(&mut world)?.published = Some(Vec::new());
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 12, "bytes": 16, "from": 0 }),
    )?;
    world.socket.write(
        "watch:bump",
        &serde_json::json!({ "run": RUN, "n": 3, "body": "hidden" }),
    )?;
    world.settle()?;
    let whole = Listed::Watched { filtered: false };
    opened(&mut world, 6000, &whole, &paging(100, Value::Null, 1))?;
    opened(&mut world, 6001, &Listed::Brief, &paging(4, Value::Null, 2))?;
    let end = continued(&world, 6001)?;
    opened(&mut world, 6002, &Listed::Brief, &paging(3, end, 2))?;
    world.socket.write(
        "watch:move",
        &serde_json::json!({ "run": RUN, "n": 3, "into": RUN, "to": 20 }),
    )?;
    world.settle()?;
    let mut faults = Vec::new();
    let mut lists = |world: &World, when: &str, expected: &[i64]| {
        let listed = numbers(world, 6002);
        if listed.as_deref() != Some(expected) {
            faults.push(format!(
                "{when}, the page starting at a withheld row moved past its end listed {} where it lists {expected:?}",
                serde_json::json!(listed)
            ));
        }
    };
    lists(&world, "online", &[4, 5, 6]);
    world.network(0, false)?;
    world.loaded(
        0,
        CallKind::Mutation,
        "watch:seed",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(16.0)),
            ("from", Value::Float64(5.5)),
        ]),
    )?;
    world.settle()?;
    lists(&world, "offline after its insert", &[4, 5, 5, 6]);
    world.socket.close();
    Ok(faults)
}

/// A text naming a row another device inserted by its hosted id, held before this device holds
/// the row, and then the row: a fault unless the answer names it by the hosted id first and by the
/// id its row is filed under last, though its run reads nothing of the row
/// (docs/spec/runtime/dispatch.yaml, Localized).
fn localized(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("localized"))?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("localized-bob"))?);
    bob.token = token("bob");
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    driven(&mut world)?.published = Some(Vec::new());
    let one = [
        ("run", Value::String(RUN.to_owned())),
        ("count", Value::Float64(1.0)),
        ("bytes", Value::Float64(16.0)),
    ];
    world.loaded(1, CallKind::Mutation, "watch:seed", &object(&one))?;
    world.settle()?;
    let hosted = world
        .socket
        .rows("watch")?
        .first()
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the other device's row never landed")?;
    let naming = "naming";
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": naming, "count": 1, "bytes": 16 }),
    )?;
    world.socket.write(
        "watch:bump",
        &serde_json::json!({ "run": naming, "n": 0, "body": hosted }),
    )?;
    let body = request(
        CallKind::Query,
        "watch:body",
        &object(&[
            ("run", Value::String(naming.to_owned())),
            ("n", Value::Float64(0.0)),
        ]),
    );
    let input = held(&world, 6100, body)?;
    driven(&mut world)?.drive(vec![input])?;
    world.settle()?;
    let before = answer(&world, 6100);
    let whole = Listed::Watched { filtered: false };
    opened(&mut world, 6101, &whole, &paging(100, Value::Null, 1))?;
    let filed = answer(&world, 6101)
        .and_then(|page| ids(&page).first().cloned())
        .ok_or("the other device's row never listed")?;
    let after = answer(&world, 6100);
    world.socket.close();
    let mut faults = Vec::new();
    if filed == hosted || before != Some(Value::String(hosted.clone())) {
        faults.push(format!(
            "before its row landed, filed as {filed}, the id {hosted} answered {before:?}"
        ));
    }
    if after != Some(Value::String(filed.clone())) {
        faults.push(format!(
            "once its row landed the id {hosted} answered {after:?}, where the row is filed as {filed}"
        ));
    }
    Ok(faults)
}

/// A page whose call names a second cursor beside its own, over a run whose rows another watch
/// holds: a fault when the device asks the deployment for it, for no one cursor is the start its
/// pages are named by, or when it lists other rows than its own page's
/// (docs/spec/runtime/dispatch.yaml, Formed).
fn beside(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("beside"))?;
    driven(&mut world)?.published = Some(Vec::new());
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 12, "bytes": 16, "from": 0 }),
    )?;
    world.settle()?;
    let whole = Listed::Watched { filtered: false };
    opened(&mut world, 6200, &whole, &paging(100, Value::Null, 1))?;
    opened(&mut world, 6201, &whole, &paging(4, Value::Null, 2))?;
    opened(&mut world, 6202, &whole, &paging(6, Value::Null, 3))?;
    let (first, second) = (continued(&world, 6201)?, continued(&world, 6202)?);
    modified(&mut world.socket);
    let two = request(
        CallKind::Query,
        "watch:beside",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("paginationOpts", object(&paging(3, first, 4))),
            ("beside", object(&paging(3, second, 4))),
        ]),
    );
    let input = held(&world, 6203, two)?;
    driven(&mut world)?.drive(vec![input])?;
    world.settle()?;
    let asked = modified(&mut world.socket);
    let listed = numbers(&world, 6203);
    world.socket.close();
    if asked == 0 && listed.as_deref() == Some(&[4, 5, 6]) {
        return Ok(Vec::new());
    }
    Ok(vec![format!(
        "a call naming two cursors changed the query set {asked} times and listed {}, where it asks nothing and lists its own page's rows 4 to 7",
        serde_json::json!(listed)
    )])
}

/// A page's one subscriber leaving in the step another of the same call joins, and then that one
/// leaving too: a fault when the first changes the device's query set or answers its new
/// subscriber anything but the page, or when the second does not leave the set
/// (docs/spec/runtime/dispatch.yaml, Scoped).
fn reformed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("reformed"))?;
    driven(&mut world)?.published = Some(Vec::new());
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 12, "bytes": 16, "from": 0 }),
    )?;
    world.settle()?;
    let whole = Listed::Watched { filtered: false };
    let page = paging(4, Value::Null, 1);
    opened(&mut world, 6300, &whole, &page)?;
    modified(&mut world.socket);
    let joined = held(&world, 6301, whole.request(object(&page)))?;
    let before = driven(&mut world)?.core.watch_of(6300);
    driven(&mut world)?.drive(vec![CoreInput::Unwatch { watch: 6300 }, joined])?;
    world.settle()?;
    let after = driven(&mut world)?.core.watch_of(6301);
    let reformed = modified(&mut world.socket);
    let listed = numbers(&world, 6301);
    driven(&mut world)?.drive(vec![CoreInput::Unwatch { watch: 6301 }])?;
    world.settle()?;
    let left = modified(&mut world.socket);
    world.socket.close();
    let mut faults = Vec::new();
    if before == after {
        faults.push(format!(
            "the call a subscriber left and another joined in one step stayed watch {before:?}, so its subscription was never released"
        ));
    }
    if reformed != 0 || listed.as_deref() != Some(&[0, 1, 2, 3]) {
        faults.push(format!(
            "a page released and held again in one step changed the query set {reformed} times and listed {}, where it changes nothing and lists rows 0 to 4",
            serde_json::json!(listed)
        ));
    }
    if left != 1 {
        faults.push(format!(
            "the page's last subscriber leaving changed the query set {left} times, where it leaves it once"
        ));
    }
    Ok(faults)
}

/// Two calls apart only in the device's own `endCursor` each names, the second held in the step the
/// first leaves: a fault unless the page opens again at the second's end, for both ask one page of
/// the deployment and its end pin alone moved (docs/spec/runtime/dispatch.yaml, Scoped;
/// docs/spec/queries/pagination.yaml, Repin).
fn repinned(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("repinned"))?;
    driven(&mut world)?.published = Some(Vec::new());
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 12, "bytes": 16, "from": 0 }),
    )?;
    world.settle()?;
    let whole = Listed::Watched { filtered: false };
    // Every row held by a query that is no page, so offline each page answers its own run's end.
    let rows = request(
        CallKind::Query,
        "watch:gated",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("lo", Value::Float64(0.0)),
            ("hi", Value::Float64(12.0)),
        ]),
    );
    let input = held(&world, 6400, rows)?;
    driven(&mut world)?.drive(vec![input])?;
    world.settle()?;
    world.network(0, false)?;
    opened(&mut world, 6401, &whole, &paging(4, Value::Null, 2))?;
    opened(&mut world, 6402, &whole, &paging(7, Value::Null, 3))?;
    let (near, far) = (continued(&world, 6401)?, continued(&world, 6402)?);
    if near == far {
        return Err("two offline pages of 4 and 7 rows ended at one cursor".to_owned());
    }
    driven(&mut world)?.drive(vec![
        CoreInput::Unwatch { watch: 6401 },
        CoreInput::Unwatch { watch: 6402 },
    ])?;
    world.network(0, true)?;
    world.settle()?;
    let ending = |end: Value| {
        let [items, start, list] = paging(5, Value::Null, 4);
        [items, start, ("endCursor", end), list]
    };
    opened(&mut world, 6403, &whole, &ending(near))?;
    modified(&mut world.socket);
    let joined = held(&world, 6404, whole.request(object(&ending(far))))?;
    driven(&mut world)?.drive(vec![CoreInput::Unwatch { watch: 6403 }, joined])?;
    world.settle()?;
    let moved = modified(&mut world.socket);
    world.socket.close();
    if moved == 1 {
        return Ok(Vec::new());
    }
    Ok(vec![format!(
        "a page held in the step another of its start left, its end pin alone moved, changed the query set {moved} times, where it opens again once"
    )])
}

/// Pages of 10 of a device-only table's 40 rows and of 2, uncut and past three quarters of a read
/// limit, cut by one and under none, each by a handler that returns its read's whole answer and by
/// one that leaves `pageStatus` and `splitCursor` out, in a watch of a hosted subscriber and of one
/// that is not: a fault where a page's first answer names another pair than its read scanned, a
/// field the handler left out absent where the pair names none
/// (docs/spec/queries/pagination.yaml, Split; docs/spec/runtime/client.yaml, Scanned).
fn omitted(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("omitted"))?;
    driven(&mut world)?.published = Some(Vec::new());
    world.loaded(
        0,
        CallKind::Mutation,
        "local/shapes:insert",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("from", Value::Float64(0.0)),
            ("count", Value::Float64(40.0)),
            ("bytes", Value::Float64(16.0)),
        ]),
    )?;
    let mut faults = Vec::new();
    let mut watch = 6500;
    for (items, limit, status, splits) in [
        (10, Some(12.0), Some("SplitRecommended"), true),
        (10, Some(5.0), Some("SplitRequired"), true),
        (10, None, None, true),
        (2, None, None, false),
    ] {
        for hosted in [true, false] {
            for name in ["local/shapes:page", "local/shapes:omitted"] {
                watch += 1;
                let mut opts = paging(items, Value::Null, watch).to_vec();
                opts.extend(limit.map(|limit| ("maximumRowsRead", Value::Float64(limit))));
                let provider = world.peers.first().ok_or("no device")?.provider;
                let from = published(&world);
                driven(&mut world)?.drive(vec![CoreInput::Watch {
                    watch,
                    provider,
                    request: request(
                        CallKind::Query,
                        name,
                        &object(&[
                            ("run", Value::String(RUN.to_owned())),
                            ("paginationOpts", object(&opts)),
                        ]),
                    ),
                    hosted,
                }])?;
                world.settle()?;
                let first = first(&world, from, watch)
                    .ok_or_else(|| format!("{name} of {items} answered nothing"))?;
                let field = |name: &str| match first.get(name) {
                    Some(Value::String(text)) => Ok(Some(text.as_str())),
                    Some(Value::Null) => Err("null"),
                    Some(_) => Err("neither a string nor null"),
                    None => Err("absent"),
                };
                let none = if name == "local/shapes:page" {
                    "null"
                } else {
                    "absent"
                };
                let (marked, split) = (field("pageStatus"), field("splitCursor"));
                if marked != status.ok_or(none).map(Some)
                    || if splits {
                        split.is_err()
                    } else {
                        split != Err(none)
                    }
                {
                    faults.push(format!(
                        "{name}'s page of {items} under a read limit of {limit:?}, hosted {hosted}, answered pageStatus {marked:?} and splitCursor {split:?}, where its read scanned {status:?} and {} middle row",
                        if splits { "a" } else { "no" }
                    ));
                }
            }
        }
    }
    world.socket.close();
    Ok(faults)
}

/// The answers the device published so far.
fn published(world: &World) -> usize {
    world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .map_or(0, Vec::len)
}

/// `watch`'s first answer past the `from` published.
fn first(world: &World, from: usize, watch: u32) -> Option<Value> {
    world
        .peers
        .first()?
        .driven
        .published
        .as_ref()?
        .iter()
        .skip(from)
        .filter(|publication| publication.subscribers.contains(&watch))
        .find_map(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
}

/// A done page of two rows, whose copy names no split, landed for one holder and opened by a second,
/// so its first run answers beside the copy: a fault unless it runs and answers, its
/// value decoded no more than once a run (docs/spec/runtime/dispatch.yaml, Served).
fn decoded(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("decoded"))?;
    driven(&mut world)?.published = Some(Vec::new());
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 2, "bytes": 16, "from": 0 }),
    )?;
    world.settle()?;
    let whole = Listed::Watched { filtered: false };
    opened(&mut world, 6600, &whole, &paging(100, Value::Null, 1))?;
    let count = |world: &mut World| -> Result<(u64, u64), String> {
        Ok((
            kernel::DECODED.load(std::sync::atomic::Ordering::Relaxed),
            driven(world)?.core.watch_runs(),
        ))
    };
    let before = count(&mut world)?;
    opened(&mut world, 6601, &whole, &paging(100, Value::Null, 2))?;
    let after = count(&mut world)?;
    let listed = numbers(&world, 6601);
    world.socket.close();
    let (decodes, runs) = (after.0 - before.0, after.1 - before.1);
    if listed.as_deref() == Some(&[0, 1]) && runs > 0 && decodes <= runs {
        return Ok(Vec::new());
    }
    Ok(vec![format!(
        "a second holder of a landed page listed {} and decoded its runs' values {decodes} times over {runs} runs, where it lists rows 0 and 1 over a run and decodes a run's value at most once",
        serde_json::json!(listed)
    )])
}

/// A list's first page of 100 and the one after it, whose copies name a split, each opened on a
/// device that holds none of its rows, then the first opened again offline over the copy the store
/// holds, which ends where the device's own run does: a fault unless each lists its 100 rows by one
/// run (docs/spec/queries/watches.yaml, Kept; docs/spec/runtime/dispatch.yaml, Pinned;
/// docs/spec/queries/pagination.yaml, Halved).
fn once(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("once"))?;
    driven(&mut world)?.published = Some(Vec::new());
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 250, "bytes": 16, "from": 0 }),
    )?;
    world.settle()?;
    let whole = Listed::Watched { filtered: false };
    let mut faults = Vec::new();
    let mut ran = |world: &mut World, watch: u32, start: i64, cursor: Value| {
        let before = driven(world)?.core.watch_runs();
        opened(world, watch, &whole, &paging(100, cursor, 1))?;
        let runs = driven(world)?.core.watch_runs() - before;
        let page = answer(world, watch).ok_or("a page never answered")?;
        let split = matches!(page.get("splitCursor"), Some(Value::String(_)));
        let listed = numbered(&page).unwrap_or_default();
        if runs != 1 || !split || !listed.iter().copied().eq(start..start + 100) {
            faults.push(format!(
                "a page from row {start} opened as watch {watch} listed {} rows by {runs} runs and named a split: {split}, where one run lists its 100 and names the copy's",
                listed.len()
            ));
        }
        Ok::<_, String>(())
    };
    ran(&mut world, 6700, 0, Value::Null)?;
    let end = continued(&world, 6700)?;
    ran(&mut world, 6701, 100, end)?;
    driven(&mut world)?.drive(vec![CoreInput::Unwatch { watch: 6700 }])?;
    world.settle()?;
    world.network(0, false)?;
    ran(&mut world, 6702, 0, Value::Null)?;
    world.socket.close();
    Ok(faults)
}

/// `watch:marked`'s first page, opened online while the run has no mark row, then again offline once
/// the device inserted one, which the handler reads and returns nothing of: a fault unless it answers
/// the run marked, for the pin the copy gives stands where the run ended and still leaves the write to
/// show (docs/spec/runtime/dispatch.yaml, Pinned; docs/spec/queries/watches.yaml, `OwnWrites`).
fn marked(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = alone(pack, program, "bench", &dir.join("marked"))?;
    driven(&mut world)?.published = Some(Vec::new());
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": RUN, "count": 250, "bytes": 16, "from": 0 }),
    )?;
    world.settle()?;
    opened(
        &mut world,
        6800,
        &Listed::Marked,
        &paging(100, Value::Null, 1),
    )?;
    let end = continued(&world, 6800)?;
    opened(&mut world, 6801, &Listed::Marked, &paging(100, end, 1))?;
    driven(&mut world)?.drive(vec![CoreInput::Unwatch { watch: 6800 }])?;
    world.settle()?;
    world.network(0, false)?;
    world.loaded(
        0,
        CallKind::Mutation,
        "watch:seed",
        &object(&[
            ("run", Value::String(format!("{RUN}:mark"))),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(16.0)),
        ]),
    )?;
    opened(
        &mut world,
        6802,
        &Listed::Marked,
        &paging(100, Value::Null, 1),
    )?;
    let page = answer(&world, 6802).ok_or("the page never answered offline")?;
    let listed = numbered(&page).unwrap_or_default().len();
    let shown = page.get("marked").cloned();
    world.socket.close();
    Ok(if listed == 100 && shown == Some(Value::Boolean(true)) {
        Vec::new()
    } else {
        vec![format!(
            "a page reopened offline over its copy listed {listed} rows and answered marked {shown:?}, where the device inserted the mark row its run reads"
        )]
    })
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

/// A done page of the whole space held once, then a second time once its copy landed, then a
/// pinned at the first answer's end, held late beside a pending edit of its first row: the
/// `splitCursor` the first and the second answer, and each the third published.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: three holders of one page and the pending edit beside the last"
)]
fn late(pack: &str, program: &str, dir: &Path) -> Result<(Value, Value, Vec<Value>), String> {
    let mut world = alone(pack, program, "notes", &dir.join("grown-late"))?;
    let (space, _) = seeded(&mut world, SEEDED)?;
    world.peers.first_mut().ok_or("no device")?.driven.published = Some(Vec::new());
    let provider = world.peers.first().ok_or("no device")?.provider;
    let opts = object(&[
        ("numItems", Value::Float64(2_000.0)),
        ("cursor", Value::Null),
    ]);
    // The late holder asks through no provider, so the kernel opens it a watch apart from the
    // first's that holds the same hosted subscription, as a second tab's does.
    let split = |watch: u32, provider: u32, world: &mut World| -> Result<Value, String> {
        world
            .peers
            .first_mut()
            .ok_or("no device")?
            .driven
            .drive(vec![CoreInput::Watch {
                watch,
                provider,
                request: request(
                    CallKind::Query,
                    "pages:list",
                    &object(&[("space", space.clone()), ("paginationOpts", opts.clone())]),
                ),
                hosted: true,
            }])?;
        world.settle()?;
        let answered = answer(world, watch).ok_or("a holder never answered")?;
        if answered.get("isDone") != Some(&Value::Boolean(true)) {
            return Err("the page of the whole space answered not done".to_owned());
        }
        Ok(answered.get("splitCursor").cloned().unwrap_or(Value::Null))
    };
    let first = split(1000, provider, &mut world)?;
    let second = split(1001, 0, &mut world)?;
    let answered = answer(&world, 1000).ok_or("the first holder never answered")?;
    let (Some(end @ Value::String(_)), Some(Value::Array(rows))) =
        (answered.get("continueCursor"), answered.get("page"))
    else {
        return Err("the first holder answered no end or no page".to_owned());
    };
    let row = rows
        .first()
        .and_then(|row| row.get("_id"))
        .cloned()
        .ok_or("the first holder listed no row")?;
    let pinned_at = |watch: u32, provider: u32| CoreInput::Watch {
        watch,
        provider,
        request: request(
            CallKind::Query,
            "pages:list",
            &object(&[
                ("space", space.clone()),
                (
                    "paginationOpts",
                    object(&[
                        ("numItems", Value::Float64(2_000.0)),
                        ("cursor", Value::Null),
                        ("endCursor", end.clone()),
                    ]),
                ),
            ]),
        ),
        hosted: true,
    };
    // The pinned page's copy lands for a first holder, so the late one's key is current when it opens.
    world
        .peers
        .first_mut()
        .ok_or("no device")?
        .driven
        .drive(vec![pinned_at(1002, provider)])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let call = peer.driven.next_call();
    let from = peer.driven.published.as_ref().map_or(0, Vec::len);
    peer.driven.drive(vec![
        CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "pages:editTitle",
                &object(&[
                    ("space", space.clone()),
                    ("id", row),
                    ("title", Value::String("Edited".to_owned())),
                ]),
            ),
        },
        pinned_at(1003, 0),
    ])?;
    world.settle()?;
    let pinned = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flatten()
        .skip(from)
        .filter(|publication| publication.subscribers.contains(&1003))
        .filter_map(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
        .map(|value| value.get("splitCursor").cloned().unwrap_or(Value::Null))
        .collect();
    world.socket.close();
    Ok((first, second, pinned))
}

/// A `watch:paged` page of 64 whose read limit of 50 rows ends it first: Convex's `paginate`
/// answers it `SplitRequired` with a `splitCursor` from the one read, so the hook splits it and
/// lists none of its rows meanwhile (convex-js `use_paginated_query.ts`). A fault when its copy, or
/// an answer the device runs over the copy and a pending edit of one of its rows, names another
/// `pageStatus` or no `splitCursor` while the device is offline.
fn required(world: &mut World) -> Result<Option<String>, String> {
    let paged = Listed::Watched { filtered: false };
    opened(
        world,
        4000,
        &paged,
        &[
            ("numItems", Value::Float64(f64::from(PAGE))),
            ("cursor", Value::Null),
            ("maximumRowsRead", Value::Float64(50.0)),
        ],
    )?;
    let landed = answer(world, 4000).ok_or("the page its read limit ends answered nothing")?;
    let from = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .map_or(0, Vec::len);
    // Offline, a write to one of its rows runs the page again on the device over its copy.
    world.network(0, false)?;
    world.loaded(
        0,
        CallKind::Mutation,
        "watch:bump",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(10.0)),
            ("body", Value::String("required".to_owned())),
        ]),
    )?;
    world.settle()?;
    let answers: Vec<Value> = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flatten()
        .skip(from)
        .filter(|publication| publication.subscribers.contains(&4000))
        .filter_map(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
        .collect();
    let named = |answer: &Value, field: &str| match answer.get(field) {
        Some(Value::String(text)) => Some(text.clone()),
        _ => None,
    };
    let wrong: Vec<(Option<String>, bool)> = answers
        .iter()
        .map(|answer| {
            (
                named(answer, "pageStatus"),
                named(answer, "splitCursor").is_some(),
            )
        })
        .filter(|(status, split)| status.as_deref() != Some("SplitRequired") || !split)
        .collect();
    world.network(0, true)?;
    world.settle()?;
    let copied = (
        named(&landed, "pageStatus"),
        named(&landed, "splitCursor").is_some(),
    );
    if copied == (Some("SplitRequired".to_owned()), true) && !answers.is_empty() && wrong.is_empty()
    {
        return Ok(None);
    }
    Ok(Some(format!(
        "the page of 64 its read limit of 50 ends landed {copied:?} (pageStatus, splitCursor named), and offline over its edited row published {} answers, {} of them {wrong:?}, where Convex answers SplitRequired with a splitCursor",
        answers.len(),
        wrong.len()
    )))
}

/// `name`'s page of [`RUN`] under `opts`, watched as `watch` once its copy landed, then run again
/// offline over row `n` edited to `body`: the copy, and each answer the device published offline.
fn rerun(
    world: &mut World,
    (watch, name): (u32, &str),
    opts: Value,
    (n, body): (f64, &str),
) -> Result<(Value, Vec<Value>), String> {
    let provider = world.peers.first().ok_or("no device")?.provider;
    let input = CoreInput::Watch {
        watch,
        provider,
        request: request(
            CallKind::Query,
            name,
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("paginationOpts", opts),
            ]),
        ),
        hosted: true,
    };
    world
        .peers
        .first_mut()
        .ok_or("no device")?
        .driven
        .drive(vec![input])?;
    world.settle()?;
    let copy = answer(world, watch).ok_or_else(|| format!("{name} answered nothing"))?;
    let from = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .map_or(0, Vec::len);
    world.network(0, false)?;
    world.loaded(
        0,
        CallKind::Mutation,
        "watch:bump",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(n)),
            ("body", Value::String(body.to_owned())),
        ]),
    )?;
    world.settle()?;
    let answers = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flatten()
        .skip(from)
        .filter(|publication| publication.subscribers.contains(&watch))
        .filter_map(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
        .collect();
    world.network(0, true)?;
    world.settle()?;
    Ok((copy, answers))
}

/// `watch:statused`, a page whose handler names a `pageStatus` of its own beside the one its read
/// limit of 50 answers its `paginate`, run again offline over an edit of one of its rows: a fault
/// when an answer offline names another `pageStatus` than its handler's, or hands its handler that
/// one as its `paginate`'s (queries/pagination.yaml, Split; runtime/client.yaml, Scanned).
fn statused(world: &mut World) -> Result<Option<String>, String> {
    let opts = object(&[
        ("numItems", Value::Float64(f64::from(PAGE))),
        ("cursor", Value::Null),
        ("maximumRowsRead", Value::Float64(50.0)),
    ]);
    let (_, answers) = rerun(world, (4001, "watch:statused"), opts, (11.0, "statused"))?;
    let answers: Vec<(Option<Value>, Option<Value>)> = answers
        .iter()
        .map(|answer| {
            (
                answer.get("pageStatus").cloned(),
                answer.get("scanned").cloned(),
            )
        })
        .collect();
    let own = Some(Value::String("statused".to_owned()));
    if !answers.is_empty()
        && answers
            .iter()
            .all(|(status, scanned)| *status == own && *scanned != own)
    {
        return Ok(None);
    }
    Ok(Some(format!(
        "offline over its edited row the page whose handler names pageStatus \"statused\" published (pageStatus, its paginate's) {answers:?}, where it keeps its own and its paginate answers what it scanned"
    )))
}

/// `watch:flagged`, a page of 64 whose handler marks it `SplitRequired` once a row of it is
/// `flagged`, its copy marked none, run again offline over its row flagged: no read limit cut the
/// device's run, so a fault when an answer offline names another `pageStatus` than its copy's
/// (queries/pagination.yaml, Split).
fn flagged(world: &mut World) -> Result<Option<String>, String> {
    let opts = object(&[
        ("numItems", Value::Float64(f64::from(PAGE))),
        ("cursor", Value::Null),
    ]);
    let (copy, answers) = rerun(world, (4003, "watch:flagged"), opts, (13.0, "flagged"))?;
    let status = |answer: &Value| answer.get("pageStatus").cloned().unwrap_or(Value::Null);
    let statuses: Vec<Value> = answers.iter().map(status).collect();
    if status(&copy) != Value::Null
        || statuses.is_empty()
        || statuses.iter().any(|status| *status != Value::Null)
    {
        return Ok(Some(format!(
            "the page whose handler marks a flagged row SplitRequired landed {:?} and offline over its row flagged published {statuses:?}, where no read limit cut it and it answers its copy's",
            status(&copy)
        )));
    }
    // Offline, a page of the list its handler returns without `pageStatus` or `splitCursor`, which
    // no copy answers and the device's read limit of 50 cuts: Convex's `paginate` answers that read
    // `SplitRequired` (runtime/client.yaml, Scanned). Its run again, pinned at the end the cut
    // answered, reads its whole range uncut, so only the first answer is the cut's.
    let omitted = request(
        CallKind::Query,
        "watch:flagged",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("omit", Value::Boolean(true)),
            (
                "paginationOpts",
                object(&[
                    ("numItems", Value::Float64(f64::from(PAGE))),
                    ("cursor", Value::Null),
                    ("maximumRowsRead", Value::Float64(50.0)),
                ]),
            ),
        ]),
    );
    let provider = world.peers.first().ok_or("no device")?.provider;
    world.network(0, false)?;
    let from = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .map_or(0, Vec::len);
    world
        .peers
        .first_mut()
        .ok_or("no device")?
        .driven
        .drive(vec![CoreInput::Watch {
            watch: 4004,
            provider,
            request: omitted,
            hosted: true,
        }])?;
    world.settle()?;
    let cut = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flatten()
        .skip(from)
        .find(|publication| publication.subscribers.contains(&4004))
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
        .map(|page| status(&page));
    world.network(0, true)?;
    world.settle()?;
    if cut == Some(Value::String("SplitRequired".to_owned())) {
        return Ok(None);
    }
    Ok(Some(format!(
        "offline, the page its handler returns without pageStatus, which its read limit of 50 cuts, first published pageStatus {cut:?}, where Convex answers SplitRequired"
    )))
}

/// `watch:scanned`, a mutation's `paginate` of 64 over the 4 rows of its run under a read limit of
/// 5: Convex's `queryPage` reads all 4 uncut, past three quarters of the limit, so it answers
/// `SplitRecommended` (runtime/client.yaml, Scanned); a fault when the device's run answers
/// another, online or offline.
fn scanned(world: &mut World) -> Result<Option<String>, String> {
    let run = "scanned";
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": run, "count": 4, "bytes": 16, "from": 0 }),
    )?;
    world.settle()?;
    let opts = || {
        object(&[
            ("numItems", Value::Float64(f64::from(PAGE))),
            ("cursor", Value::Null),
            ("maximumRowsRead", Value::Float64(5.0)),
        ])
    };
    let provider = world.peers.first().ok_or("no device")?.provider;
    let held = request(
        CallKind::Query,
        "watch:paged",
        &object(&[
            ("run", Value::String(run.to_owned())),
            ("paginationOpts", opts()),
        ]),
    );
    world
        .peers
        .first_mut()
        .ok_or("no device")?
        .driven
        .drive(vec![CoreInput::Watch {
            watch: 4002,
            provider,
            request: held,
            hosted: true,
        }])?;
    world.settle()?;
    let args = object(&[
        ("run", Value::String(run.to_owned())),
        ("paginationOpts", opts()),
    ]);
    let online = world.loaded(0, CallKind::Mutation, "watch:scanned", &args)?;
    world.network(0, false)?;
    let offline = world.loaded(0, CallKind::Mutation, "watch:scanned", &args)?;
    world.network(0, true)?;
    world.settle()?;
    let recommended = Some(Value::String("SplitRecommended".to_owned()));
    if online == recommended
        && offline
            .as_ref()
            .is_none_or(|status| Some(status) == recommended.as_ref())
    {
        return Ok(None);
    }
    Ok(Some(format!(
        "the mutation's uncut paginate of 4 rows under a read limit of 5 answered {online:?} online and {offline:?} offline, where Convex answers SplitRecommended"
    )))
}

/// Holds [`late`]'s three holders and reports them: whether each answered a `splitCursor`.
fn reported(pack: &str, program: &str, dir: &Path) -> bool {
    match late(pack, program, dir) {
        Ok((first, second, pinned))
            if matches!(first, Value::String(_))
                && first == second
                && !pinned.is_empty()
                && pinned.iter().all(|split| matches!(split, Value::String(_))) =>
        {
            println!(
                "grown late: the second holder answered the copy's splitCursor, and the pinned holder over a pending edit each of its {} answers",
                pinned.len()
            );
            true
        }
        Ok((_, _, pinned))
            if pinned
                .iter()
                .any(|split| !matches!(split, Value::String(_))) =>
        {
            eprintln!(
                "RED grown late: the pinned holder over a pending edit published {} of {} answers with no splitCursor",
                pinned
                    .iter()
                    .filter(|split| !matches!(split, Value::String(_)))
                    .count(),
                pinned.len()
            );
            false
        }
        Ok((first, second, _)) => {
            eprintln!(
                "RED grown late: the first holder answered splitCursor {}, the late second {}",
                matches!(first, Value::String(_)),
                if first == second {
                    "the same"
                } else if matches!(second, Value::String(_)) {
                    "another"
                } else {
                    "none"
                }
            );
            false
        }
        Err(error) => {
            eprintln!("RED grown late: {error}");
            false
        }
    }
}

/// The notes list pinned at its first page's end, then `fills` fills written before the device
/// turns again, landing as one answer, each filled page under one of `parents` pages the device
/// created, in turn, or top-level where there are none: the rows the pinned page lists after, the
/// hosted-id lookups the device made landing them, and the distinct rows the filled pages' pairs
/// name as the deployment stores them (docs/spec/principles.yaml, Cost).
fn looked(
    pack: &str,
    program: &str,
    dir: &Path,
    (fills, parents): (usize, usize),
) -> Result<(usize, u64, u64), String> {
    let mut world = alone(
        pack,
        program,
        "notes",
        &dir.join(format!("looked-{fills}-{parents}")),
    )?;
    let (space, _) = seeded(&mut world, SEEDED)?;
    let mut made = Vec::new();
    for _ in 0..parents {
        made.push(world.call(
            0,
            CallKind::Mutation,
            "pages:create",
            &object(&[
                ("space", space.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String("parent".to_owned())),
            ]),
        )?);
    }
    world.settle()?;
    let stored = world.socket.rows("pages")?;
    let hosted: Vec<&serde_json::Value> = made
        .iter()
        .map(|lineage| {
            stored
                .iter()
                .find(|row| row["embedded"]["lineage"].as_str() == lineage.as_str())
                .map(|row| &row["_id"])
                .ok_or("a parent the device created is not stored")
        })
        .collect::<Result<_, _>>()?;
    let listed = Listed::Pages {
        space: space.clone(),
    };
    let page = || ("numItems", Value::Float64(f64::from(PAGE)));
    opened(
        &mut world,
        9000,
        &listed,
        &[page(), ("cursor", Value::Null)],
    )?;
    let end = answer(&world, 9000)
        .and_then(|first| first.get("continueCursor").cloned())
        .ok_or("the first page named no continueCursor")?;
    opened(
        &mut world,
        9001,
        &listed,
        &[page(), ("cursor", Value::Null), ("endCursor", end)],
    )?;
    driven(&mut world)?.drive(vec![CoreInput::Unwatch { watch: 9000 }])?;
    world.settle()?;
    let Value::String(id) = &space else {
        return Err("the space is no id".to_owned());
    };
    let before: BTreeSet<String> = world
        .socket
        .rows("pages")?
        .iter()
        .filter_map(|row| row["_id"].as_str().map(str::to_owned))
        .collect();
    for fill in 0..fills {
        world.socket.write(
            "samples:filled",
            &serde_json::json!({ "space": id, "from": SEEDED + fill * FILL, "count": FILL, "parents": hosted }),
        )?;
    }
    let named = paired(&world.socket.rows("pages")?, &before)?;
    let before = storage::HOSTED.load(std::sync::atomic::Ordering::Relaxed);
    world.settle()?;
    let lookups = storage::HOSTED.load(std::sync::atomic::Ordering::Relaxed) - before;
    let rows = answer(&world, 9001)
        .map(|listed| ids(&listed).len())
        .ok_or("the pinned page never answered once its fills landed")?;
    if rows < fills * FILL {
        return Err(format!(
            "the pinned page listed {rows} rows once {} landed inside it",
            fills * FILL
        ));
    }
    world.socket.close();
    Ok((rows, lookups, named))
}

/// The distinct rows the pairs of `pages` not among `before` name, as the deployment stores them:
/// each page's space and parent its packed pairs give a lineage.
fn paired(pages: &[serde_json::Value], before: &BTreeSet<String>) -> Result<u64, String> {
    let mut named = BTreeSet::new();
    for row in pages {
        if row["_id"].as_str().is_none_or(|id| before.contains(id)) {
            continue;
        }
        let bytes = row["embedded"]["pairs"]["$bytes"]
            .as_str()
            .unwrap_or_default();
        let pairs = storage::Packed::decode(&bench_driver::scale::driver::unbase64(bytes))
            .map_err(|_| "a filled page's pairs are not packed")?;
        for (table, field) in [("spaces", "space"), ("pages", "parent")] {
            if let Some(id) = row[field].as_str()
                && pairs.lineage(&[table.to_owned()], id).is_some()
            {
                named.insert(id.to_owned());
            }
        }
    }
    Ok(named.len() as u64)
}

/// The parents [`looked`]'s third case files its fills under.
const PARENTS: usize = 10;

/// A landing of two pages the deployment stored, the first whose pairs file its space under a
/// lineage of `spaces`, the second whose `parent` names that space's hosted id, its pairs filing it
/// under `pages`: offline, the second's `parent` reads as the lineage its pairs give and never as
/// the space, since a pair naming one table resolves as that table's filing alone
/// (docs/spec/fields/lineage.yaml, Inline).
fn crossed(pack: &str, program: &str, dir: &Path) -> bool {
    let outcome = (|| -> Result<Option<String>, String> {
        let mut world = alone(pack, program, "notes", &dir.join("crossed"))?;
        let (space, pages) = seeded(&mut world, 10)?;
        let Value::String(hosted) = &space else {
            return Err("the space is no id".to_owned());
        };
        let listed = Listed::Pages {
            space: space.clone(),
        };
        let first = [
            ("numItems", Value::Float64(f64::from(PAGE))),
            ("cursor", Value::Null),
        ];
        opened(&mut world, 9000, &listed, &first)?;
        let last = pages
            .iter()
            .filter_map(|page| page["order"].as_str())
            .max()
            .ok_or("the seeded pages hold no order")?
            .to_owned();
        let kept = pages.first().ok_or("no page was seeded")?;
        let copy = |order: &str, table: &str, bits: u8, parent: bool| {
            let mut copy = kept.clone();
            let doc = copy.as_object_mut().ok_or("a page row is no object")?;
            doc.remove("_id");
            doc.remove("_creationTime");
            doc.insert("order".to_owned(), serde_json::json!(order));
            if parent {
                doc.insert("parent".to_owned(), serde_json::json!(hosted));
            }
            let pairs = super::forged::packed(table, hosted, [bits; 16])
                .ok_or("the space's id spells no bytes")?;
            let embedded = doc
                .get_mut("embedded")
                .and_then(serde_json::Value::as_object_mut)
                .ok_or("a page row holds no embedded column")?;
            embedded.remove("lineage");
            embedded.insert(
                "pairs".to_owned(),
                serde_json::json!({ "$bytes": super::base64(&pairs) }),
            );
            Ok::<_, String>(copy)
        };
        // One crossing page either side of the honest one, whichever order the landing takes.
        let rows = [
            copy(&format!("{last}U"), "pages", 0xa5, true)?,
            copy(&format!("{last}V"), "spaces", 0x5a, false)?,
            copy(&format!("{last}W"), "pages", 0xa6, true)?,
        ];
        world.socket.insert("pages", &rows)?;
        world.settle()?;
        let crossing: Vec<String> = world
            .socket
            .rows("pages")?
            .into_iter()
            .filter(|row| row["parent"].as_str() == Some(hosted))
            .filter_map(|row| row["_id"].as_str().map(str::to_owned))
            .collect();
        if crossing.len() != 2 {
            return Err(format!("{} crossing pages are stored", crossing.len()));
        }
        world.network(0, false)?;
        let mut wrong = Vec::new();
        for id in crossing {
            let got = world
                .loaded(
                    0,
                    CallKind::Query,
                    "pages:get",
                    &object(&[("id", Value::String(id.clone()))]),
                )?
                .ok_or("offline, a crossing page never loaded")?;
            let page = got
                .get("page")
                .ok_or("offline, a crossing page reads as none")?;
            match (page.get("parent"), page.get("space")) {
                (Some(Value::String(parent)), Some(Value::String(space))) if parent != space => {}
                (parent, space) => wrong.push(format!("{id}: parent {parent:?}, space {space:?}")),
            }
        }
        world.socket.close();
        Ok((!wrong.is_empty()).then(|| wrong.join("; ")))
    })();
    let line = "grown crossed: a page whose pairs file the space's hosted id under pages reads its parent as that lineage, never as the space another page's pairs filed";
    match outcome {
        Ok(None) => {
            println!("{line}");
            true
        }
        Ok(Some(wrong)) => {
            eprintln!("RED {line}: {wrong}");
            false
        }
        Err(error) => {
            eprintln!("RED {line}: {error}");
            false
        }
    }
}

/// [`looked`] at one fill and ten top-level, and one fill under [`PARENTS`] pages: held when the
/// device resolves each row the list's answer names once, a landed row in its landing, whose
/// result every later read of that landing takes its id from, the row the page's cursor stands at
/// once in its run (docs/spec/sync/pages.yaml, Stand), and each distinct row the landed rows' pairs
/// name once in their landing, the lookup that keeps a filed row's lineage
/// (docs/spec/fields/lineage.yaml, Inline; docs/spec/storage/ids.md, Cost).
fn mapped(pack: &str, program: &str, dir: &Path) -> bool {
    let mut pass = true;
    for (fills, parents) in [(1, 0), (10, 0), (1, PARENTS)] {
        match looked(pack, program, dir, (fills, parents)) {
            Ok((rows, lookups, named)) => {
                let bound = rows as u64 + 1 + named;
                let line = format!(
                    "grown mapped: {lookups} hosted-id lookups landing {} rows under {parents} parents into a page listing {rows}, their pairs naming {named} rows, where one a row the answer names, one the page's cursor stands at and one a row the pairs name are {bound}",
                    fills * FILL
                );
                if lookups <= bound {
                    println!("{line}");
                } else {
                    eprintln!("RED {line}");
                    pass = false;
                }
            }
            Err(error) => {
                eprintln!("RED grown mapped: {error}");
                pass = false;
            }
        }
    }
    pass
}

/// Holds one list, as [`grown`] names it, and reports it: whether it held.
fn report(
    name: &str,
    pack: &str,
    program: &str,
    dir: &Path,
    watched: Option<bool>,
    writes: Writes,
) -> bool {
    let outcome = grown(pack, program, dir, watched, writes);
    let grown = match outcome {
        Ok(grown) => grown,
        Err(error) => {
            eprintln!("RED {name}: {error}");
            return false;
        }
    };
    println!(
        "{name} {}",
        serde_json::json!({ "fills": FILLS, "documents read": grown.read, "pages held": grown.held, "widest page": grown.widest, "faults": grown.faults.len(), "splits": grown.splits, "resent": grown.resent })
    );
    if grown.resent > 0 {
        eprintln!(
            "RED {name}: the halves were answered {} rows whole under a print they borrowed",
            grown.resent
        );
        return false;
    }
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
    let dir = scratch(args.get(3), "grown");
    let settled = report("grown", notes, program, &dir, None, Writes::Settled);
    let continuous = report(
        "grown continuous",
        notes,
        program,
        &dir,
        None,
        Writes::Continuous,
    );
    let late = reported(notes, program, &dir);
    let looked = mapped(notes, program, &dir);
    let crossing = crossed(notes, program, &dir);
    let paged = report(
        "grown paged",
        bench,
        program,
        &dir,
        Some(false),
        Writes::Settled,
    );
    let shown = report(
        "grown filtered",
        bench,
        program,
        &dir,
        Some(true),
        Writes::Settled,
    );
    let mut placing = true;
    for (name, scenario) in [
        ("placed", placed as fn(&str, &str, &Path) -> _),
        ("chained", chained),
        ("tiled", tiled),
        ("resealed", resealed),
        ("switched", switched),
        ("closed", closed),
        ("withheld", withheld),
        ("passed", passed),
        ("localized", localized),
        ("beside", beside),
        ("reformed", reformed),
        ("repinned", repinned),
        ("omitted", omitted),
        ("decoded", decoded),
        ("once", once),
        ("marked", marked),
    ] {
        let faults = scenario(bench, program, &dir).unwrap_or_else(|error| vec![error]);
        println!(
            "gate {}",
            serde_json::json!({ "gate": format!("grown {name}"), "pass": faults.is_empty() })
        );
        placing &= faults.is_empty();
        for fault in faults {
            eprintln!("RED grown {name}: {fault}");
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    for (gate, pass) in [
        ("grown", settled),
        ("grown continuous", continuous),
        ("grown late", late),
        ("grown mapped", looked),
        ("grown crossed", crossing),
        ("grown paged", paged),
        ("grown filtered", shown),
    ] {
        println!("gate {}", serde_json::json!({ "gate": gate, "pass": pass }));
    }
    if settled && continuous && late && looked && crossing && paged && shown && placing {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
