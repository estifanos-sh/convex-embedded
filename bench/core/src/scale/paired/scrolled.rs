//! `scrolled <notes pack> <socket.mjs> [dir]`: the notes list scrolled to its end, as the web
//! demo's space list reads it (`demos/notes/web/src/space-list.tsx`): `pages:list` and
//! `pages:edits` a page of 64 at a time, every page loaded held, as `usePaginatedQuery` holds them
//! (docs/spec/queries/pagination.yaml).
//!
//! The deployment seeds one space of `n` top-level pages through `samples:filled`, and Alice's
//! device loads the next page of both lists until both are done. Each step counts the core's
//! watch runs, its store operations and the deployment's pull runs, index ranges, point reads and
//! documents read. Gated (Principle 8): at every size the mean step of the last ten costs no more
//! than twice the mean of the first ten, and at 10n a step's mean costs no more than twice its
//! mean at n: a step's cost is the page it loads, never the pages loaded before it or the space.
//! With every page held, a page filled into another space reruns none of them; a retitle of the
//! middle page's first row, which moves it to the end, reruns that page and the last, each list's:
//! four; so does a retitle of a row two pages on, which the middle page's rerun stops before; and
//! once every row of the page after that is trashed, a restore of one, back inside its emptied
//! range, reruns that page alone, each list's: two. A run that pages and then fails is answered
//! with its page's journal.

use std::collections::BTreeMap;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::followed::{alone, called, retitle, seeded};
use super::spaced::id;
use super::token;
use super::{Socket, World, object, request};

const SIZES: [usize; 2] = [10_000, 100_000];
const PAGE: f64 = 64.0;
const LISTS: [&str; 2] = ["pages:list", "pages:edits"];
/// The first watch; step `k` holds list `i` as `WATCHES + 2k + i`.
const WATCHES: u32 = 1000;
/// The steps averaged at each end of the scroll.
const ENDS: usize = 10;
/// The least a red count grows by, so one more document is not red.
const SLACK: f64 = 2.0;
const COUNTS: [&str; 6] = [
    "watch runs",
    "store ops",
    "pull runs",
    "ranges",
    "gets",
    "read",
];

type Step = [u64; 6];

/// The held pages' reruns a write cost: one outside the space's range, a retitle of the middle
/// page's first row and then of the first row two pages on, each moving it to the last page, and a
/// restore into the next page's range once every row of it is trashed.
type Controls = [u64; 4];
/// Each step's counts, the rows both lists loaded, the controls' reruns, the rows a recovered page
/// listed, and what the argument limit's edge failed.
type Scrolled = (Vec<Step>, [u64; 2], Controls, usize, Vec<String>);
/// Each control's reruns where Convex reruns only the pages a write lands between the start and
/// end cursors of (docs/spec/queries/pagination.yaml).
const CONVEX: Controls = [0, 4, 4, 2];
/// The keys a `blocks:remove` at the argument limit names that no block holds, each of [`KEY`]
/// bytes, beside one whose length finds the limit.
const KEYS: usize = 2047;
const KEY: usize = 8000;
/// What the call past the limit adds to the largest that lands.
const BRIM: usize = 32;
/// The held pages whose first row Alice's other client trashes before the call at the limit, each
/// staging the page's ask: more than the room the driver's own measure leaves below Convex's.
const STAGED: u32 = 8;
/// The first of them, a step before every page the controls write.
const FIRST: u32 = 10;
/// The pages past the middle whose rows the controls write.
const LATER: [u32; 2] = [2, 3];

/// The deployment's pull counts so far, summed over every kind.
fn pulled(world: &mut World) -> Result<[u64; 4], String> {
    let all = world.socket.kinds()?;
    let mut sum = [0; 4];
    for kind in all.as_object().into_iter().flatten().map(|(_, kind)| kind) {
        for (at, key) in ["runs", "ranges", "gets", "read"].into_iter().enumerate() {
            if let Some(slot) = sum.get_mut(at) {
                *slot += kind[key].as_u64().unwrap_or(0);
            }
        }
    }
    Ok(sum)
}

fn counted(world: &mut World) -> Result<Step, String> {
    let [runs, ranges, gets, read] = pulled(world)?;
    let peer = world.peers.first().ok_or("no device")?;
    Ok([
        peer.driven.core.watch_runs(),
        peer.driven.core.store_operations(),
        runs,
        ranges,
        gets,
        read,
    ])
}

/// The last page the core published for `watch` among its publications from `from` on.
fn answered(world: &World, from: usize, watch: u32) -> Option<Value> {
    world
        .peers
        .first()?
        .driven
        .published
        .as_ref()?
        .get(from..)?
        .iter()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
}

/// The deployment's runs of the held pages so far.
fn reran(world: &mut World) -> Result<u64, String> {
    Ok(world.socket.kinds()?["open"]["runs"].as_u64().unwrap_or(0))
}

/// Each step's counts over a space of `n` pages, the rows both lists loaded, and the controls'
/// reruns once every page is held.
fn scrolled(pack: &str, program: &str, dir: &Path, n: usize) -> Result<Scrolled, String> {
    let mut world = alone(pack, program, "notes", &dir.join(format!("scrolled-{n}")))?;
    let (space, _) = seeded(&mut world, n)?;
    world.peers.first_mut().ok_or("no device")?.driven.published = Some(Vec::new());
    let mut cursors = [Some(Value::Null), Some(Value::Null)];
    let mut loaded = [0; 2];
    let mut steps = Vec::new();
    let middle = u32::try_from(n / 128).map_err(|_| "a step fits u32")?;
    // List 0's page ids at the middle step and the steps `LATER` past it, by their distance.
    let mut kept = BTreeMap::new();
    // List 0's first row at each step.
    let mut firsts = Vec::new();
    for step in 0u32.. {
        if cursors.iter().all(Option::is_none) {
            break;
        }
        let before = counted(&mut world)?;
        let peer = world.peers.first_mut().ok_or("no device")?;
        let provider = peer.provider;
        let from = peer.driven.published.as_ref().map_or(0, Vec::len);
        let mut watches = Vec::new();
        for (at, name) in (0u32..).zip(LISTS) {
            let Some(Some(cursor)) = cursors.get(at as usize) else {
                continue;
            };
            let opts = object(&[
                ("numItems", Value::Float64(PAGE)),
                ("cursor", cursor.clone()),
            ]);
            watches.push(CoreInput::Watch {
                watch: WATCHES + 2 * step + at,
                provider,
                request: request(
                    CallKind::Query,
                    name,
                    &object(&[("space", space.clone()), ("paginationOpts", opts)]),
                ),
                hosted: true,
            });
        }
        peer.driven.drive(watches)?;
        world.settle()?;
        let after = counted(&mut world)?;
        let mut spent = [0; 6];
        for ((slot, to), from) in spent.iter_mut().zip(after).zip(before) {
            *slot = to.saturating_sub(from);
        }
        steps.push(spent);
        for (at, cursor) in (0u32..).zip(cursors.iter_mut()) {
            if cursor.is_none() {
                continue;
            }
            let page = answered(&world, from, WATCHES + 2 * step + at)
                .ok_or_else(|| format!("{} answered no page at step {step}", LISTS[at as usize]))?;
            if let (Some(Value::Array(rows)), Some(count)) =
                (page.get("page"), loaded.get_mut(at as usize))
            {
                *count += u64::try_from(rows.len()).unwrap_or(u64::MAX);
                if at == 0
                    && let Some(Value::String(id)) = rows.first().and_then(|row| row.get("_id"))
                {
                    firsts.push(id.clone());
                }
                let past = step.wrapping_sub(middle);
                if at == 0 && (past == 0 || LATER.contains(&past)) {
                    let ids = rows
                        .iter()
                        .filter_map(|row| match row.get("_id") {
                            Some(Value::String(id)) => Some(id.clone()),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    kept.insert(past, ids);
                }
            }
            *cursor = match page.get("isDone") {
                Some(Value::Boolean(true)) => None,
                _ => Some(
                    page.get("continueCursor")
                        .cloned()
                        .ok_or("a page has no continueCursor")?,
                ),
            };
        }
    }
    let held = WATCHES + 2 * (middle + LATER[1]);
    let brim = if n == SIZES[0] {
        Some(brimmed(&mut world)?)
    } else {
        None
    };
    let controls = controlled(&mut world, &space, &kept, held)?;
    let edged = match brim {
        Some(last) => edged(&mut world, last, &firsts)?,
        None => Vec::new(),
    };
    let recovered = recovered(&mut world, &space)?;
    world.socket.close();
    Ok((steps, loaded, controls, recovered, edged))
}

/// Alice's `blocks:remove` of [`KEYS`] keys and one of `last` bytes, none a block's, once the
/// deployment answered it: refused where the deployment refused it.
fn removing(world: &mut World, last: usize) -> Result<Value, String> {
    let before = world.socket.rejected()?.len();
    let answered = sent(world, last)?;
    match world.socket.rejected()?.get(before..) {
        Some([]) | None => Ok(answered),
        Some(refused) => Err(refused
            .iter()
            .map(|each| format!("{} {}", each["path"], each["code"]))
            .collect::<Vec<_>>()
            .join(", ")),
    }
}

fn sent(world: &mut World, last: usize) -> Result<Value, String> {
    let mut keys: Vec<Value> = (0..KEYS)
        .map(|n| Value::String(format!("{n:0>KEY$}")))
        .collect();
    keys.push(Value::String("k".repeat(last)));
    world.call(
        0,
        CallKind::Mutation,
        "blocks:remove",
        &object(&[("blocks", Value::Array(keys))]),
    )
}

/// An empty `blocks:remove`, a push of the smallest call Alice makes.
fn pushed(world: &mut World) -> Result<(), String> {
    called(
        world,
        &[(
            "blocks:remove",
            object(&[("blocks", Value::Array(Vec::new()))]),
        )],
    )
}

/// The last key's length of the largest [`removing`] that lands with no ask staged.
fn brimmed(world: &mut World) -> Result<usize, String> {
    for _ in 0..2 {
        pushed(world)?;
    }
    let (mut low, mut high) = (0, value::Limits::FUNCTION_ARGUMENT_BYTES + 1 - KEYS * KEY);
    removing(world, low)
        .map_err(|refused| format!("a call well within the argument limit: {refused}"))?;
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if removing(world, mid).is_ok() {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(low)
}

/// The deployment's asks rows, each slot's digest.
fn asked(world: &mut World) -> Result<BTreeMap<String, String>, String> {
    Ok(world
        .socket
        .rows("asks")?
        .iter()
        .map(|row| (row["slot"].to_string(), row["digest"].to_string()))
        .collect())
}

/// The slots whose digest `now` holds and `before` did not, or what dropped a row `before` held.
fn paid(
    before: &BTreeMap<String, String>,
    now: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    if let Some(slot) = before.keys().find(|slot| !now.contains_key(*slot)) {
        return Err(format!("the asks row of slot {slot} was dropped"));
    }
    Ok(now
        .iter()
        .filter(|(slot, digest)| before.get(*slot) != Some(*digest))
        .map(|(slot, digest)| (slot.clone(), digest.clone()))
        .collect())
}

/// docs/spec/sync/pages.yaml, Unreturned: with [`STAGED`] pages' asks staged by Alice's other
/// client's trashes, the largest call that lands alone lands, carrying fewer asks than are staged;
/// a later small call pays every staged ask; and [`BRIM`] bytes more than that call is refused
/// typed. What failed.
fn edged(world: &mut World, last: usize, firsts: &[String]) -> Result<Vec<String>, String> {
    // The controls' restore leaves its page's ask to the device's next push.
    pushed(world)?;
    world.socket.seat(ELSEWHERE);
    for (request, at) in (1u32..).zip(FIRST..FIRST + STAGED) {
        let id = firsts
            .get(at as usize)
            .ok_or_else(|| format!("no page {at} held"))?;
        let trashed = world.socket.sent(
            false,
            &serde_json::json!({ "type": "Mutation", "requestId": request, "udfPath": "pages:trash", "args": [{ "id": id }] }),
        );
        if !trashed?
            .iter()
            .any(|frame| frame["type"] == "MutationResponse" && frame["success"] == true)
        {
            world.socket.seat(0);
            return Err("Alice's other client could not trash a row".to_owned());
        }
    }
    world.socket.seat(0);
    world.settle()?;
    let mut red = Vec::new();
    let before = asked(world)?;
    if let Err(refused) = removing(world, last) {
        red.push(format!(
            "the largest call that lands alone, made with pages' asks staged, was refused: {refused}"
        ));
    }
    let edge = paid(&before, &asked(world)?)?;
    if edge.len() >= STAGED as usize {
        red.push(format!(
            "the largest call that lands alone carried {} asks with {STAGED} staged",
            edge.len()
        ));
    }
    pushed(world)?;
    let later = paid(&before, &asked(world)?)?;
    if later.len() != STAGED as usize {
        red.push(format!(
            "a later push left {} of the {STAGED} staged asks paid",
            later.len()
        ));
    }
    if let Some(slot) = edge
        .iter()
        .find(|(slot, digest)| later.get(*slot) != Some(*digest))
    {
        red.push(format!(
            "a later push replaced the ask of slot {} the call at the edge paid",
            slot.0
        ));
    }
    match removing(world, last + BRIM) {
        Ok(_) => red.push(format!(
            "a call {BRIM} bytes past the largest that lands landed"
        )),
        Err(refused) if refused.contains("EMBEDDED_INADMISSIBLE") => {}
        Err(refused) => red.push(format!(
            "a call {BRIM} bytes past the largest that lands was refused untyped: {refused}"
        )),
    }
    Ok(red)
}

/// Every page held, a page filled into another space, the middle page's first row retitled, then
/// the first row two pages on, and every row of the page after it trashed and its first restored.
/// The restore runs on the deployment alone, so the emptied page's ask rides the device's next push
/// (docs/spec/sync/pages.yaml, Unreturned); a restore of the page's second row from Alice's other
/// client, the device writing nothing more, still reaches `held`, the watch of that page.
fn controlled(
    world: &mut World,
    space: &Value,
    kept: &BTreeMap<u32, Vec<String>>,
    held: u32,
) -> Result<Controls, String> {
    let first = |past: u32| {
        kept.get(&past)
            .and_then(|ids| ids.first())
            .cloned()
            .ok_or_else(|| format!("no page {past} past the middle"))
    };
    let [twice, emptied] = LATER;
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("shared".to_owned())),
            ("name", Value::String("Apart".to_owned())),
        ]),
    )?;
    let Value::String(apart) = id(&mut world.socket, "spaces", 1)? else {
        return Err("a space id is a string".to_owned());
    };
    world.settle()?;
    let before = reran(world)?;
    world.socket.write(
        "samples:filled",
        &serde_json::json!({ "space": apart, "from": 0, "count": 1 }),
    )?;
    world.settle()?;
    let unrelated = reran(world)? - before;
    let before = reran(world)?;
    retitle(world, space, &[(first(0)?, "Moved".to_owned())])?;
    let relevant = reran(world)? - before;
    let before = reran(world)?;
    retitle(world, space, &[(first(twice)?, "Moved again".to_owned())])?;
    let beyond = reran(world)? - before;
    let trashed: Vec<_> = kept
        .get(&emptied)
        .into_iter()
        .flatten()
        .map(|id| ("pages:trash", object(&[("id", Value::String(id.clone()))])))
        .collect();
    called(world, &trashed)?;
    let before = reran(world)?;
    called(
        world,
        &[(
            "pages:restore",
            object(&[("id", Value::String(first(emptied)?))]),
        )],
    )?;
    let restored = reran(world)? - before;
    world.socket.seat(ELSEWHERE);
    world.socket.sent(
        true,
        &serde_json::json!({ "type": "Authenticate", "tokenType": "User", "value": token("alice"), "baseVersion": 0 }),
    )?;
    let again = kept
        .get(&emptied)
        .and_then(|ids| ids.get(1))
        .cloned()
        .ok_or("the emptied page held one row")?;
    let restoring = world.socket.sent(
        false,
        &serde_json::json!({ "type": "Mutation", "requestId": 0, "udfPath": "pages:restore", "args": [{ "id": again }] }),
    );
    world.socket.seat(0);
    if !restoring?
        .iter()
        .any(|frame| frame["type"] == "MutationResponse" && frame["success"] == true)
    {
        return Err("Alice's other client could not restore a row".to_owned());
    }
    world.settle()?;
    let shown = answered(world, 0, held).ok_or("the emptied page's watch published no page")?;
    let listed: Vec<_> = match shown.get("page") {
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(|row| row.get("_id"))
            .cloned()
            .collect(),
        _ => Vec::new(),
    };
    if listed != [Value::String(first(emptied)?), Value::String(again)] {
        return Err(format!(
            "a device that wrote nothing after its restore listed {listed:?} on the emptied page, not its restore and Alice's other client's"
        ));
    }
    Ok([unrelated, relevant, beyond, restored])
}

/// Alice's other client, a session of the socket's own.
const ELSEWHERE: u32 = 10;

/// A session of the socket's own, apart from every device's.
const JOURNALED: u32 = 9;

/// docs/spec/queries/pagination.yaml, Journal: a subscription whose run pages and then fails is
/// answered `QueryFailed` with the end that page journaled, as Convex's sync worker answers it.
fn journaled(program: &str) -> Result<bool, String> {
    let mut socket = Socket::open(program)?;
    for n in 0..3 {
        socket.write(
            "titles:seed",
            &serde_json::json!({ "run": "journaled", "n": n, "title": "t" }),
        )?;
    }
    socket.fail(Some("titles:paged"))?;
    socket.seat(JOURNALED);
    let added = socket.sent(
        true,
        &serde_json::json!({
            "type": "ModifyQuerySet",
            "baseVersion": 0,
            "newVersion": 1,
            "modifications": [{
                "type": "Add",
                "queryId": 0,
                "udfPath": "titles:paged",
                "args": [{ "run": "journaled", "paginationOpts": { "numItems": 2, "cursor": null } }],
            }],
        }),
    )?;
    socket.close();
    Ok(added
        .iter()
        .flat_map(|frame| frame["modifications"].as_array().into_iter().flatten())
        .any(|change| change["type"] == "QueryFailed" && change["journal"].is_string()))
}

/// The changes the deployment answers `frame` with on session `JOURNALED`, its connection open,
/// as a client's own socket sends and reads them.
fn answered_to(
    socket: &mut Socket,
    frame: &serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    socket.seat(JOURNALED);
    let frames = socket.sent(false, frame);
    socket.seat(0);
    Ok(frames?
        .iter()
        .flat_map(|frame| frame["modifications"].as_array().into_iter().flatten())
        .cloned()
        .collect())
}

/// The last of `changes` the deployment answered query `id` with.
fn of(changes: &[serde_json::Value], id: u32) -> serde_json::Value {
    changes
        .iter()
        .rfind(|change| change["queryId"] == id)
        .cloned()
        .unwrap_or_default()
}

/// docs/spec/queries/pagination.yaml, Journal: another client of Alice's holds the list's second
/// page; signed in as Bob, no member, it fails before it pages and journals nothing, so once Alice
/// trashes one of its rows and signs in again it reads its 64 afresh, not to the end its first
/// answer pinned, as Convex's sync worker replaces a subscription's journal with each run's. The
/// rows the recovered page listed.
fn recovered(world: &mut World, space: &Value) -> Result<usize, String> {
    let Value::String(space) = space else {
        return Err("a space id is a string".to_owned());
    };
    let signed = |user: &str, version: u32| serde_json::json!({ "type": "Authenticate", "tokenType": "User", "value": token(user), "baseVersion": version });
    let listed = |version: u32, id: u32, cursor: &serde_json::Value| {
        serde_json::json!({ "type": "ModifyQuerySet", "baseVersion": version, "newVersion": version + 1, "modifications": [{
            "type": "Add",
            "queryId": id,
            "udfPath": "pages:list",
            "args": [{ "space": space, "paginationOpts": { "numItems": PAGE, "cursor": cursor } }],
        }] })
    };
    world.socket.seat(JOURNALED);
    world.socket.sent(true, &signed("alice", 0))?;
    world.socket.seat(0);
    let first = answered_to(&mut world.socket, &listed(0, 0, &serde_json::Value::Null))?;
    let cursor = of(&first, 0)["value"]["continueCursor"].clone();
    let second = answered_to(&mut world.socket, &listed(1, 1, &cursor))?;
    let Some(trashed) = of(&second, 1)["value"]["page"][6]["_id"]
        .as_str()
        .map(str::to_owned)
    else {
        return Err(format!("the second page answered {}", of(&second, 1)));
    };
    let failed = answered_to(&mut world.socket, &signed("bob", 1))?;
    if of(&failed, 1)["type"] != "QueryFailed" {
        return Err(format!(
            "the second page, signed in as Bob, answered {}",
            of(&failed, 1)
        ));
    }
    called(
        world,
        &[("pages:trash", object(&[("id", Value::String(trashed))]))],
    )?;
    let again = answered_to(&mut world.socket, &signed("alice", 2))?;
    of(&again, 1)["value"]["page"]
        .as_array()
        .map(Vec::len)
        .ok_or_else(|| format!("the recovered second page answered {}", of(&again, 1)))
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a mean of counts far below 2^52 is reported, not compared exactly"
)]
fn mean(steps: &[Step]) -> [f64; 6] {
    let mut sum = [0.0; 6];
    for step in steps {
        for (slot, count) in sum.iter_mut().zip(step) {
            *slot += *count as f64;
        }
    }
    sum.map(|total| total / steps.len().max(1) as f64)
}

/// The counts `to` grows from `from` by more than twofold and by at least [`SLACK`].
fn grown(from: &[f64; 6], to: &[f64; 6]) -> Vec<&'static str> {
    COUNTS
        .iter()
        .zip(from.iter().zip(to))
        .filter(|(_, (from, to))| **to > 2.0 * **from && **to - **from >= SLACK)
        .map(|(name, _)| *name)
        .collect()
}

fn shown(means: &[f64; 6]) -> serde_json::Value {
    COUNTS
        .iter()
        .zip(means)
        .map(|(name, mean)| {
            (
                (*name).to_owned(),
                serde_json::json!((mean * 10.0).round() / 10.0),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale scrolled <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let parent = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    );
    // A child of its own, so a cleanup removes only what this run made.
    let dir = parent.join(format!("scrolled-{}", std::process::id()));
    let made = std::fs::create_dir_all(&parent)
        .and_then(|()| std::fs::DirBuilder::new().mode(0o700).create(&dir));
    if let Err(error) = made {
        return stopped(&format!("{}: {error}", dir.display()));
    }
    let failed = journaled(program);
    let outcome = SIZES
        .iter()
        .map(|n| scrolled(pack, program, &dir, *n).map(|scrolled| (*n, scrolled)))
        .collect::<Result<Vec<_>, String>>();
    std::fs::remove_dir_all(&dir).ok();
    let sizes = match outcome {
        Ok(sizes) => sizes,
        Err(error) => {
            return stopped(&error);
        }
    };
    let mut red = Vec::new();
    match failed {
        Ok(true) => {}
        Ok(false) => red.push(
            "a run that paged and then failed was answered QueryFailed without its page's journal"
                .to_owned(),
        ),
        Err(error) => red.push(error),
    }
    let mut whole = Vec::new();
    for (n, (steps, loaded, controls, recovered, edged)) in &sizes {
        red.extend(edged.iter().map(|each| format!("{n} pages: {each}")));
        let first = mean(steps.get(..ENDS.min(steps.len())).unwrap_or_default());
        let last = mean(
            steps
                .get(steps.len().saturating_sub(ENDS)..)
                .unwrap_or_default(),
        );
        let all = mean(steps);
        println!(
            "scrolled {}",
            serde_json::json!({ "pages": n, "steps": steps.len(), "rows loaded": loaded, "first steps": shown(&first), "last steps": shown(&last), "every step": shown(&all), "reruns of a write outside the space, a retitle of the middle page's first row, one two pages on, and a restore into an emptied page": controls })
        );
        if loaded
            .iter()
            .any(|rows| usize::try_from(*rows).ok() != Some(*n))
        {
            red.push(format!("{n} pages: the lists loaded {loaded:?} rows"));
        }
        let grew = grown(&first, &last);
        if !grew.is_empty() {
            red.push(format!(
                "{n} pages: a last step costs more than twice a first in {grew:?}"
            ));
        }
        if *recovered != 64 {
            red.push(format!(
                "{n} pages: a held page that failed before it paged then recovered listed {recovered} rows, where Convex lists 64"
            ));
        }
        if *controls != CONVEX {
            red.push(format!(
                "{n} pages: a write outside the space, a retitle of the middle page's first row, one two pages on and a restore into an emptied page reran {controls:?} held pages, where Convex reruns {CONVEX:?}"
            ));
        }
        whole.push((n, all));
    }
    if let [(small, from), .., (large, to)] = whole.as_slice() {
        let grew = grown(from, to);
        if !grew.is_empty() {
            red.push(format!(
                "a step at {large} pages costs more than twice one at {small} in {grew:?}"
            ));
        }
    }
    println!(
        "gate {}",
        serde_json::json!({ "gate": GATE, "pass": red.is_empty(), "red": red })
    );
    if red.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

const GATE: &str = "scrolled: a list scrolled through 10,000 and 100,000 pages loads every row, its last step and a step at the larger size cost at most twice a first, a held page that failed keeps its journal and recovers whole, and writes rerun the held pages Convex reruns";

/// The row could not scroll: its gate red with why.
fn stopped(error: &str) -> ExitCode {
    println!(
        "gate {}",
        serde_json::json!({ "gate": GATE, "pass": false, "red": [error] })
    );
    ExitCode::FAILURE
}
