//! `spelled <pack> <socket> [dir]`: reads whose answer turns on how a row's id is spelled, over the
//! bench application's deployment in process as `paired.rs` plays it. Alice's device and Bob's
//! insert `ROWS` rows by turns, so their hosted ids sort in one order and their lineages in another
//! (docs/spec/storage/ids.md, First). Each row is then named by a `v.id` field under an index, by an
//! indexed `v.string()`, and a plain mutation keys a record by one's hosted id, then by both its
//! ids. Every read answers its rows whole, so the device's own run may answer it
//! (docs/spec/queries/watches.yaml, Unreturned), is asked twice online, the world settled between,
//! where plain Convex answers what the deployment's own run does, and then offline.

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::{Driven, Peer, World, object};
use crate::scale::scratch;

const RUN: &str = "spelled";
const ROWS: u32 = 6;
/// The `n` of the first row whose `run` holds an id.
const KEPT: u32 = 100;

/// The reads each shape made online, and those that answered other than the deployment's own run.
#[derive(Default)]
struct Shape {
    reads: u64,
    apart: Vec<String>,
    /// The same reads offline, reported, and gated only of a range whose row the device edited: a
    /// device orders by its own ids there.
    offline: Vec<String>,
}

/// A read and what plain Convex answers it, each shown as the numbers `shown` makes of it.
struct Ask<'a> {
    name: &'a str,
    args: &'a Value,
    expected: &'a [f64],
    shown: &'a dyn Fn(&Value) -> Vec<f64>,
}

impl Shape {
    fn read(
        &mut self,
        world: &mut World,
        (at, online): (usize, bool),
        ask: &Ask<'_>,
    ) -> Result<(), String> {
        for _ in 0..if online { 2 } else { 1 } {
            let read = (ask.shown)(&world.call(at, CallKind::Query, ask.name, ask.args)?);
            self.reads += u64::from(online);
            if read != ask.expected {
                let found = if online {
                    &mut self.apart
                } else {
                    &mut self.offline
                };
                found.push(format!(
                    "device {at} reads {read:?}, Convex {:?}",
                    ask.expected
                ));
            }
            world.settle()?;
        }
        Ok(())
    }

    /// `ask`'s rows whatever their order, each as often as it comes back: offline a device orders by
    /// its own ids.
    fn members(
        &mut self,
        world: &mut World,
        to: (usize, bool),
        ask: &Ask<'_>,
    ) -> Result<(), String> {
        let sorted = |mut numbers: Vec<f64>| {
            numbers.sort_by(f64::total_cmp);
            numbers
        };
        let members = Ask {
            expected: &sorted(ask.expected.to_vec()),
            shown: &|read| sorted((ask.shown)(read)),
            ..*ask
        };
        self.read(world, to, &members)
    }
}

#[derive(Default)]
struct Spelled {
    /// Counts under the `_id` of a row whose record holds its hosted id alone, then both its ids.
    keyed: Shape,
    both: Shape,
    /// The order of an index on a `v.id` field.
    ranked: Shape,
    /// The ranges of an index on a `v.string()` past a row's `_id`, and below one.
    past: Shape,
    below: Shape,
    /// The rows of the same ranges, in any order, as Alice's device reads them offline, a row of the
    /// first edited there.
    edited: Shape,
}

fn seed(world: &mut World, at: usize, run: &str, n: u32) -> Result<(), String> {
    let args = object(&[
        ("run", Value::String(run.to_owned())),
        ("from", Value::Float64(f64::from(n))),
        ("count", Value::Float64(1.0)),
        ("body", Value::String("x".to_owned())),
    ]);
    world.call(at, CallKind::Mutation, "nests:seed", &args)?;
    world.settle()
}

/// The rows' ids, by `n`, as device `at` reads them.
fn ids(world: &mut World, at: usize) -> Result<Vec<String>, String> {
    let args = object(&[("run", Value::String(RUN.to_owned()))]);
    let read = world.call(at, CallKind::Query, "nests:list", &args)?;
    let Value::Array(rows) = &read else {
        return Err(format!("device {at} lists {read:?}"));
    };
    let ids = rows
        .iter()
        .filter_map(|row| row.get("_id").and_then(Value::as_str).map(str::to_owned))
        .collect::<Vec<_>>();
    if ids.len() != ROWS as usize {
        return Err(format!("device {at} lists {read:?}"));
    }
    Ok(ids)
}

/// The rows' hosted ids, by `n`.
fn hosted(world: &mut World) -> Result<Vec<String>, String> {
    let rows = world.socket.rows("nests")?;
    (0..ROWS)
        .map(|n| {
            rows.iter()
                .find(|row| row["run"] == RUN && row["n"].as_f64() == Some(f64::from(n)))
                .and_then(|row| row["_id"].as_str().map(str::to_owned))
                .ok_or_else(|| format!("the deployment holds no row {n}"))
        })
        .collect()
}

fn number(row: &Value, field: &str) -> Option<f64> {
    match row.get(field)? {
        Value::Float64(n) => Some(*n),
        _ => None,
    }
}

/// Row 0's record, written by a plain mutation.
fn spend(world: &mut World, holder: &str, value: &serde_json::Value) -> Result<(), String> {
    world.socket.write(
        "raw:spent",
        &serde_json::json!({ "id": holder, "value": value }),
    )?;
    world.settle()
}

/// Alice's edit of the row numbered `n` that `ask` answers, which leaves it in its place.
fn edit(world: &mut World, ask: &Ask<'_>, n: f64) -> Result<(), String> {
    let read = world.call(0, CallKind::Query, ask.name, ask.args)?;
    let Value::Array(rows) = &read else {
        return Err(format!("{} answers {read:?}", ask.name));
    };
    let id = rows
        .iter()
        .find(|row| number(row, "n") == Some(n))
        .and_then(|row| row.get("_id"))
        .ok_or_else(|| format!("{} answers no row {n}", ask.name))?;
    let args = object(&[
        ("id", id.clone()),
        ("value", Value::String("edited".to_owned())),
    ]);
    world
        .call(0, CallKind::Mutation, "joined:denied", &args)
        .map(drop)
}

/// The rows by `n`, each by its id as both devices read it and by its hosted one, and the order the
/// hosted ids sort in.
struct Rows {
    ids: Vec<String>,
    hosted: Vec<String>,
    order: Vec<u32>,
}

/// Both devices' rows, each named by a pair and by another row's `run`.
fn laid(pack: &str, program: &str, dir: &Path) -> Result<(World, Rows), String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    for n in 0..ROWS {
        seed(&mut world, n as usize % 2, RUN, n)?;
    }
    // Each device reads the ids it asks by, so no id it was never shown stands in for a row.
    let ids = ids(&mut world, 0)?;
    if self::ids(&mut world, 1)? != ids {
        return Err("the devices read the rows by other ids".to_owned());
    }
    let hosted = hosted(&mut world)?;
    let mut order = (0..ROWS).collect::<Vec<_>>();
    order.sort_by_key(|&n| &hosted[n as usize]);
    let mut lineages = order.clone();
    lineages.sort_by_key(|&n| &ids[n as usize]);
    if order == lineages {
        return Err("the rows' two ids sort alike".to_owned());
    }
    for (n, id) in (0..ROWS).zip(&ids) {
        let pair = object(&[
            ("one", Value::String(id.clone())),
            ("two", Value::String(ids[0].clone())),
        ]);
        world.call(0, CallKind::Mutation, "joined:paired", &pair)?;
        world.settle()?;
        seed(&mut world, 0, id, KEPT + n)?;
    }
    Ok((world, Rows { ids, hosted, order }))
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Spelled, String> {
    let (mut world, Rows { ids, hosted, order }) = laid(pack, program, dir)?;
    let mut found = Spelled::default();
    let tallied = object(&[
        ("holder", Value::String(ids[0].clone())),
        ("other", Value::String(ids[1].clone())),
    ]);
    let middle = ROWS as usize / 2;
    let bound = |at: usize, below: bool| {
        object(&[
            ("id", Value::String(ids[order[at] as usize].clone())),
            ("below", Value::Boolean(below)),
        ])
    };
    let count = Ask {
        name: "joined:tallied",
        args: &tallied,
        expected: &[1.0],
        shown: &|read| number(read, "count").into_iter().collect(),
    };
    let sorted = order.iter().map(|&n| f64::from(n)).collect::<Vec<_>>();
    let ranked = Ask {
        name: "joined:ranked",
        args: &object(&[]),
        expected: &sorted,
        shown: &|read| {
            let Value::Array(pairs) = read else {
                return Vec::new();
            };
            pairs
                .iter()
                .filter_map(|pair| {
                    let one = pair.get("one").and_then(Value::as_str)?;
                    (0..ROWS).zip(&ids).find(|(_, id)| *id == one)
                })
                .map(|(n, _)| f64::from(n))
                .collect()
        },
    };
    let kept = |sorted: &[f64]| {
        sorted
            .iter()
            .map(|n| f64::from(KEPT) + n)
            .collect::<Vec<_>>()
    };
    let holding = |read: &Value| {
        let Value::Array(rows) = read else {
            return Vec::new();
        };
        rows.iter()
            .filter_map(|row| number(row, "n"))
            .filter(|n| *n >= f64::from(KEPT))
            .collect()
    };
    let past = Ask {
        name: "joined:beside",
        args: &bound(middle - 1, false),
        expected: &kept(&sorted[middle..]),
        shown: &holding,
    };
    let below = Ask {
        name: "joined:beside",
        args: &bound(middle, true),
        expected: &kept(&sorted[..middle]),
        shown: &holding,
    };
    let passes = [(0, true), (1, true), (0, false), (1, false)];
    spend(
        &mut world,
        &hosted[0],
        &serde_json::json!({ &hosted[1]: 1 }),
    )?;
    for to in passes {
        world.network(to.0, to.1)?;
        found.keyed.read(&mut world, to, &count)?;
        found.ranked.read(&mut world, to, &ranked)?;
        found.past.read(&mut world, to, &past)?;
        found.below.read(&mut world, to, &below)?;
    }
    edit(&mut world, &past, f64::from(KEPT) + sorted[middle])?;
    for ask in [&past, &below] {
        found.edited.members(&mut world, (0, false), ask)?;
    }
    for at in [0, 1] {
        world.network(at, true)?;
    }
    world.settle()?;
    spend(
        &mut world,
        &hosted[0],
        &serde_json::json!({ &hosted[1]: 1, &ids[1]: 2 }),
    )?;
    for to in passes {
        world.network(to.0, to.1)?;
        found.both.read(&mut world, to, &count)?;
    }
    world.socket.close();
    Ok(found)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale spelled <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "spelled");
    let measured = std::fs::create_dir_all(dir.parent().unwrap_or(&dir))
        .and_then(|()| std::fs::create_dir(&dir))
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let measured = measured(pack, program, &dir);
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let found = match measured {
        Ok(found) => found,
        Err(error) => {
            eprintln!("spelled: {error}");
            return ExitCode::FAILURE;
        }
    };
    let passes = [
        (
            "online reads of a record by a row's `_id`, its key that row's hosted id, apart from the deployment's",
            found.keyed.apart.len(),
            found.keyed,
        ),
        (
            "online reads of a record by a row's `_id`, keyed by both the row's ids, apart from the deployment's",
            found.both.apart.len(),
            found.both,
        ),
        (
            "online reads in the order of an index on a v.id field apart from the deployment's",
            found.ranked.apart.len(),
            found.ranked,
        ),
        (
            "online reads of a v.string() index past a row's `_id` apart from the deployment's",
            found.past.apart.len(),
            found.past,
        ),
        (
            "online reads of a v.string() index below a row's `_id` apart from the deployment's",
            found.below.apart.len(),
            found.below,
        ),
        (
            "offline reads of those ranges, a row of one edited on the device, apart from plain Convex's",
            found.edited.offline.len(),
            found.edited,
        ),
    ]
    .map(|(name, apart, shape)| {
        println!(
            "spelled {}",
            serde_json::json!({ "gate": name, "reads": shape.reads, "apart": shape.apart, "offline": shape.offline })
        );
        bench_trace::exact("", name, "reads", apart as u64, 0)
    });
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
