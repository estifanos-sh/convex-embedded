//! `removed <pack> <socket> [dir]`: optional fields a device removes, over the bench
//! application's deployment in process as `paired.rs` plays it. Alice's device holds one `borns`
//! row per optional field (a collaborative text, doc and count, and a plain string) and way of
//! removing it, each holding all four, landed online and each watched. Online, and in a second
//! world offline, she removes the field, by a patch naming it `undefined` or by a replace that
//! leaves it out (`borns:unset`), as Convex removes a field either way (docs/spec/fields/log.yaml,
//! Removed): it is absent from her store's read at once, from the deployment's row once she is
//! online and synced, and from her store's read then, while a patch leaves the row's other fields
//! standing.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::Value;

use super::{World, object, request};

const FIELDS: [&str; 4] = ["text", "doc", "count", "tag"];
const HOWS: [&str; 2] = ["patch", "replace"];

fn run_of(field: &str, how: &str) -> String {
    format!("removed-{field}-{how}")
}

/// The fields of `row` among [`FIELDS`] that are absent and present, where `field` is the removed
/// one: whether it is absent, and how many of the others stand.
fn judged(row: Option<&Value>, field: &str) -> (bool, u64) {
    let Some(row) = row else {
        return (false, 0);
    };
    let others = FIELDS
        .iter()
        .filter(|other| **other != field && row.get(other).is_some())
        .count() as u64;
    (row.get(field).is_none(), others)
}

/// The same of a deployment row.
fn hosted(row: Option<&serde_json::Value>, field: &str) -> (bool, u64) {
    let Some(row) = row else {
        return (false, 0);
    };
    let others = FIELDS
        .iter()
        .filter(|other| **other != field && row.get(other).is_some())
        .count() as u64;
    (row.get(field).is_none(), others)
}

type Counted = Vec<(String, &'static str, u64, u64)>;

/// Device 0's read of row `id`, none while it loads.
fn read(world: &mut World, id: &Value) -> Result<Option<Value>, String> {
    world.loaded(
        0,
        CallKind::Query,
        "borns:row",
        &object(&[("id", id.clone())]),
    )
}

/// One full `borns` row per field and way of removing it, landed and watched: each its field, its
/// way and its id.
fn seeded(world: &mut World) -> Result<Vec<(&'static str, &'static str, Value)>, String> {
    let mut ids = Vec::new();
    for field in FIELDS {
        for how in HOWS {
            let id = world.call(
                0,
                CallKind::Mutation,
                "borns:insert",
                &object(&[
                    ("run", Value::String(run_of(field, how))),
                    ("how", Value::String("replace".to_owned())),
                    ("field", Value::String("text".to_owned())),
                    ("last", Value::String("seed".to_owned())),
                ]),
            )?;
            world.call(
                0,
                CallKind::Mutation,
                "borns:put",
                &object(&[
                    ("id", id.clone()),
                    ("field", Value::String("tag".to_owned())),
                    ("value", Value::String("tagged".to_owned())),
                ]),
            )?;
            ids.push((field, how, id));
        }
    }
    // Each row held by a watch of it, as an app showing it holds it, so her store covers its read
    // offline (Principle 4).
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    let watches = (100..)
        .zip(&ids)
        .map(|(watch, (_, _, id))| CoreInput::Watch {
            watch,
            provider,
            request: request(CallKind::Query, "borns:row", &object(&[("id", id.clone())])),
            hosted: true,
        });
    peer.driven.drive(watches.collect())?;
    world.settle()?;
    Ok(ids)
}

fn measured(pack: &str, program: &str, dir: &Path, offline: bool) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let ids = seeded(&mut world)?;
    if offline {
        world.network(0, false)?;
    }
    let mut shown = 0;
    for (field, how, id) in &ids {
        world.loaded(
            0,
            CallKind::Mutation,
            "borns:unset",
            &object(&[
                ("id", id.clone()),
                ("field", Value::String((*field).to_owned())),
                ("how", Value::String((*how).to_owned())),
            ]),
        )?;
        shown += u64::from(judged(read(&mut world, id)?.as_ref(), field).0);
    }
    if offline {
        world.network(0, true)?;
    }
    world.settle()?;
    let rows = world.socket.rows("borns")?;
    let (mut synced, mut deployed, mut kept, mut kept_deployed) = (0, 0, 0, 0);
    for (field, how, id) in &ids {
        let (absent, others) = judged(read(&mut world, id)?.as_ref(), field);
        synced += u64::from(absent);
        let run = run_of(field, how);
        let (gone, standing) = hosted(rows.iter().find(|row| row["run"] == run.as_str()), field);
        deployed += u64::from(gone);
        if *how == "patch" {
            kept += others;
            kept_deployed += standing;
        }
    }
    world.socket.close();
    let all = (FIELDS.len() * HOWS.len()) as u64;
    let others = (FIELDS.len() * (FIELDS.len() - 1)) as u64;
    let world = if offline { "offline" } else { "online" };
    let named = |what: &str| format!("{what}, removed {world}");
    Ok(vec![
        (
            named("removed fields absent from the device's read at once"),
            "fields",
            shown,
            all,
        ),
        (
            named("removed fields absent from the deployment's row"),
            "fields",
            deployed,
            all,
        ),
        (
            named("removed fields absent from the device's read once synced"),
            "fields",
            synced,
            all,
        ),
        (
            named("other fields a patch left on the device's row"),
            "fields",
            kept,
            others,
        ),
        (
            named("other fields a patch left on the deployment's row"),
            "fields",
            kept_deployed,
            others,
        ),
    ])
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale removed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("removed"),
        PathBuf::from,
    );
    let mut pass = true;
    for offline in [false, true] {
        let at = dir.join(if offline { "offline" } else { "online" });
        let measured = measured(pack, program, &at, offline);
        std::fs::remove_dir_all(&at).ok();
        let counted = match measured {
            Ok(counted) => counted,
            Err(error) => {
                eprintln!("removed: {error}");
                return ExitCode::FAILURE;
            }
        };
        for (name, unit, count, bound) in counted {
            pass &= bench_trace::exact("core removed fields", &name, unit, count, bound);
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
