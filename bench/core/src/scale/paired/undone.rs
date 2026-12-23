//! `undone <pack> <socket> [dir]`: a call whose run a power cut takes back, over the bench
//! application's deployment in process as `paired.rs` plays it. Bob seats himself in a sealed
//! vault, his host flushes, and his network drops and returns. Before his keys answer again he
//! calls `spreads:seed`, which runs at once, then `vaults:stock` with a sealed argument, which
//! waits on his keys, then `spreads:seed` with no sealed argument, which waits behind it
//! (docs/spec/runtime/kernel.yaml, Loaded). The first call's push follows the one fence of the
//! stretch (docs/spec/storage/durability.md, Marker), which holds both waiting calls. From then on
//! the disk finishes no sync. His keys answer, both run, and their callers hear them. The power
//! goes and leaves his store as it was when the last sync had returned, both calls waiting, and it
//! opens again. Each call inserts once on the deployment, whatever went before the cut
//! (docs/spec/storage/outbox.md, Twice). The control's cut takes back nothing: its store is what it
//! was once both runs were answered. And where Bob's page makes a write that waits on nothing, its
//! run and its client's receipt taken back alike, the page's next worker hands the write over again
//! under the same receipt key, for its stage still holds it (docs/spec/runtime/tabs.yaml, Receipt,
//! Stranded): that write inserts once too.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::Value;

use super::oracle::backup;
use super::parked::{booted, drive, pay, seated, text};
use super::{World, object, rejoined};

const FIRST: &str = "undone-first";
const PLAIN: &str = "undone-plain";
const STOCK: &str = "vaults:stock";
const SEED: &str = "spreads:seed";

/// What the power cut leaves of the device's store.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// The store as the fence before the first push left it, both calls waiting.
    Before,
    /// The store once both runs were answered.
    After,
}

/// What the deployment holds of the two waiting calls, and the records Bob's device pushed.
#[derive(Default)]
struct Undone {
    /// Pushes of either call the device sent before the store's image was taken.
    early: usize,
    sealed: u64,
    plain: u64,
    /// Each call's inserts before the cut.
    landed: [u64; 2],
    pushed: Vec<serde_json::Value>,
    replayed: Vec<serde_json::Value>,
}

/// Each record Bob's device pushed since the last read, but the stretch's first: its function, its
/// mutation id, its writer and its counter there.
fn records(world: &mut World) -> Vec<serde_json::Value> {
    world
        .socket
        .heard
        .replace(Vec::new())
        .unwrap_or_default()
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| frame["type"] == "Mutation" && frame["udfPath"] == "embedded:push")
        .map(|frame| frame["args"][0]["request"].clone())
        .filter(|request| request["record"].is_object() && request["record"]["a"]["run"] != FIRST)
        .map(|request| {
            let record = &request["record"];
            let replica = request["replicaId"].as_str().unwrap_or_default();
            let writer = replica.split('.').next().unwrap_or_default();
            serde_json::json!([record["n"], record["s"], writer, record["c"]])
        })
        .collect()
}

/// The runs of `vaults:stock` and of the plain `spreads:seed` the deployment's rows show.
fn applied(world: &mut World) -> Result<[u64; 2], String> {
    let stocked = world.socket.rows("secrets")?.len().saturating_sub(1);
    Ok([stocked as u64, seeds(world, PLAIN)?])
}

/// The runs of `spreads:seed` for `run` the deployment's rows show.
fn seeds(world: &mut World, run: &str) -> Result<u64, String> {
    Ok(world
        .socket
        .rows("spreads")?
        .iter()
        .filter(|row| row["run"] == run && row["props"]["url"] == "image")
        .count() as u64)
}

/// Bob's store as the disk holds it: every sync it was asked has returned, and none does from now on.
fn frozen(world: &mut World, db: &Path) -> Result<u64, String> {
    let peer = world.peers.get(1).ok_or("no bob")?;
    peer.driven.slow();
    backup(db, false)?;
    Ok(syncs())
}

/// The syncs every store of the process finished, on its core's thread or its sync thread.
fn syncs() -> u64 {
    storage::FILES.read().iter().map(|files| files.syncs).sum()
}

/// The power goes and Bob's store opens again on what [`frozen`] saw, no sync having returned since.
fn cut(world: &mut World, synced: u64) -> Result<(), String> {
    if syncs() != synced {
        return Err("a sync returned after the store's image was taken".to_owned());
    }
    world.restart(1, true, &mut |driven| {
        driven.relaunch_cut(true, &|db| backup(db, true))
    })
}

/// Bob's host flushes, then he writes once and its push follows the stretch's one fence.
fn armed(world: &mut World) -> Result<(), String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let flush = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Flush { call: flush }])?;
    drive(
        world,
        CallKind::Mutation,
        SEED,
        &object(&[("run", text(FIRST)), ("n", Value::Float64(1.0))]),
    )
    .map(drop)
}

/// What the deployment holds of the page's write before the cut and after, and what it was pushed as.
struct Paged {
    landed: u64,
    runs: u64,
    pushed: Vec<serde_json::Value>,
    replayed: Vec<serde_json::Value>,
}

/// Bob's page writes once under a receipt key once a push of his went, the write lands, and a power
/// cut takes back its commit; its page's next worker hands it over again.
fn paged(pack: &str, program: &str, dir: &Path) -> Result<Paged, String> {
    const KEY: &str = "m00000000";
    let mut world = booted(pack, program, dir)?;
    let db = dir.join("bob").join("device.db");
    let ran = (|| -> Result<Paged, String> {
        rejoined::attached(&mut world, "first", 1, &[])?;
        world.socket.heard = Some(Vec::new());
        armed(&mut world)?;
        world.settle()?;
        let synced = frozen(&mut world, &db)?;
        let write = |world: &mut World, provider: u32| -> Result<u64, String> {
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            let call = peer.driven.next_call();
            peer.driven.drive(vec![CoreInput::Call {
                call,
                request: rejoined::seed(0, KEY, provider),
            }])?;
            world.settle()?;
            seeds(world, rejoined::RUN)
        };
        let own = world.peers.get(1).ok_or("no bob")?.provider;
        let landed = write(&mut world, own)?;
        let pushed = records(&mut world);
        cut(&mut world, synced)?;
        let next = rejoined::attached(&mut world, "second", 2, &[KEY.to_owned()])?;
        let runs = write(&mut world, next)?;
        Ok(Paged {
            landed,
            runs,
            pushed,
            replayed: records(&mut world),
        })
    })();
    world.socket.close();
    ran
}

fn measured(pack: &str, program: &str, dir: &Path, image: Cut) -> Result<Undone, String> {
    let mut world = booted(pack, program, dir)?;
    let db = dir.join("bob").join("device.db");
    let ran = (|| -> Result<Undone, String> {
        let (vault, _) = seated(&mut world)?;
        armed(&mut world)?;
        let stock = object(&[
            ("vault", vault),
            ("count", Value::Float64(1.0)),
            ("pay", pay()),
        ]);
        let stocked = drive(&mut world, CallKind::Mutation, STOCK, &stock)?;
        let seeded = drive(
            &mut world,
            CallKind::Mutation,
            SEED,
            &object(&[("run", text(PLAIN)), ("n", Value::Float64(1.0))]),
        )?;
        world.late = Some((1, "query", Vec::new()));
        while world.serve(1)? {}
        let early = records(&mut world).len();
        let mut synced = match image {
            Cut::Before => Some(frozen(&mut world, &db)?),
            Cut::After => None,
        };
        let kept = world.late.take().map_or_else(Vec::new, |(.., kept)| kept);
        world.peers.get_mut(1).ok_or("no bob")?.driven.drive(kept)?;
        world.settle()?;
        for call in [stocked, seeded] {
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            if peer.driven.settled(call).is_none() {
                return Err(format!("call {call} never ran before the cut"));
            }
        }
        let landed = applied(&mut world)?;
        let pushed = records(&mut world);
        if image == Cut::After {
            synced = Some(frozen(&mut world, &db)?);
        }
        cut(&mut world, synced.ok_or("no image of the store")?)?;
        let [sealed, plain] = applied(&mut world)?;
        Ok(Undone {
            early,
            sealed,
            plain,
            landed,
            pushed,
            replayed: records(&mut world),
        })
    })();
    world.socket.close();
    ran
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale undone <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("undone"),
        PathBuf::from,
    );
    let mut passed = true;
    for (name, image) in [("before", Cut::Before), ("after", Cut::After)] {
        let at = dir.join(name);
        let measured = measured(pack, program, &at, image);
        std::fs::remove_dir_all(&at).ok();
        let undone = match measured {
            Ok(undone) => undone,
            Err(error) => {
                eprintln!("undone: {name}: {error}");
                passed = false;
                continue;
            }
        };
        println!(
            "undone {name} {}",
            serde_json::json!({
                "early": undone.early, "landed": undone.landed,
                "sealed": undone.sealed, "plain": undone.plain,
                "pushed": undone.pushed, "replayed": undone.replayed,
            })
        );
        let gates = match image {
            Cut::Before => [
                "runs of a waiting call with a sealed argument, its run taken back by a power cut",
                "runs of a waiting call with no sealed argument, its run taken back by a power cut",
            ],
            Cut::After => [
                "runs of a waiting call with a sealed argument, a power cut taking nothing back",
                "runs of a waiting call with no sealed argument, a power cut taking nothing back",
            ],
        };
        for (gate, count) in gates.into_iter().zip([undone.sealed, undone.plain]) {
            passed &= bench_trace::exact("", gate, "runs", count, 1);
        }
        passed &= undone.early == 0;
    }
    let at = dir.join("paged");
    let paged = paged(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    match paged {
        Ok(paged) => {
            println!(
                "undone paged {}",
                serde_json::json!({
                    "landed": paged.landed, "runs": paged.runs,
                    "pushed": paged.pushed, "replayed": paged.replayed,
                })
            );
            passed &= bench_trace::exact(
                "",
                "runs of a page's write its next worker hands over again, its run taken back by a power cut",
                "runs",
                paged.runs,
                1,
            );
        }
        Err(error) => {
            eprintln!("undone: paged: {error}");
            passed = false;
        }
    }
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
