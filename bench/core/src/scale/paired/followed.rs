//! `followed <notes pack> <socket> [dir]`: a device's follow reads track the rows its held queries
//! return, never the rows it created (docs/spec/sync/driver.yaml, Follow).
//!
//! Alice holds the first page of one space's `pages:list`, three pages she made, and creates pages
//! into a second space whose list she does not hold, each `pages:create` settled before the next.
//! Every page inserts three rows with collaborative fields (`pages`, `meta`, `orders`). Gated: the
//! `follow` reads the device holds open once 100 pages are created are no more than once 10 are,
//! so a created row no held query returns and no write waits on is let go (Left). Alice then
//! reopens and holds the first space's list again and, once it lands, the second's: a list's rows
//! land by their pages, so none follows (fields/log.yaml, Followed).
//!
//! In a shared space, Bob types into a page's two blocks in one turn, which follow in one read, and
//! into the first three times more: no row is named by two of his open follows, so a row that
//! re-follows leaves the read it shared and that read reruns no more for it (Follow). Typed again
//! with the second row's capabilities forged, the shared read answers: that row refused alone and
//! its sibling answered (fields/feeds.yaml, `CapabilityRefused`). Typed once his page has answered
//! both rows equal under later capabilities, his pushes unanswered: the row refused is asked again
//! under the later capability and answered (fields/feeds.yaml, Durable).
//!
//! Bob types into his block of the shared page both hold open: his follow, under the capability his
//! page handed before the write, answers `renew` and asks again under the page's later one, whose
//! answer carries the block's state. Gated: a field answered `renew`, a follow added after it
//! answered state, and Alice's view shows the text (fields/feeds.yaml, Renewed).
//! Bob then closes the page, writing nothing else, and opens it again unchanged. Gated: no open
//! read follows his block once the close settles, and the reopened page shows his text
//! (sync/driver.yaml, Follow; sync/pages.yaml, Closed).
//!
//! Alice holds one list page of the pages the deployment seeded, in two parts. The whole-page part,
//! at 300 and 1000 rows, writes every title as it stands in one turn offline: once every row holds
//! a write the device closes the page, opens it again and reconnects, and its first follow asks
//! every row's title whole in one query, in bounded steps, Convex's 4,096 index ranges a run, each run crossing into the
//! component once. Gated: every row is held at the deployment's version, answered by a follow or
//! landed by the answer of a push sent before the first, each follow letting its read go once its
//! answer agrees with its page, the first follow runs, no run fails, each run crosses once, the
//! credit's controls hold (a push not applied and a follow row answered with no state credit
//! nothing), and the first follow's index
//! ranges and point reads a row at 1000 rows are within 2x of those at 300.
//! The per-write part, at 300, 1000 and 3000 rows, writes 100 titles spread across the page, each
//! changed, so each written row follows on its own, then retitles 20 of its rows, each landed
//! retitle asking its page's rows again as Convex reruns the page's query. Gated: no follow run
//! fails, each run crosses once, the follow's index ranges and point reads a write at every size
//! are within 2x of those at 300, and the documents a retitle's follow reads against those the page
//! query's own rerun reads stay within 2x of that ratio at 300: O(page) is Convex's cost, a growing
//! ratio is ours.
//!
//! The settled part, at 30, 100 and 300 rows, writes every title of the held page as it stands in
//! one turn and counts the follow reads the core adds and the rows they name while the writes
//! settle push by push. Gated: both a settle stay within 2x from 30 to 300 rows, so a row leaving
//! its page's follow as its write settles changes its own read alone, its siblings keeping theirs
//! (principles.yaml, Cost). `followed settled` runs this part alone.
//!
//! Alice creates 20, 200 and 1000 pages in a shared space offline, retitling each, and reconnects:
//! a retitled row is followed while its write waits, and its follow names it by the id its fields'
//! references hash, the minted one until its write settles and the hosted one after. Gated: no follow run fails, and the follow runs a page at
//! 1000 pages are within 2x of those at 20.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::spaced::id;
use super::{Driven, Peer, Socket, World, object, request, token};

const LIST: u32 = 40;
const REOPENED: u32 = 41;
const HELD: u32 = 8;
/// The pages of the held space, all within its list's first page.
const HELD_PAGES: u64 = 3;
const SAMPLES: [usize; 2] = [10, 100];
/// The rows of the held page whose every title is written, which a first follow asks whole.
const WHOLE: [usize; 2] = [300, 1000];
/// The rows of the held page [`WRITTEN`] of its titles are written over.
const STEPPED: [usize; 3] = [300, 1000, 3000];
/// The rows of the held page whose every title is written in one turn and settles push by push.
const SETTLED: [usize; 3] = [30, 100, 300];
/// What the settled part holds: a row leaving its page's follow as its write settles changes only
/// its own read, its siblings keeping theirs.
const SETTLE_GATE: &str = "settled: the follow rows a settle names";
/// The settled part's verdict text.
const SETTLE_RED: &str = "a settle's follow reads, the rows they name and the rows its page answers stage within 2x from 30 to 300 rows, a settled row's leaving changing its own read alone";
/// What the settled part holds: a settle's page answer stages only the rows it changed, whatever
/// waits beside them (sync/pages.yaml, Unchanged).
const STAGE_GATE: &str = "settled: the rows a settle's page answer stages";
/// The rows of the held page written in one turn, spread across it, each title changed.
const WRITTEN: usize = 100;
/// The rows of the held page retitled once its first follow settled.
const RETITLED: usize = 20;

/// The pages created and retitled offline in a shared space before the device reconnects.
const OFFLINE: [usize; 3] = [20, 200, 1000];
/// The rounds a reconnect's drain of [`OFFLINE`]'s largest backlog may take.
const DRAIN: usize = 1_000_000;

/// Bob's edits of the first block after the two are typed together.
const EDITS: usize = 3;

/// The `follow` reads open, each by its query id with the row ids it names.
type Open = BTreeMap<u64, Vec<String>>;

/// Each sample's creates and the follow reads open.
type Counted = Vec<(usize, Open)>;

/// The `follow` reads open on the socket after the frames the core sent: each `ModifyQuerySet`
/// add of an `embedded:pull` whose request is a follow, less each removal, a `Connect` starting
/// the set over. Beside them, over every frame, the reads added, the most rows one read named and
/// the most rows two open reads named at once.
fn open(heard: &[String]) -> (Open, [usize; 3]) {
    let mut open = Open::new();
    let (mut added, mut widest, mut doubled) = (0, 0, 0);
    for text in heard {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        match frame["type"].as_str() {
            Some("Connect") => open.clear(),
            Some("ModifyQuerySet") => {
                for change in frame["modifications"].as_array().into_iter().flatten() {
                    let Some(query) = change["queryId"].as_u64() else {
                        continue;
                    };
                    let request = &change["args"][0]["request"];
                    match change["type"].as_str() {
                        Some("Add") if request["kind"] == "follow" => {
                            let rows = request["rows"].as_array().into_iter().flatten();
                            let ids: Vec<String> = rows
                                .filter_map(|row| row["rowId"].as_str())
                                .map(str::to_owned)
                                .collect();
                            added += 1;
                            widest = widest.max(ids.len());
                            open.insert(query, ids);
                        }
                        Some("Remove") => {
                            open.remove(&query);
                        }
                        _ => {}
                    }
                }
                let now = named(&open).values().filter(|reads| **reads > 1).count();
                doubled = doubled.max(now);
            }
            _ => {}
        }
    }
    (open, [added, widest, doubled])
}

/// The rows the open `follow` reads name, each with the number of reads naming it.
fn named(open: &Open) -> BTreeMap<&str, u64> {
    let mut named = BTreeMap::new();
    for id in open.values().flatten() {
        *named.entry(id.as_str()).or_default() += 1;
    }
    named
}

/// A world of one device, Alice's, signed in and settled over `application`'s deployment
/// (`socket.ts`, `APPLICATIONS`), the socket keeping every frame it heard.
pub(super) fn alone(
    pack: &str,
    program: &str,
    application: &str,
    dir: &Path,
) -> Result<World, String> {
    let mut world = World::on(Socket::serving(program, application, 0)?);
    world.socket.heard = Some(Vec::new());
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    Ok(world)
}

fn followed(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = alone(pack, program, "notes", dir)?;
    let mut spaces = Vec::new();
    for (at, name) in ["Held", "Other"].into_iter().enumerate() {
        world.call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[
                ("kind", Value::String("private".to_owned())),
                ("name", Value::String(name.to_owned())),
            ]),
        )?;
        spaces.push(id(&mut world.socket, "spaces", at)?);
    }
    let [space, other] = <[Value; 2]>::try_from(spaces).map_err(|_| "two spaces")?;
    for held in 0..HELD_PAGES {
        create(&mut world, &space, &format!("Held {held}"))?;
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    let opts = object(&[
        ("numItems", Value::Float64(f64::from(HELD))),
        ("cursor", Value::Null),
    ]);
    peer.driven.drive(vec![CoreInput::Watch {
        watch: LIST,
        provider,
        request: request(
            CallKind::Query,
            "pages:list",
            &object(&[("space", space.clone()), ("paginationOpts", opts)]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    let mut counted = Vec::new();
    let mut created = 0;
    for sample in SAMPLES {
        while created < sample {
            created += 1;
            create(&mut world, &other, &format!("Page {created}"))?;
        }
        world.settle()?;
        counted.push((
            sample,
            open(world.socket.heard.as_deref().unwrap_or_default()).0,
        ));
    }
    world.restart_between(0, true, &|_| Ok(()))?;
    for (watch, listed) in [(LIST, &space), (REOPENED, &other)] {
        let peer = world.peers.first_mut().ok_or("no device")?;
        let provider = peer.provider;
        let opts = object(&[
            ("numItems", Value::Float64(f64::from(HELD))),
            ("cursor", Value::Null),
        ]);
        peer.driven.drive(vec![CoreInput::Watch {
            watch,
            provider,
            request: request(
                CallKind::Query,
                "pages:list",
                &object(&[("space", listed.clone()), ("paginationOpts", opts)]),
            ),
            hosted: true,
        }])?;
        world.settle()?;
    }
    counted.push((
        created,
        open(world.socket.heard.as_deref().unwrap_or_default()).0,
    ));
    Ok(counted)
}

/// One held page's follow of `n` rows, as [`stepped`] counts it: Alice holds the list of a shared
/// space's `n` pages the deployment seeded and writes, in one turn, every title as it stands
/// (`whole`) or [`WRITTEN`] of them spread across it, each changed. The socket's `follow` runs over
/// it: runs, index ranges and point reads spent, the most ranges one run spent, the runs that
/// failed, and the rows the open follows name once the world settles.
struct Stepped {
    whole: bool,
    rows: u64,
    /// The rows written in one turn, and the stepped phase's wall time.
    written: u64,
    wall: std::time::Duration,
    /// The first follow's runs, component crossings, index ranges and point reads, and the most
    /// index ranges one run spent.
    runs: u64,
    crossings: u64,
    spent: u64,
    most: u64,
    /// The follow runs that failed, over both phases.
    failed: u64,
    /// The rows held at the deployment's version over the frames of the turn's writes: answered by a
    /// follow, or landed by the answer of a push sent before the first; each follow lets its read go
    /// once its answer agrees with its page, so none stays open once the writes settle
    /// (sync/driver.yaml, Follow).
    named: u64,
    /// The index ranges and point reads the follow spent over [`RETITLED`] retitles, the documents
    /// it read over them and those the page's own query (its `open` reads) read,
    /// and the bytes of the follow requests the device sent for them.
    reran: u64,
    read: u64,
    paged: u64,
    bytes: u64,
}

/// `written` in one turn through [`retitle`]; given the held list's `reopened` request, offline,
/// the list then closed and opened again before the device reconnects.
fn wrote(
    world: &mut World,
    space: &Value,
    written: &[(String, String)],
    reopened: Option<CallRequest>,
) -> Result<(), String> {
    let Some(list) = reopened else {
        return retitle(world, space, written);
    };
    world.network(0, false)?;
    retitle(world, space, written)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    peer.driven.drive(vec![
        CoreInput::Unwatch { watch: LIST },
        CoreInput::Watch {
            watch: REOPENED,
            provider,
            request: list,
            hosted: true,
        },
    ])?;
    world.network(0, true)
}

/// `titles` written in one turn, each `(page, title)` through `pages:editTitle`.
pub(super) fn retitle(
    world: &mut World,
    space: &Value,
    titles: &[(String, String)],
) -> Result<(), String> {
    let edits: Vec<_> = titles
        .iter()
        .map(|(id, title)| {
            (
                "pages:editTitle",
                object(&[
                    ("space", space.clone()),
                    ("id", Value::String(id.clone())),
                    ("title", Value::String(title.clone())),
                ]),
            )
        })
        .collect();
    called(world, &edits)
}

/// Each `(mutation, args)` of `calls` Alice's device runs in one turn, then the world settles.
pub(super) fn called(world: &mut World, calls: &[(&str, Value)]) -> Result<(), String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    let inputs = calls
        .iter()
        .map(|(name, args)| CoreInput::Call {
            call: peer.driven.next_call(),
            request: CallRequest {
                stand: Stand::Provider { provider },
                ..request(CallKind::Mutation, name, args)
            },
        })
        .collect();
    peer.driven.drive(inputs)?;
    world.settle()
}

/// A shared space of `n` top-level pages the deployment seeded: its id and its pages' rows.
pub(super) fn seeded(
    world: &mut World,
    n: usize,
) -> Result<(Value, Vec<serde_json::Value>), String> {
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("shared".to_owned())),
            ("name", Value::String("Stepped".to_owned())),
        ]),
    )?;
    let space = id(&mut world.socket, "spaces", 0)?;
    let Value::String(seeded) = &space else {
        return Err("a space id is a string".to_owned());
    };
    // Convex's 4,096 index ranges a transaction hold 250 seeded pages (scale.ts, `FILLED`).
    for from in (0..n).step_by(250) {
        world.socket.write(
            "samples:filled",
            &serde_json::json!({ "space": seeded, "from": from, "count": (n - from).min(250) }),
        )?;
    }
    let pages: Vec<serde_json::Value> = world
        .socket
        .rows("pages")?
        .into_iter()
        .filter(|page| page["space"].as_str() == Some(seeded) && page["parent"].is_null())
        .collect();
    Ok((space, pages))
}

fn stepped(
    pack: &str,
    program: &str,
    dir: &Path,
    (n, whole): (usize, bool),
) -> Result<Stepped, String> {
    let started = std::time::Instant::now();
    let mut world = alone(
        pack,
        program,
        "notes",
        &dir.join(format!("stepped-{n}-{whole}")),
    )?;
    let (space, pages) = seeded(&mut world, n)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    let listed = u32::try_from(pages.len()).map_err(|_| "a page fits u32")?;
    let opts = object(&[
        ("numItems", Value::Float64(f64::from(listed))),
        ("cursor", Value::Null),
    ]);
    let list = request(
        CallKind::Query,
        "pages:list",
        &object(&[("space", space.clone()), ("paginationOpts", opts)]),
    );
    peer.driven.drive(vec![CoreInput::Watch {
        watch: LIST,
        provider,
        request: list.clone(),
        hosted: true,
    }])?;
    world.settle()?;
    let first = world.socket.pulls("follow")?;
    let titles: Vec<(String, String)> = pages
        .iter()
        .map(|page| {
            let id = page["_id"].as_str().ok_or("a page without an id")?;
            let text = page["text"].as_str().ok_or("a page without its text")?;
            Ok((id.to_owned(), text.to_owned()))
        })
        .collect::<Result<_, String>>()?;
    // Every title as it stands: the page's first follow asks each whole, no version moving.
    let written: Vec<(String, String)> = if whole {
        titles.clone()
    } else {
        titles
            .iter()
            .step_by((titles.len() / WRITTEN).max(1))
            .take(WRITTEN)
            .map(|(id, title)| (id.clone(), format!("{title} edited")))
            .collect()
    };
    let before = world.socket.heard.as_ref().map_or(0, Vec::len);
    wrote(&mut world, &space, &written, whole.then_some(list))?;
    let followed = world.socket.pulls("follow")?;
    let listed = world.socket.pulls("open")?;
    let heard = world.socket.heard.as_ref().map_or(0, Vec::len);
    let [_, _, named] = asked(
        world
            .socket
            .heard
            .as_deref()
            .unwrap_or_default()
            .get(before..)
            .unwrap_or_default(),
    );
    let moved: Vec<(String, String)> = titles
        .iter()
        .take(RETITLED)
        .map(|(id, _)| (id.clone(), format!("Retitled {id}")))
        .collect();
    retitle(&mut world, &space, &moved)?;
    let after = world.socket.pulls("follow")?;
    let relisted = world.socket.pulls("open")?;
    let spent = |from: &serde_json::Value, to: &serde_json::Value, key: &str| {
        to[key]
            .as_u64()
            .unwrap_or(0)
            .saturating_sub(from[key].as_u64().unwrap_or(0))
    };
    let [_, bytes, _] = asked(
        world
            .socket
            .heard
            .as_deref()
            .unwrap_or_default()
            .get(heard..)
            .unwrap_or_default(),
    );
    Ok(Stepped {
        whole,
        rows: u64::try_from(pages.len()).unwrap_or(u64::MAX),
        written: u64::try_from(written.len()).unwrap_or(u64::MAX),
        wall: started.elapsed(),
        runs: spent(&first, &followed, "runs"),
        crossings: spent(&first, &followed, "components"),
        spent: spent(&first, &followed, "ranges") + spent(&first, &followed, "gets"),
        most: followed["most"].as_u64().unwrap_or(0),
        failed: spent(&first, &after, "failed"),
        named,
        reran: spent(&followed, &after, "ranges") + spent(&followed, &after, "gets"),
        read: spent(&followed, &after, "read"),
        paged: spent(&listed, &relisted, "read"),
        bytes,
    })
}

/// What the settled part's settles cost: the follow reads the core adds, the rows they name and
/// the rows the page's answers stage.
struct Settles {
    reads: u64,
    named: u64,
    staged: u64,
}

/// The cost of the settles of `n` titles, one a row of a held page of `n` rows the deployment
/// seeded, written in one turn.
fn settled(pack: &str, program: &str, dir: &Path, n: usize) -> Result<Settles, String> {
    let mut world = alone(pack, program, "notes", &dir.join(format!("settled-{n}")))?;
    let (space, pages) = seeded(&mut world, n)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let unopened = peer.driven.staged;
    let provider = peer.provider;
    let listed = u32::try_from(pages.len()).map_err(|_| "a page fits u32")?;
    let opts = object(&[
        ("numItems", Value::Float64(f64::from(listed))),
        ("cursor", Value::Null),
    ]);
    peer.driven.drive(vec![CoreInput::Watch {
        watch: LIST,
        provider,
        request: request(
            CallKind::Query,
            "pages:list",
            &object(&[("space", space.clone()), ("paginationOpts", opts)]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let opened = peer.driven.staged;
    if opened - unopened < pages.len() as u64 {
        return Err(format!(
            "settled {n}: the page's open staged {} rows",
            opened - unopened
        ));
    }
    let titles = pages
        .iter()
        .map(|page| {
            let id = page["_id"].as_str().ok_or("a page without an id")?;
            let text = page["text"].as_str().ok_or("a page without its text")?;
            Ok((id.to_owned(), format!("{text} edited")))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let from = world.socket.heard.as_ref().map_or(0, Vec::len);
    let runs = |pulls: &serde_json::Value| pulls["runs"].as_u64().unwrap_or(0);
    let before = runs(&world.socket.pulls("open")?);
    retitle(&mut world, &space, &titles)?;
    let answers = runs(&world.socket.pulls("open")?) - before;
    if answers < pages.len() as u64 {
        return Err(format!("settled {n}: the page answered {answers} times"));
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    let staged = peer.driven.staged - opened;
    let heard = world.socket.heard.as_deref().unwrap_or_default();
    let (mut reads, mut named) = (0, 0);
    for text in heard.get(from..).unwrap_or_default() {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        for change in frame["modifications"].as_array().into_iter().flatten() {
            let request = &change["args"][0]["request"];
            if change["type"] == "Add" && request["kind"] == "follow" {
                reads += 1;
                named += request["rows"].as_array().map_or(0, Vec::len) as u64;
            }
        }
    }
    Ok(Settles {
        reads,
        named,
        staged,
    })
}

/// Whether the follow reads, the rows they name and the rows the page's answers stage a settle at
/// every size of [`SETTLED`] stay within 2x of those at its first; prints each size's line.
fn settles(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let counted = SETTLED
        .iter()
        .map(|n| Ok((*n as u64, settled(pack, program, dir, *n)?)))
        .collect::<Result<Vec<_>, String>>()?;
    for (n, settles) in &counted {
        println!(
            "followed {}",
            serde_json::json!({ "part": "settled", "page rows": n, "settles": n, "follow reads added": settles.reads, "rows they named": settles.named, "rows named a settle": settles.named / n, "rows its answers staged": settles.staged, "rows staged a settle": settles.staged / n })
        );
    }
    let flat = |count: &dyn Fn(&Settles) -> u64| {
        counted.first().is_some_and(|(few, small)| {
            counted
                .iter()
                .all(|(many, large)| count(large) * few <= 2 * count(small) * many)
        })
    };
    let named = grown(
        SETTLE_GATE,
        "rows named a settle",
        &counted,
        &|settles| settles.named,
        flat(&|settles| settles.reads) && flat(&|settles| settles.named),
    )?;
    let staged = grown(
        STAGE_GATE,
        "rows staged a settle",
        &counted,
        &|settles| settles.staged,
        flat(&|settles| settles.staged),
    )?;
    Ok(named && staged)
}

/// Prints `gate`'s line over the first and last sizes of `counted` and answers whether it passes,
/// `held` or listed red no worse than its row.
fn grown(
    gate: &str,
    unit: &str,
    counted: &[(u64, Settles)],
    count: &dyn Fn(&Settles) -> u64,
    held: bool,
) -> Result<bool, String> {
    let (Some((few, small)), Some((many, large))) = (counted.first(), counted.last()) else {
        return Ok(held);
    };
    let (small, large) = (count(small), count(large));
    #[expect(
        clippy::cast_precision_loss,
        reason = "rows a settle stay far below 2^52, where an f64 is exact"
    )]
    let growth = (large * few) as f64 / (small * many).max(1) as f64;
    let listed = crate::scale::Listed::find("followed", gate)?;
    let pass = match &listed {
        None => held,
        Some(row) if held => {
            println!(
                "followed: {gate} {growth:.4}x is no longer red: delete its row (owner {}, listed at {}x) in bench/oracle/reds.json",
                row.owner, row.growth
            );
            false
        }
        Some(row) => growth <= row.growth,
    };
    let owner = listed
        .as_ref()
        .map(|row| format!("owner {}, listed at {}x", row.owner, row.growth));
    println!(
        "{}",
        bench_trace::listed(
            "followed",
            gate,
            unit,
            (*few, *many),
            (small / few, large / many),
            "<= 2x",
            pass,
            owner.as_deref(),
        )
    );
    Ok(pass)
}

/// The `follow` reads the core added over `heard`, the bytes of their requests, and the rows found
/// held, each once: those a read's answer returned, matched to its request's rows in order, whose
/// every field answered its state (`started`, `followed` or `unstarted`), and those a push sent
/// before the first read applied (`merge`, `head` or `none`), its answers matched to its asked
/// counters' receipts and then its records in order, whose answer lands the row and lets its
/// follow go (sync/driver.yaml, Follow).
fn asked(heard: &[String]) -> [u64; 3] {
    let (mut reads, mut bytes) = (0, 0);
    let mut follows: BTreeMap<u64, Vec<Option<String>>> = BTreeMap::new();
    let mut pushed: BTreeMap<u64, Vec<Option<String>>> = BTreeMap::new();
    let mut rows: BTreeSet<String> = BTreeSet::new();
    for text in heard {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        let request = &frame["args"][0]["request"];
        if reads == 0
            && frame["type"] == "Mutation"
            && request["kind"] == "push"
            && let Some(id) = frame["requestId"].as_u64()
        {
            let records = match request["records"].as_array() {
                Some(records) => records.iter().collect(),
                None => vec![&request["record"]],
            };
            let asked = request["asked"].as_array().map_or(0, Vec::len);
            pushed.insert(
                id,
                std::iter::repeat_n(None, asked)
                    .chain(
                        records.into_iter().map(|record| {
                            Some(record["q"].as_str()?.split_once(',')?.1.to_owned())
                        }),
                    )
                    .collect(),
            );
        }
        if frame["type"] == "MutationResponse"
            && frame["success"] == true
            && let Some(written) = frame["requestId"].as_u64().and_then(|id| pushed.get(&id))
        {
            for (row, answer) in written
                .iter()
                .zip(frame["result"]["answers"].as_array().into_iter().flatten())
            {
                if let Some(row) = row
                    && matches!(answer["outcome"].as_str(), Some("merge" | "head" | "none"))
                {
                    rows.insert(row.clone());
                }
            }
        }
        for change in frame["modifications"].as_array().into_iter().flatten() {
            let Some(query) = change["queryId"].as_u64() else {
                continue;
            };
            let request = &change["args"][0]["request"];
            match change["type"].as_str() {
                Some("Add") if request["kind"] == "follow" => {
                    reads += 1;
                    bytes += u64::try_from(request.to_string().len()).unwrap_or(u64::MAX);
                    follows.insert(
                        query,
                        request["rows"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|row| row["rowId"].as_str().map(str::to_owned))
                            .collect(),
                    );
                }
                Some("QueryUpdated") => {
                    let Some(asked) = follows.get(&query) else {
                        continue;
                    };
                    for (row, answer) in asked
                        .iter()
                        .zip(change["value"]["follow"].as_array().into_iter().flatten())
                    {
                        if let Some(row) = row
                            && answer.as_array().is_some_and(|fields| {
                                !fields.is_empty()
                                    && fields.iter().all(|field| {
                                        matches!(
                                            field["kind"].as_str(),
                                            Some("started" | "followed" | "unstarted")
                                        )
                                    })
                            })
                        {
                            rows.insert(row.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    [reads, bytes, u64::try_from(rows.len()).unwrap_or(u64::MAX)]
}

/// The rows [`asked`] credits for each control: a push answered out of order, past the clock or
/// reclaimed, a follow row answered `renew` alone, with no field or unreached, each crediting none,
/// a record rejected after an asked counter's applied receipt, whose answer comes first, crediting
/// none, and a push applied and a row answered `started`, each crediting one.
fn controls() -> Vec<(&'static str, u64, u64)> {
    let pushed = |outcome: &str| {
        vec![
            r#"{"type":"Mutation","requestId":1,"args":[{"request":{"kind":"push","record":{"q":"pages,p"}}}]}"#.to_owned(),
            format!(r#"{{"type":"MutationResponse","requestId":1,"success":true,"result":{{"answers":[{{"outcome":"{outcome}"}}]}}}}"#),
        ]
    };
    let followed = |answer: &str| {
        vec![
            r#"{"type":"ModifyQuerySet","modifications":[{"type":"Add","queryId":9,"args":[{"request":{"kind":"follow","rows":[{"rowId":"f"}]}}]}]}"#.to_owned(),
            format!(r#"{{"type":"Transition","modifications":[{{"type":"QueryUpdated","queryId":9,"value":{{"follow":[{answer}]}}}}]}}"#),
        ]
    };
    [
        ("push out of order", pushed("out-of-order"), 0),
        ("push past the clock", pushed("clock"), 0),
        ("push reclaimed", pushed("reclaimed"), 0),
        ("push merged", pushed("merge"), 1),
        (
            "asked merged before a rejected record",
            vec![
                r#"{"type":"Mutation","requestId":1,"args":[{"request":{"kind":"push","asked":[{"counter":1}],"record":{"q":"pages,p"}}}]}"#.to_owned(),
                r#"{"type":"MutationResponse","requestId":1,"success":true,"result":{"answers":[{"outcome":"merge"},{"outcome":"rejected"}]}}"#.to_owned(),
            ],
            0,
        ),
        ("follow renewed alone", followed(r#"[{"kind":"renew"}]"#), 0),
        ("follow with no field", followed("[]"), 0),
        ("follow unreached", followed("null"), 0),
        ("follow started", followed(r#"[{"kind":"started"}]"#), 1),
    ]
    .into_iter()
    .map(|(name, heard, wanted)| (name, asked(&heard)[2], wanted))
    .collect()
}

/// Bob's follow reads over his edits of a shared page's two blocks, typed in one turn and the
/// first then [`EDITS`] times more: the reads added, the most rows one read named and the most two
/// open reads named at once. Alice then types into the second block, which left the read the first
/// shared with it: whether Bob's view shows her text (sync/driver.yaml, Follow).
fn shared(pack: &str, program: &str, dir: &Path) -> Result<([usize; 3], bool), String> {
    let (mut world, space, blocks) = super::spaced::space(pack, program, &dir.join("shared"), 0)?;
    let ran = (|| -> Result<([usize; 3], bool), String> {
        let page = super::spaced::within(&mut world.socket, "pages", "space", &space)?;
        world.socket.heard = Some(Vec::new());
        world.socket.hearing = Some(super::spaced::BOB);
        let bob = world.peers.get_mut(1).ok_or("no second device")?;
        let mut typed = Vec::with_capacity(blocks.len());
        for block in &blocks {
            typed.push(CoreInput::Call {
                call: bob.driven.next_call(),
                request: CallRequest {
                    stand: Stand::Provider {
                        provider: bob.provider,
                    },
                    ..request(
                        CallKind::Mutation,
                        "blocks:type",
                        &typing(&space, block, "", "b"),
                    )
                },
            });
        }
        bob.driven.drive(typed)?;
        world.settle()?;
        let [first, second] = &blocks;
        let mut shown = "b".to_owned();
        for _ in 0..EDITS {
            world.call(
                1,
                CallKind::Mutation,
                "blocks:type",
                &typing(&space, first, &shown, "e"),
            )?;
            shown.push('e');
        }
        let edited = open(world.socket.heard.as_deref().unwrap_or_default()).1;
        world.call(
            0,
            CallKind::Mutation,
            "blocks:type",
            &typing(&space, second, "b", "a"),
        )?;
        world.settle()?;
        let opts = object(&[("numItems", Value::Float64(256.0)), ("cursor", Value::Null)]);
        let listed = world.call(
            1,
            CallKind::Query,
            "pages:blocks",
            &object(&[
                ("id", page),
                ("parent", Value::Null),
                ("paginationOpts", opts),
            ]),
        )?;
        let sibling = listed
            .get("page")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|row| {
                row.get("key") == Some(second)
                    && row.get("text").and_then(Value::as_str) == Some("ba")
            });
        Ok((edited, sibling))
    })();
    world.socket.close();
    ran
}

/// Bob types `text` into both empty `blocks` in one turn.
fn type_both(
    world: &mut World,
    space: &Value,
    blocks: &[Value; 2],
    text: &str,
) -> Result<(), String> {
    let bob = world.peers.get_mut(1).ok_or("no second device")?;
    let mut calls = Vec::with_capacity(blocks.len());
    for block in blocks {
        calls.push(CoreInput::Call {
            call: bob.driven.next_call(),
            request: CallRequest {
                stand: Stand::Provider {
                    provider: bob.provider,
                },
                ..request(
                    CallKind::Mutation,
                    "blocks:type",
                    &typing(space, block, "", text),
                )
            },
        });
    }
    bob.driven.drive(calls)
}

/// Bob's two blocks typed in one turn with the shared follow's second row's capabilities forged:
/// the follow reads the deployment failed whole, the rows it refused alone and the rows answered
/// beside a refused one.
fn forged(pack: &str, program: &str, dir: &Path) -> Result<[usize; 3], String> {
    let (mut world, space, blocks) = super::spaced::space(pack, program, &dir.join("forged"), 0)?;
    let ran = (|| -> Result<[usize; 3], String> {
        world.socket.heard = Some(Vec::new());
        world.socket.hearing = Some(super::spaced::BOB);
        world.socket.forging = true;
        type_both(&mut world, &space, &blocks, "f")?;
        world.settle()?;
        world.socket.forging = false;
        Ok(answered(world.socket.heard.as_deref().unwrap_or_default()))
    })();
    world.socket.close();
    ran
}

/// Alice inserts a block beside the two Bob's page holds: it answers again, both rows equal and
/// handed later capabilities. He types into both, and the read following them is refused for its
/// second row while his pushes wait unanswered, so no write moves the page. Over Bob's frames: the
/// rows refused; those a follow added since named under another capability; and those it answered
/// there (fields/feeds.yaml, Durable).
fn rehanded(pack: &str, program: &str, dir: &Path) -> Result<[usize; 3], String> {
    let (mut world, space, blocks) = super::spaced::space(pack, program, &dir.join("rehanded"), 0)?;
    let ran = (|| -> Result<[usize; 3], String> {
        world.socket.heard = Some(Vec::new());
        world.socket.hearing = Some(super::spaced::BOB);
        let page = super::spaced::within(&mut world.socket, "pages", "space", &space)?;
        world.call(
            0,
            CallKind::Mutation,
            "blocks:insert",
            &object(&[
                ("space", space.clone()),
                ("page", page),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("key", Value::String("beside".to_owned())),
                ("type", Value::String("paragraph".to_owned())),
                ("props", object(&[])),
                ("text", Value::String(String::new())),
            ]),
        )?;
        world.settle()?;
        type_both(&mut world, &space, &blocks, "r")?;
        world.socket.forging = true;
        world.socket.seat(super::spaced::BOB);
        let bob = world.peers.get_mut(1).ok_or("no second device")?;
        world
            .socket
            .answering(&mut bob.driven, &|kind| kind == "Mutation")?;
        Ok(regranted(world.socket.heard.as_deref().unwrap_or_default()))
    })();
    world.socket.close();
    ran
}

/// Bob types into his block of the shared page both members hold open. Its fold writes the block's
/// row, so his page runs again and hands a later capability while his follow of the block, under
/// the one it went with, answers `renew`; he asks again under the later one, and that answer
/// carries the block's state (fields/feeds.yaml, Renewed). Over Bob's frames: the fields his
/// follows answered `renew`, the follows he added after the first, and their answers carrying
/// state; and whether Alice's view of the page shows his text.
fn renewed(pack: &str, program: &str, dir: &Path) -> Result<([usize; 3], bool), String> {
    let (mut world, space, blocks) = super::spaced::space(pack, program, &dir.join("renewed"), 0)?;
    let ran = (|| -> Result<([usize; 3], bool), String> {
        let page = super::spaced::within(&mut world.socket, "pages", "space", &space)?;
        world.socket.heard = Some(Vec::new());
        world.socket.hearing = Some(super::spaced::BOB);
        let [_, block] = &blocks;
        world.call(
            1,
            CallKind::Mutation,
            "blocks:type",
            &typing(&space, block, "", "renewed"),
        )?;
        world.settle()?;
        let counted = renewals(world.socket.heard.as_deref().unwrap_or_default());
        let opts = object(&[("numItems", Value::Float64(256.0)), ("cursor", Value::Null)]);
        let shown = world.call(
            0,
            CallKind::Query,
            "pages:blocks",
            &object(&[
                ("id", page),
                ("parent", Value::Null),
                ("paginationOpts", opts),
            ]),
        )?;
        let landed = shown
            .get("page")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|row| {
                row.get("key") == Some(block)
                    && row.get("text").and_then(Value::as_str) == Some("renewed")
            });
        Ok((counted, landed))
    })();
    world.socket.close();
    ran
}

/// Bob's follow of his block renewed, he closes his page, writing nothing else: the page sleeps
/// with its copy kept, so no read follows its rows (sync/driver.yaml, Follow; sync/pages.yaml,
/// Closed). He opens the page again unchanged. Over Bob's frames: the open `follow` reads naming
/// his block once the close settled; and whether the reopened page's blocks show his text.
fn slept(pack: &str, program: &str, dir: &Path) -> Result<(usize, bool), String> {
    let (mut world, space, blocks) = super::spaced::space(pack, program, &dir.join("slept"), 0)?;
    let ran = (|| -> Result<(usize, bool), String> {
        let page = super::spaced::within(&mut world.socket, "pages", "space", &space)?;
        world.socket.heard = Some(Vec::new());
        world.socket.hearing = Some(super::spaced::BOB);
        let [_, block] = &blocks;
        world.call(
            1,
            CallKind::Mutation,
            "blocks:type",
            &typing(&space, block, "", "slept"),
        )?;
        let row = world
            .socket
            .rows("blocks")?
            .into_iter()
            .find(|row| Some(row["key"].clone()) == super::spaced::json(block))
            .and_then(|row| row["_id"].as_str().map(str::to_owned))
            .ok_or("the deployment holds no block of bob's")?;
        let bob = world.peers.get_mut(1).ok_or("no such device")?;
        bob.driven.drive(
            [
                super::spaced::SPACE,
                super::spaced::PAGE,
                super::spaced::BLOCKS,
            ]
            .map(|watch| CoreInput::Unwatch { watch })
            .to_vec(),
        )?;
        world.settle()?;
        let (follows, _) = open(world.socket.heard.as_deref().unwrap_or_default());
        let following = follows.values().filter(|ids| ids.contains(&row)).count();
        let bob = world.peers.get_mut(1).ok_or("no such device")?;
        bob.driven.published = Some(Vec::new());
        super::spaced::watch(&mut world, 1, &space, &page)?;
        let shown = world
            .peers
            .get(1)
            .and_then(|bob| bob.driven.published.as_ref())
            .into_iter()
            .flatten()
            .filter(|publication| publication.subscribers.contains(&super::spaced::BLOCKS))
            .filter_map(|publication| match &publication.answer {
                Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
                _ => None,
            })
            .next_back()
            .is_some_and(|answer| {
                answer
                    .get("page")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|row| {
                        row.get("key") == Some(block)
                            && row.get("text").and_then(Value::as_str) == Some("slept")
                    })
            });
        Ok((following, shown))
    })();
    world.socket.close();
    ran
}

/// Over `heard`, the fields `follow` answers named `renew`, the `follow` reads added after the
/// first such answer, and those reads' answers carrying a field's state.
fn renewals(heard: &[String]) -> [usize; 3] {
    let mut follows = BTreeSet::new();
    let mut after = BTreeSet::new();
    let (mut renews, mut asked, mut carried) = (0, 0, 0);
    for text in heard {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        for change in frame["modifications"].as_array().into_iter().flatten() {
            let Some(query) = change["queryId"].as_u64() else {
                continue;
            };
            match change["type"].as_str() {
                Some("Add") if change["args"][0]["request"]["kind"] == "follow" => {
                    follows.insert(query);
                    if renews > 0 {
                        after.insert(query);
                        asked += 1;
                    }
                }
                Some("QueryUpdated") if follows.contains(&query) => {
                    for field in change["value"]["follow"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .flat_map(|row| row.as_array().into_iter().flatten())
                    {
                        match field["kind"].as_str() {
                            Some("renew") => renews += 1,
                            Some("started" | "followed") if after.contains(&query) => {
                                carried += 1;
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
    [renews, asked, carried]
}

/// Over `heard`, the rows a `follow` answer refused, those a `follow` added since names under a
/// capability none named it under before, and those it answered there, neither refused nor renewed.
fn regranted(heard: &[String]) -> [usize; 3] {
    let mut follows: BTreeMap<u64, Vec<(String, String)>> = BTreeMap::new();
    let mut under: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut refused = BTreeSet::new();
    let (mut asked, mut answered) = (BTreeSet::new(), BTreeSet::new());
    for text in heard {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        for change in frame["modifications"].as_array().into_iter().flatten() {
            let Some(query) = change["queryId"].as_u64() else {
                continue;
            };
            let request = &change["args"][0]["request"];
            match change["type"].as_str() {
                Some("Add") if request["kind"] == "follow" => {
                    let named: Vec<(String, String)> = request["rows"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|row| {
                            let cap = row["fields"][0]["cap"].as_str()?;
                            Some((row["rowId"].as_str()?.to_owned(), cap.to_owned()))
                        })
                        .collect();
                    for (row, cap) in &named {
                        if under.entry(row.clone()).or_default().insert(cap.clone())
                            && refused.contains(row)
                        {
                            asked.insert(row.clone());
                        }
                    }
                    follows.insert(query, named);
                }
                Some("QueryUpdated") => {
                    let answers = change["value"]["follow"].as_array().into_iter().flatten();
                    let named = follows.get(&query).into_iter().flatten();
                    for ((row, _), answer) in named.zip(answers) {
                        let kind = &answer[0]["kind"];
                        if kind == "refused" {
                            refused.insert(row.clone());
                        } else if asked.contains(row) && kind != "renew" {
                            answered.insert(row.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    [refused.len(), asked.len(), answered.len()]
}

/// Over `heard`, the `follow` reads failed whole, their rows refused alone, and the rows answered
/// in an answer that refused another.
fn answered(heard: &[String]) -> [usize; 3] {
    let mut follows = BTreeSet::new();
    let (mut failed, mut refused, mut beside) = (0, 0, 0);
    for text in heard {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        for change in frame["modifications"].as_array().into_iter().flatten() {
            let Some(query) = change["queryId"].as_u64() else {
                continue;
            };
            match change["type"].as_str() {
                Some("Add") if change["args"][0]["request"]["kind"] == "follow" => {
                    follows.insert(query);
                }
                Some("QueryFailed") if follows.contains(&query) => failed += 1,
                Some("QueryUpdated") if follows.contains(&query) => {
                    let rows = change["value"]["follow"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    let denies = |row: &serde_json::Value| {
                        row.as_array()
                            .into_iter()
                            .flatten()
                            .any(|field| field["kind"] == "refused")
                    };
                    let alone = rows.iter().filter(|row| denies(row)).count();
                    refused += alone;
                    if alone > 0 {
                        beside += rows.len() - alone;
                    }
                }
                _ => {}
            }
        }
    }
    [failed, refused, beside]
}

/// `blocks:type`'s arguments typing `typed` after `base`.
fn typing(space: &Value, block: &Value, base: &str, typed: &str) -> Value {
    object(&[
        ("space", space.clone()),
        ("block", block.clone()),
        ("text", Value::String(format!("{base}{typed}"))),
        ("base", Value::String(base.to_owned())),
    ])
}

/// The follow runs and the failed ones once `n` pages created and retitled offline in a shared
/// space drained.
fn offline(pack: &str, program: &str, dir: &Path, n: usize) -> Result<[u64; 2], String> {
    let mut world = alone(pack, program, "notes", &dir.join(format!("offline-{n}")))?;
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("shared".to_owned())),
            ("name", Value::String("Offline".to_owned())),
        ]),
    )?;
    let space = id(&mut world.socket, "spaces", 0)?;
    world.network(0, false)?;
    for at in 0..n {
        let page = world.call(
            0,
            CallKind::Mutation,
            "pages:create",
            &object(&[
                ("space", space.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String(format!("Note {at}"))),
            ]),
        )?;
        world.call(
            0,
            CallKind::Mutation,
            "pages:editTitle",
            &object(&[
                ("space", space.clone()),
                ("id", page),
                ("title", Value::String(format!("Note {at} edited"))),
            ]),
        )?;
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.online = true;
    peer.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    world.settle_within(DRAIN)?;
    let Value::String(offline) = &space else {
        return Err("a space id is a string".to_owned());
    };
    let titles: std::collections::BTreeSet<String> = world
        .socket
        .rows("pages")?
        .iter()
        .filter(|row| row["space"].as_str() == Some(offline))
        .filter_map(|row| row["title"].as_str().map(str::to_owned))
        .collect();
    let retitled: std::collections::BTreeSet<String> =
        (0..n).map(|at| format!("Note {at} edited")).collect();
    if titles != retitled {
        return Err(format!(
            "offline {n}: the space's {} distinct titles are not its {n} retitles",
            titles.len()
        ));
    }
    let follow = world.socket.pulls("follow")?;
    let count = |key: &str| follow[key].as_u64().unwrap_or(0);
    if count("failed") > 0 {
        eprintln!(
            "followed offline {n}: the first failed follow {}",
            follow["error"]
        );
    }
    Ok([count("runs"), count("failed")])
}

fn create(world: &mut World, space: &Value, title: &str) -> Result<(), String> {
    world.call(
        0,
        CallKind::Mutation,
        "pages:create",
        &object(&[
            ("space", space.clone()),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("title", Value::String(title.to_owned())),
        ]),
    )?;
    Ok(())
}

/// The whole-page part of the row, a gate of its own so a listed red there hides no other check.
const WHOLE_GATE: &str = "a page's first follow answers every row of a page whose every title was written, in bounded steps of one crossing each whose work a row stays within 2x from 300 to 1000 rows (sync/driver.yaml, Follow)";

#[expect(
    clippy::too_many_lines,
    reason = "one gate: each part's counts, verdicts and the line that names them"
)]
pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let checked = controls();
    let controlled = checked
        .iter()
        .all(|(_, credited, wanted)| credited == wanted);
    for (control, credited, wanted) in &checked {
        println!(
            "followed {}",
            serde_json::json!({ "control": control, "rows credited": credited, "wanted": wanted })
        );
    }
    if args.first().map(String::as_str) == Some("controls") {
        return if controlled {
            ExitCode::SUCCESS
        } else {
            eprintln!("RED followed controls: a row credited held without its answer applying it");
            ExitCode::FAILURE
        };
    }
    let only = args.first().map(String::as_str) == Some("settled");
    let args = args.get(usize::from(only)..).unwrap_or_default();
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!(
            "usage: bench-core scale followed [settled] <notes pack> <socket.mjs> [dir] | controls"
        );
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/followed"),
        PathBuf::from,
    );
    if only {
        let settle = settles(pack, program, &dir);
        std::fs::remove_dir_all(&dir).ok();
        return match settle {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => {
                eprintln!("RED followed settled: {SETTLE_RED}");
                ExitCode::FAILURE
            }
            Err(error) => {
                eprintln!("RED followed settled: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let outcome = followed(pack, program, &dir).and_then(|counted| {
        Ok((
            counted,
            shared(pack, program, &dir)?,
            forged(pack, program, &dir)?,
            rehanded(pack, program, &dir)?,
            renewed(pack, program, &dir)?,
            slept(pack, program, &dir)?,
            WHOLE
                .iter()
                .map(|n| (*n, true))
                .chain(STEPPED.iter().map(|n| (*n, false)))
                .map(|step| stepped(pack, program, &dir, step))
                .collect::<Result<Vec<_>, String>>()?,
            OFFLINE
                .iter()
                .map(|n| Ok((*n, offline(pack, program, &dir, *n)?)))
                .collect::<Result<Vec<_>, String>>()?,
            settles(pack, program, &dir)?,
        ))
    });
    std::fs::remove_dir_all(&dir).ok();
    let (
        counted,
        (edited, sibling),
        [failed, refused, beside],
        [spent, reasked, stated],
        ([renews, asked, carried], landed),
        (following, reshown),
        steps,
        drained,
        settle,
    ) = match outcome {
        Ok(counted) => counted,
        Err(error) => {
            eprintln!("RED followed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let total = |open: &Open| open.len();
    let rows = |open: &Open| named(open).len();
    for (created, open) in &counted {
        println!(
            "followed {}",
            serde_json::json!({ "created": created, "held pages": HELD_PAGES, "open follows": total(open), "followed rows": rows(open) })
        );
    }
    let [added, widest, doubled] = edited;
    println!(
        "followed {}",
        serde_json::json!({ "block edits": EDITS, "follow reads added": added, "most rows one read named": widest, "most rows two open reads named": doubled, "bob shows alice's edit of the sibling": sibling })
    );
    let steady = matches!(counted.as_slice(), [(_, few), (_, many), ..] if rows(many) <= rows(few));
    let reopened = matches!(counted.as_slice(), [.., (_, after)] if rows(after) == 0);
    let single = widest > 1 && doubled == 0 && sibling;
    println!(
        "followed {}",
        serde_json::json!({ "forged": "the shared follow's second row", "follows failed whole": failed, "rows refused alone": refused, "rows answered beside a refused one": beside })
    );
    let alone = failed == 0 && refused >= 1 && beside >= 1;
    println!(
        "followed {}",
        serde_json::json!({ "refused": "a row its page since answered equal under a later capability", "rows refused": spent, "asked again under another": reasked, "answered under it": stated })
    );
    let regrant = spent >= 1 && reasked == spent && stated == spent;
    println!(
        "followed {}",
        serde_json::json!({ "typed": "bob's block of the page both hold", "fields answered renew": renews, "follows asked after a renew": asked, "their answers carrying state": carried, "alice shows bob's text": landed })
    );
    let renewal = renews >= 1 && asked >= 1 && carried >= 1 && landed;
    println!(
        "followed {}",
        serde_json::json!({ "closed": "bob's page, its block's follow renewed", "follows naming the block once closed": following, "reopened page shows bob's text": reshown })
    );
    let unfollowed = following == 0 && reshown;
    for step in &steps {
        println!(
            "followed {}",
            serde_json::json!({ "part": if step.whole { "whole page" } else { "per write" }, "page rows": step.rows, "rows written": step.written, "wall ms": step.wall.as_millis(), "first follow runs": step.runs, "crossings": step.crossings, "index ranges and gets": step.spent, "a write": step.spent / step.written.max(1), "most ranges one run": step.most, "follow runs failed": step.failed, "rows followed": step.named, "retitles": RETITLED, "follow index ranges and gets a retitle": step.reran / RETITLED as u64, "follow documents read a retitle": step.read / RETITLED as u64, "page query documents read a retitle": step.paged / RETITLED as u64, "follow request bytes a retitle": step.bytes / RETITLED as u64 })
        );
    }
    let (wholes, writes): (Vec<&Stepped>, Vec<&Stepped>) =
        steps.iter().partition(|step| step.whole);
    let whole = controlled
        && wholes.first().is_some_and(|few| {
            wholes.iter().all(|many| {
                many.failed == 0
                    && many.named == many.rows
                    && many.rows > 0
                    && many.runs > 0
                    && many.runs == many.crossings
                    && many.spent * few.rows <= 2 * few.spent * many.rows
            })
        });
    let linear = writes.first().is_some_and(|few| {
        writes.iter().all(|many| {
            many.failed == 0
                && many.runs > 0
                && many.runs == many.crossings
                && many.spent * few.written <= 2 * few.spent * many.written
                && many.read * few.paged.max(1) <= 2 * few.read * many.paged.max(1)
        })
    });
    for (created, [runs, failed]) in &drained {
        println!(
            "followed {}",
            serde_json::json!({ "part": "created offline", "pages": created, "follow runs": runs, "follow runs failed": failed })
        );
    }
    let reconnected = drained.first().is_some_and(|(few, [runs, _])| {
        drained.iter().all(|(many, [more, failed])| {
            *failed == 0 && *more > 0 && *more * *few as u64 <= 2 * runs * *many as u64
        })
    });
    let rest = steady
        && reopened
        && single
        && alone
        && regrant
        && renewal
        && unfollowed
        && linear
        && reconnected
        && settle;
    let pass = rest && whole;
    println!(
        "gate {}",
        serde_json::json!({ "gate": WHOLE_GATE, "pass": whole })
    );
    println!(
        "gate {}",
        serde_json::json!({ "gate": "the follow reads a device holds open track the rows its held queries return, not the rows it created, a reopened device follows none of the rows its lists return, a re-followed row leaves its page's read, one row's refused capability refuses that row alone, a row refused under a capability its page's equal answer succeeded is asked again under the later one, a follow a write renewed asks again under the page's later capability and lands the write, a closed page's rows are followed no more and show whole when it reopens, a follow's work a write stays within 2x from 300 to 3000 rows, a retitle's follow documents read keep within 2x their ratio to the documents the page query's own rerun reads, pages created offline drain with no follow run failed and follow runs a page within 2x from 20 to 1000 pages, and a settle's follow reads, the rows they name and the rows its page answers stage stay within 2x from 30 to 300 rows (sync/driver.yaml, Follow; sync/pages.yaml, Closed, Unchanged; fields/feeds.yaml, CapabilityRefused, Durable, Renewed)", "pass": rest })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        eprintln!(
            "RED followed: open follows stayed steady with creates: {steady}; a reopen followed no returned row: {reopened}; a shared read formed ({widest} rows), no row two open follows named after its edits ({doubled}) and bob shows alice's edit of the sibling it left ({sibling}): {single}; a forged row refused alone ({failed} failed whole, {refused} refused, {beside} answered beside): {alone}; a row refused under a capability its page's equal answer succeeded asked again under the later one ({spent} refused, {reasked} asked, {stated} answered): {regrant}; a renewed follow asked again and landed bob's text ({renews} renewed, {asked} asked after, {carried} carried state, shown {landed}): {renewal}; a closed page's block followed by no read ({following} open) and shown whole reopened ({reshown}): {unfollowed}; every row of a whole page's first follow answered, no run failed, each run one crossing, its work a row within 2x from {} to {} rows: {whole}; a follow's work a write, and a retitle's follow documents read against its page query's rerun's, within 2x from {} to {} rows, no run failed, each run one crossing: {linear}; pages created offline drained with no follow run failed and follow runs a page within 2x from {} to {} pages: {reconnected}; {SETTLE_RED}: {settle}",
            WHOLE[0], WHOLE[1], STEPPED[0], STEPPED[2], OFFLINE[0], OFFLINE[2]
        );
        ExitCode::FAILURE
    }
}
