//! `twice <pack> <socket> [dir]`: a record keyed by a row's id, counted up as an application's
//! client counts it, over the bench application's deployment in process as `paired.rs` plays it.
//! Alice's device inserts two rows, then `ROUNDS` times reads the first, spreads the record it
//! holds with one more under the second's `_id`, as the device reads both, and writes it back,
//! the world settled between. Plain Convex's client ends on one entry of `ROUNDS`: a row has one
//! id there, so one key (docs/spec/storage/ids.md, First, Reached, Bound). Then the device keeps
//! the second row's `_id` as a plain value, in a `v.any()` field and in an indexed `v.string()`
//! one, and compares each with the row's `_id` once settled, equal on plain Convex.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::{Driven, Peer, World, object};

const RUN: &str = "twice";
const ROUNDS: u32 = 3;

/// What the device and the deployment showed.
struct Counted {
    /// The most keys a record the client built from its own reads held for the one row.
    keys: u64,
    /// Each write's failure.
    refused: Vec<String>,
    /// The record the deployment ends on, and the second row's hosted id, its one key on plain Convex.
    deployment: serde_json::Value,
    hosted: String,
    /// Each record as the client built it, for the report.
    built: Vec<String>,
    kept: Kept,
}

/// Where the second row's `_id`, kept as a plain value, reads apart from that `_id`.
#[derive(Default)]
struct Kept {
    /// In the first row's `v.any()` field.
    any: Vec<String>,
    /// As the `v.string()` a third row is indexed by, asked for online first.
    indexed: Vec<String>,
    /// As that index's first read by a device already offline, which its store's own rows answer.
    fresh: Vec<String>,
}

/// What device `at` reads of the kept id, beside the second row's `_id` as it reads that.
fn apart(world: &mut World, at: usize, when: &str, kept: &mut Kept) -> Result<(), String> {
    let any = read(world, at, 0)?.get("spent").cloned();
    let second = id(&read(world, at, 1)?)?;
    let run = match named(world, at, &second)? {
        Value::Object(row) => row.get("run").cloned(),
        _ => None,
    };
    for (found, held) in [(&mut kept.any, any), (&mut kept.indexed, run)] {
        if held.as_ref().and_then(Value::as_str) != Some(second.as_str()) {
            found.push(format!("{when} reads {held:?}, _id {second}"));
        }
    }
    Ok(())
}

/// The third row, found by the id its `v.string()` holds.
fn named(world: &mut World, at: usize, id: &str) -> Result<Value, String> {
    world.call(
        at,
        CallKind::Query,
        "nests:get",
        &object(&[
            ("run", Value::String(id.to_owned())),
            ("n", Value::Float64(0.0)),
        ]),
    )
}

fn read(world: &mut World, at: usize, n: u32) -> Result<Object, String> {
    let row = world.call(
        at,
        CallKind::Query,
        "nests:get",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(f64::from(n))),
        ]),
    )?;
    match row {
        Value::Object(row) => Ok(row),
        _ => Err(format!("row {n} reads as none")),
    }
}

fn id(row: &Object) -> Result<String, String> {
    row.get("_id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "a row reads no id".to_owned())
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    seed(&mut world, RUN, 2.0)?;
    let mut counted = Counted {
        keys: 0,
        refused: Vec::new(),
        deployment: serde_json::Value::Null,
        hosted: String::new(),
        built: Vec::new(),
        kept: Kept::default(),
    };
    for _ in 0..ROUNDS {
        count(&mut world, &mut counted)?;
    }
    let rows = world.socket.rows("nests")?;
    let held = |n: f64| {
        rows.iter()
            .find(|row| row["run"] == RUN && row["n"].as_f64() == Some(n))
            .ok_or("the deployment holds no such row")
    };
    counted.deployment = held(0.0)?["spent"].clone();
    counted.hosted = String::from(
        held(1.0)?["_id"]
            .as_str()
            .ok_or("a hosted row reads no id")?,
    );
    kept(&mut world, pack, dir, &mut counted.kept)?;
    world.socket.close();
    Ok(counted)
}

/// `count` rows of `run`, inserted by Alice and settled.
fn seed(world: &mut World, run: &str, count: f64) -> Result<(), String> {
    world.call(
        0,
        CallKind::Mutation,
        "nests:seed",
        &object(&[
            ("run", Value::String(run.to_owned())),
            ("from", Value::Float64(0.0)),
            ("count", Value::Float64(count)),
            ("body", Value::String("x".to_owned())),
        ]),
    )?;
    world.settle()
}

/// Alice's write of `row`'s `v.any()` field.
fn spend(world: &mut World, row: &Object, value: Value) -> Result<(), String> {
    let args = object(&[("id", Value::String(id(row)?)), ("value", value)]);
    world
        .call(0, CallKind::Mutation, "joined:denied", &args)
        .map(drop)
}

/// One more under the second row's `_id`, over the record the first holds.
fn count(world: &mut World, counted: &mut Counted) -> Result<(), String> {
    let holder = read(world, 0, 0)?;
    let key = id(&read(world, 0, 1)?)?;
    let mut record = match holder.get("spent") {
        Some(Value::Object(record)) => record.clone(),
        _ => Object::new(),
    };
    let before = match record.get(&key) {
        Some(Value::Float64(count)) => *count,
        _ => 0.0,
    };
    record.insert(key, Value::Float64(before + 1.0));
    counted.keys = counted.keys.max(record.iter().len() as u64);
    counted.built.push(format!("{record:?}"));
    if let Err(refused) = spend(world, &holder, Value::Object(record)) {
        counted.refused.push(refused);
    }
    world.settle()
}

/// The second row's `_id` kept as a plain value, then read by Alice, by Bob, whose device never
/// made the row, and by each offline.
fn kept(world: &mut World, pack: &str, dir: &Path, found: &mut Kept) -> Result<(), String> {
    let holder = read(world, 0, 0)?;
    let second = id(&read(world, 0, 1)?)?;
    spend(world, &holder, Value::String(second.clone()))?;
    seed(world, &second, 1.0)?;
    apart(world, 0, "inserted", found)?;
    let Value::Object(third) = named(world, 0, &second)? else {
        return Err("the third row reads as none".to_owned());
    };
    spend(world, &third, Value::String("patched".to_owned()))?;
    world.settle()?;
    apart(world, 0, "patched", found)?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    apart(world, 1, "bob online", found)?;
    for (at, when) in [(0, "alice offline"), (1, "bob offline")] {
        let peer = world.peer_mut(at)?;
        peer.online = false;
        peer.driven
            .drive(vec![CoreInput::Network { online: false }])?;
        apart(world, at, when, found)?;
        // No query asked this before, so the store's own rows answer it, not a kept answer.
        let fresh = world.call(
            at,
            CallKind::Query,
            "nests:list",
            &object(&[("run", Value::String(second.clone()))]),
        )?;
        let one = matches!(&fresh, Value::Array(rows)
            if matches!(rows.as_slice(), [Value::Object(row)] if row.get("_id") == third.get("_id")));
        if !one {
            found
                .fresh
                .push(format!("{when} finds {fresh:?}, by {second}"));
        }
    }
    Ok(())
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale twice <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args
        .get(2)
        .map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )
        .join(format!("twice-{}", std::process::id()));
    let measured = std::fs::create_dir_all(dir.parent().unwrap_or(&dir))
        .and_then(|()| std::fs::create_dir(&dir))
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let measured = measured(pack, program, &dir);
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let counted = match measured {
        Ok(counted) => counted,
        Err(error) => {
            eprintln!("twice: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "twice {}",
        serde_json::json!({
            "built": counted.built, "refused": counted.refused,
            "deployment": counted.deployment, "hosted": counted.hosted,
            "any": counted.kept.any, "indexed": counted.kept.indexed, "fresh": counted.kept.fresh,
        })
    );
    let whole = counted.deployment.as_object().is_some_and(|record| {
        record.len() == 1
            && record
                .get(&counted.hosted)
                .and_then(serde_json::Value::as_f64)
                == Some(f64::from(ROUNDS))
    });
    let passes = [
        (
            "keys a record built from the device's own reads held for one row",
            "keys",
            counted.keys,
            1,
        ),
        (
            "writes of such a record refused",
            "writes",
            counted.refused.len() as u64,
            0,
        ),
        (
            "records the deployment ends on other than plain Convex's one entry of every count",
            "records",
            u64::from(!whole),
            0,
        ),
        (
            "reads of an id kept in a v.any() apart from its row's `_id`",
            "reads",
            counted.kept.any.len() as u64,
            0,
        ),
        (
            "reads, asked online first, that miss a row indexed by an id kept in a v.string()",
            "reads",
            counted.kept.indexed.len() as u64,
            0,
        ),
        (
            "first reads by an offline device that miss a row indexed by an id kept in a v.string()",
            "reads",
            counted.kept.fresh.len() as u64,
            0,
        ),
    ]
    .map(|(name, unit, count, bound)| bench_trace::exact("", name, unit, count, bound));
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
