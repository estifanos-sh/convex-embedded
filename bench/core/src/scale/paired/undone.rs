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
//! Stranded): that write inserts once too, though Bob's phone took it from his laptop while the
//! deployment refused the laptop (docs/spec/sync/peers.yaml, Carried), though the deployment decides
//! it and his store only laid it (docs/spec/mutations/online.yaml, Offline), and though the sync the disk
//! owed it failed, its frame kept or lost (docs/spec/storage/end.md, Sync). A device action his store
//! had scheduled runs once, its lease taken back with its write
//! (docs/spec/runtime/kernel.yaml, Leased), and no record of a retired writer goes again once a call
//! named that writer (docs/spec/sync/reclaim.yaml, Sealed). Each write a caller hears waits on no sync, none of them
//! leaves the device while the disk finishes none, and `n` writes cost `n` syncs at most, on a host
//! that syncs on a thread and on one that syncs in the core's turn
//! (docs/spec/storage/durability.md, Sent).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::Value;

use super::oracle::backup;
use super::parked::{booted, drive, pay, seated, text};
use super::reseated::approved;
use super::{World, object, rejoined};

const FIRST: &str = "undone-first";
const PLAIN: &str = "undone-plain";
const STOCK: &str = "vaults:stock";
const SEED: &str = "spreads:seed";
/// A mutation that writes no row and schedules another.
const LATER: &str = "nests:job";
/// The function it schedules, as the deployment names it.
const DRAWN: &str = "nests:draw";
/// A mutation Bob's store refuses over a row it holds and the deployment runs once and refuses
/// again, for it holds the row no more.
const CLAIM: &str = "reads:claim";

/// What the power cut leaves of the device's store.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// The store as the fence before the first push left it, both calls waiting.
    Before,
    /// The store once both runs were answered.
    After,
}

/// How the write [`paged`] makes is taken back from Bob's store, or its sync met.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    /// By a power cut, the write his own to push.
    Cut,
    /// By a power cut, once his phone may have taken it to push.
    Relayed,
    /// As [`Self::Relayed`], the write one that only schedules, so no room frame carries it.
    Frameless,
    /// By a power cut, the write one the deployment decides, so his store only laid it.
    Forwarded,
    /// Its sync fails, the disk keeping its frame.
    Kept,
    /// Its sync fails, the disk losing its frame.
    Lost,
}

impl End {
    const fn name(self) -> &'static str {
        match self {
            Self::Cut => "paged",
            Self::Relayed => "relayed",
            Self::Frameless => "frameless",
            Self::Forwarded => "forwarded",
            Self::Kept => "kept",
            Self::Lost => "lost",
        }
    }

    const fn gate(self) -> &'static str {
        match self {
            Self::Cut => {
                "runs of a page's write its next worker hands over again, its run taken back by a power cut"
            }
            Self::Relayed => {
                "runs of a page's write a linked device was handed, its run taken back by a power cut"
            }
            Self::Frameless => {
                "runs of a page's write no room frame carries a linked device was handed, its run taken back by a power cut"
            }
            Self::Forwarded => {
                "runs of a page's write the deployment decides, its forward taken back by a power cut"
            }
            Self::Kept => "runs of a page's write whose sync failed, its frame kept",
            Self::Lost => "runs of a page's write whose sync failed, its frame lost",
        }
    }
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

/// `reads:claim`'s arguments, refused by a run that finds the row where `refuse`.
fn claim(refuse: bool) -> Value {
    object(&[
        ("run", text(rejoined::RUN)),
        ("n", Value::Float64(0.0)),
        ("body", text("claimed")),
        ("refuse", Value::Boolean(refuse)),
    ])
}

/// The runs of the forwarded `reads:claim`: the one that inserted and each it refused.
fn claims(world: &mut World) -> Result<u64, String> {
    let refused = world.socket.refused()?;
    let refused = refused.iter().filter(|forward| forward["path"] == CLAIM);
    let refused = refused.count();
    Ok((world.socket.rows("reads")?.len() + refused) as u64)
}

/// What the deployment holds of the page's write before the cut and after, and what it was pushed as.
struct Paged {
    landed: u64,
    runs: u64,
    pushed: Vec<serde_json::Value>,
    replayed: Vec<serde_json::Value>,
}

/// Bob's page writes once under a receipt key once a push of his went, `end` takes back its commit
/// or fails its sync, and its page's next worker hands it over again.
fn paged(pack: &str, program: &str, dir: &Path, end: End) -> Result<Paged, String> {
    const KEY: &str = "m00000000";
    let mut world = booted(pack, program, dir)?;
    let db = dir.join("bob").join("device.db");
    let ran = (|| -> Result<Paged, String> {
        let handed = matches!(end, End::Relayed | End::Frameless);
        if handed {
            approved(&mut world, pack, dir, "bob", 3, 1)?;
        }
        rejoined::attached(&mut world, "first", 1, &[])?;
        world.socket.heard = Some(Vec::new());
        if end == End::Forwarded {
            drive(&mut world, CallKind::Mutation, CLAIM, &claim(false))?;
            world.settle()?;
            let row = serde_json::json!({ "run": rejoined::RUN, "n": 0.0 });
            world.socket.write("reads:remove", &row)?;
            records(&mut world);
        }
        armed(&mut world)?;
        world.settle()?;
        if handed {
            world.refuse(1, true)?;
            relayed(&mut world)?;
        }
        let returned = world.peer(1)?.driven.ran().1;
        let synced = frozen(&mut world, &db)?;
        let write = |world: &mut World, provider: u32| -> Result<Vec<serde_json::Value>, String> {
            let peer = world.peer_mut(1)?;
            let call = peer.driven.next_call();
            let mut request = rejoined::seed(0, KEY, provider);
            if end == End::Frameless {
                LATER.clone_into(&mut request.name);
                request.args = object(&[]).encode();
            }
            if end == End::Forwarded {
                CLAIM.clone_into(&mut request.name);
                request.args = claim(true).encode();
            }
            peer.driven.drive(vec![CoreInput::Call { call, request }])?;
            world.settle()?;
            if end != End::Forwarded && world.peer_mut(1)?.driven.settled(call).is_none() {
                return Err("the page's write waited".to_owned());
            }
            Ok(records(world))
        };
        let runs = |world: &mut World| -> Result<u64, String> {
            if end == End::Frameless {
                let jobs = world.socket.rows("_scheduled_functions")?;
                return Ok(jobs.iter().filter(|job| job["name"] == DRAWN).count() as u64);
            }
            if end == End::Forwarded {
                return claims(world);
            }
            seeds(world, rejoined::RUN)
        };
        let own = world.peer(1)?.provider;
        let pushed = write(&mut world, own)?;
        let landed = runs(&mut world)?;
        match end {
            End::Cut | End::Forwarded => cut(&mut world, synced)?,
            End::Relayed | End::Frameless => {
                if world.peer(1)?.driven.ran().1 != returned {
                    return Err("a sync returned after the store's image was taken".to_owned());
                }
                world.refuse(1, false)?;
                world.restart(1, true, &mut |driven| {
                    driven.relaunch_cut(true, &|db| backup(db, true))
                })?;
            }
            End::Kept => failed(&mut world, storage::outbox::Fault::Keeps)?,
            End::Lost => failed(&mut world, storage::outbox::Fault::Loses)?,
        }
        let mut replayed = records(&mut world);
        let next = rejoined::attached(&mut world, "second", 2, &[KEY.to_owned()])?;
        replayed.extend(write(&mut world, next)?);
        Ok(Paged {
            landed,
            runs: runs(&mut world)?,
            pushed,
            replayed,
        })
    })();
    world.socket.close();
    ran
}

/// The disk fails the first sync it ends since the write, as `fault` says, and Bob's store reopens.
fn failed(world: &mut World, fault: storage::outbox::Fault) -> Result<(), String> {
    let (_, met) = world.unflush(1, fault)?;
    if met.is_none() {
        return Err("the write's sync never failed".to_owned());
    }
    world.settle()
}

/// Bob's laptop, out of the deployment's reach, writes once and its phone's push lands it, so what
/// the phone does not push later it was not handed.
fn relayed(world: &mut World) -> Result<(), String> {
    const HANDED: &str = "undone-handed";
    let args = object(&[("run", text(HANDED)), ("n", Value::Float64(1.0))]);
    drive(world, CallKind::Mutation, SEED, &args)?;
    world.settle()?;
    if seeds(world, HANDED)? != 1 {
        return Err("bob's phone pushed nothing his laptop handed it".to_owned());
    }
    records(world);
    Ok(())
}

/// The runs of a device action Bob's store scheduled, its host flushing after, before a power cut takes its
/// lease and its write back and after.
fn scheduled(pack: &str, program: &str, dir: &Path) -> Result<[u64; 2], String> {
    const JOB: &str = "undone-job";
    let mut world = booted(pack, program, dir)?;
    let db = dir.join("bob").join("device.db");
    let ran = (|| -> Result<[u64; 2], String> {
        drive(
            &mut world,
            CallKind::Mutation,
            "local/spreads:seedLater",
            &object(&[("run", text(JOB))]),
        )?;
        armed(&mut world)?;
        while world.serve(1)? {}
        let synced = frozen(&mut world, &db)?;
        world.settle()?;
        let landed = seeds(&mut world, JOB)?;
        cut(&mut world, synced)?;
        world.settle()?;
        Ok([landed, seeds(&mut world, JOB)?])
    })();
    world.socket.close();
    ran
}

/// The pushes of a retired writer's record Bob's store sends after a power cut, where the call that
/// named the writer had gone: the record goes as the store opens under a fresh writer, a write made
/// while it is out is held by a fence of its own, and the record's answer commits once no sync ends
/// any more but one the naming call takes itself (docs/spec/sync/reclaim.yaml, Sealed).
fn named(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = booted(pack, program, dir)?;
    let db = dir.join("bob").join("device.db");
    let ran = (|| -> Result<u64, String> {
        let seed = |world: &mut World, run: &str| {
            let args = object(&[("run", text(run)), ("n", Value::Float64(1.0))]);
            drive(world, CallKind::Mutation, SEED, &args)
        };
        armed(&mut world)?;
        world.settle()?;
        world.network(1, false)?;
        seed(&mut world, "undone-drained")?;
        world.socket.heard = Some(Vec::new());
        let held = |world: &mut World| {
            let kept = world.late.replace((1, "push", Vec::new()));
            kept.map_or_else(Vec::new, |(.., kept)| kept)
        };
        held(&mut world);
        world.restart(1, true, &mut |driven| driven.relaunch_crashed(true))?;
        seed(&mut world, "undone-naming")?;
        world.settle()?;
        let drained = records(&mut world);
        let [drained] = drained.as_slice() else {
            return Err(format!(
                "not the retired writer's record alone went: {drained:?}"
            ));
        };
        let synced = frozen(&mut world, &db)?;
        let answer = held(&mut world);
        world.peer_mut(1)?.driven.drive(answer)?;
        world.settle()?;
        let naming = world.socket.heard.iter().flatten().any(|text| {
            serde_json::from_str::<serde_json::Value>(text).is_ok_and(|frame| {
                let request = &frame["args"][0]["request"];
                let retired = request["retired"].as_array();
                request["record"].is_object() && retired.is_some_and(|retired| !retired.is_empty())
            })
        });
        if !naming {
            return Err("no push carrying a record named the retired writer".to_owned());
        }
        records(&mut world);
        // The naming call's own sync ended after the image was taken, so the disk holds more.
        let synced = if syncs() == synced {
            synced
        } else {
            frozen(&mut world, &db)?
        };
        world.late = None;
        cut(&mut world, synced)?;
        let again = records(&mut world);
        Ok(again.iter().filter(|push| push[1] == drained[1]).count() as u64)
    })();
    world.socket.close();
    ran
}

/// The syncs `n` of Bob's writes cost once a push of his went: each made once the last landed, or
/// all `together`, his host syncing on its thread or `inline`.
fn synced(world: &mut World, n: u64, together: bool, inline: bool) -> Result<u64, String> {
    let run = format!("undone-{n}-{together}-{inline}");
    if inline {
        world.peer(1)?.driven.inline();
    } else {
        world.peer(1)?.driven.unslow();
    }
    armed(world)?;
    world.settle()?;
    let before = syncs();
    for at in 0..n {
        let args = object(&[
            ("run", text(&run)),
            (
                "n",
                Value::Float64(f64::from(u32::try_from(at).unwrap_or(0))),
            ),
        ]);
        drive(world, CallKind::Mutation, SEED, &args)?;
        if !together {
            world.settle()?;
        }
    }
    world.settle()?;
    let taken = syncs() - before;
    if seeds(world, &run)? != n {
        return Err(format!("{run}: not every write landed once"));
    }
    Ok(taken)
}

fn costs(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<bool, String> {
        let mut passed = true;
        for (inline, host) in [(false, "on its thread"), (true, "in the core's turn")] {
            for (together, made) in [(false, "apart"), (true, "together")] {
                for n in [1, 10, 100] {
                    let count = synced(&mut world, n, together, inline)?;
                    let pass = count <= n;
                    println!(
                        "{}",
                        bench_trace::gate(
                            "",
                            &format!("syncs of {n} writes made {made}, the host syncing {host}"),
                            "syncs",
                            (n, n),
                            (count, count),
                            &format!("<= {n}"),
                            pass,
                        )
                    );
                    passed &= pass;
                }
            }
        }
        Ok(passed)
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

/// The gates of the two waiting calls, a cut before their answers and one after.
fn waited(pack: &str, program: &str, dir: &Path) -> bool {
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
    passed
}

/// The gates of the page's write, the scheduled action's and the syncs the writes cost.
fn sent(pack: &str, program: &str, dir: &Path) -> bool {
    let mut passed = true;
    for end in [
        End::Cut,
        End::Relayed,
        End::Frameless,
        End::Forwarded,
        End::Kept,
        End::Lost,
    ] {
        let at = dir.join(end.name());
        let paged = paged(pack, program, &at, end);
        std::fs::remove_dir_all(&at).ok();
        match paged {
            Ok(paged) => {
                println!(
                    "undone {} {}",
                    end.name(),
                    serde_json::json!({
                        "landed": paged.landed, "runs": paged.runs,
                        "pushed": paged.pushed, "replayed": paged.replayed,
                    })
                );
                passed &= bench_trace::exact("", end.gate(), "runs", paged.runs, 1);
                passed &= bench_trace::exact(
                    end.name(),
                    "runs of a page's write no finished sync held",
                    "runs",
                    paged.landed,
                    0,
                );
            }
            Err(error) => {
                eprintln!("undone: {}: {error}", end.name());
                passed = false;
            }
        }
    }
    let at = dir.join("scheduled");
    let ran = scheduled(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    match ran {
        Ok([landed, runs]) => {
            println!(
                "undone scheduled {}",
                serde_json::json!({ "landed": landed, "runs": runs })
            );
            passed &= bench_trace::exact(
                "",
                "runs of a scheduled action's write, its lease taken back by a power cut",
                "runs",
                runs,
                1,
            );
        }
        Err(error) => {
            eprintln!("undone: scheduled: {error}");
            passed = false;
        }
    }
    let at = dir.join("named");
    let ran = named(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    match ran {
        Ok(again) => {
            passed &= bench_trace::exact(
                "",
                "pushes of a retired writer's record after a power cut, once a call carrying a record named the writer",
                "pushes",
                again,
                0,
            );
        }
        Err(error) => {
            eprintln!("undone: named: {error}");
            passed = false;
        }
    }
    let at = dir.join("costs");
    let ran = costs(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    passed &= ran.unwrap_or_else(|error| {
        eprintln!("undone: costs: {error}");
        false
    });
    passed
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
    let passed = [waited(pack, program, &dir), sent(pack, program, &dir)];
    if passed.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
