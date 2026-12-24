//! `belated <pack> <socket> [dir]`: a forward the network delivers late, over the bench
//! application's deployment in process as `paired.rs` plays it. Bob's device forwards
//! `reads:strayed`, a call only the deployment decides (docs/spec/mutations/online.yaml,
//! Deployment), which inserts a row each time it runs, and hears its answer. The frame it sent then
//! reaches the deployment again on a connection of his that died since, as a frame in flight when
//! its socket dies may, its device having resent it on the next: before anything else, once his
//! later pushes acknowledged the answer and its receipt retired, each of the two across a reset
//! of the component, and once his device was removed. A mutation id runs once, before or after its
//! receipt retires (docs/spec/storage/outbox.md, Twice), and a reset keeps what the deployment ran
//! (docs/spec/sync/reset.md, Kept), so the row stands once. A call his device still holds as it is
//! removed never runs and ends typed, heard by its caller or, with none, kept `rejected`
//! (docs/spec/sync/retention.yaml, Retired). A call whose own handler removes his device runs, and its
//! caller hears its answer, as on plain Convex. And a store that opens under a fresh writer names the
//! one before it sealed only once no call waits under its name (docs/spec/sync/reclaim.yaml, Sealed).
//! A forward goes only once every record before it is answered. Sent again after its app relaunched
//! or its store emptied, it names the counter it first named, or none where the app relaunched with
//! no write behind it, and runs once either way. A call the application refused runs none of its
//! later frames, and a restored copy's call none again. And while the deployment refuses a device,
//! its linked device is handed no write queued behind a call that waits.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer};
use value::Value;

use super::carried::unprovided;
use super::parked::{booted, drive, text};
use super::reseated::approved;
use super::{Peer, World, object, token};

const RUN: &str = "belated";
const LATER: &str = "belated-later";
const STRAYED: &str = "reads:strayed";
const CLAIM: &str = "reads:claim";
const REFUSALS: &str = "vaults:called";
const RECLAIMED: &str = "EMBEDDED_REPLAY_RECLAIMED";
/// What a removed device's waiting call gates: its case, its runs and its end.
const WAITING: [(&str, &str, &str); 2] = [
    (
        "waiting",
        "runs of a forwarded call its removed device still waited on",
        "forwarded calls of a removed device that end without the reclaimed code their caller hears",
    ),
    (
        "waiting-relaunched",
        "runs of a forwarded call its removed device relaunched with",
        "forwarded calls of a removed device, relaunched, kept without the reclaimed code",
    ),
];
const RETIRE: &str = "reads:retire";
const RETIRING: &str = "runs of a forwarded call whose handler removes the device that sent it";
const UNANSWERED: &str = "forwarded calls whose handler removes the device that sent them that end without the answer their caller hears on plain Convex";
const SEALS: &str =
    "calls that seal a writer sent before a forwarded call that waits under its name";
const WAITED: &str = "runs of a forwarded call whose writer was sealed while it waited";
const EARLY: &str = "forwards sent while the answer of a record before them is still out";
const BEHIND: &str =
    "runs of a forwarded call the answer of the record before it was lost ahead of";
const HANDED: &str =
    "writes behind a waiting forwarded call a linked device pushes before the call is answered";
const LEFT: &str =
    "writes behind a forwarded call never sent once a linked device was handed those before it";
const HANDING: &str =
    "runs of a forwarded call that waited while a linked device pushed the write before it";
const REFUSED: &str = "runs of a forwarded call the application refused whose frame arrives again";
/// What a call its device first sends after a reset gates: its case, whether its app sets an auth
/// provider, what its store went through, the writes about it the deployment never took, and its
/// runs.
const UNRUN: [(&str, bool, Between, &str, &str); 4] = [
    (
        "unrun",
        true,
        Between::Emptied,
        "writes about a forwarded call never sent once a reset emptied their store",
        "runs of a forwarded call first sent once a reset emptied its store",
    ),
    (
        "unrun-away",
        true,
        Between::Away,
        "writes about a forwarded call never sent once their app relaunched on a reset",
        "runs of a forwarded call first sent once its app relaunched on a reset",
    ),
    (
        "unrun-unprovided",
        false,
        Between::Emptied,
        "writes about a forwarded call never sent once a reset emptied their store, its app with no auth",
        "runs of a forwarded call first sent once a reset emptied its store, its app with no auth",
    ),
    (
        "unrun-unprovided-away",
        false,
        Between::Away,
        "writes about a forwarded call never sent once their app, with no auth, relaunched on a reset",
        "runs of a forwarded call first sent once its app, with no auth, relaunched on a reset",
    ),
];
const COPIED: &str =
    "runs of a forwarded call a restored copy of its store sends once the first wrote on";
/// What sending a forward again gates: its case, whether a write waits behind the call, what its
/// store went through between, the counters its later frame names other than its first, and its runs.
const NAMED: [(&str, bool, Between, &str, &str); 6] = [
    (
        "named",
        false,
        Between::Relaunched,
        "forwards naming another counter once their app relaunched, no write behind them",
        "runs of a forwarded call sent again by its relaunched app, no write behind it",
    ),
    (
        "named-behind",
        true,
        Between::Relaunched,
        "forwards naming another counter once their app relaunched, a write behind them",
        "runs of a forwarded call sent again by its relaunched app, a write behind it",
    ),
    (
        "named-emptied",
        false,
        Between::Emptied,
        "forwards naming another counter once a reset emptied their store, no write behind them",
        "runs of a forwarded call sent again from its emptied store, no write behind it",
    ),
    (
        "named-emptied-behind",
        true,
        Between::Emptied,
        "forwards naming another counter once a reset emptied their store, a write behind them",
        "runs of a forwarded call sent again from its emptied store, a write behind it",
    ),
    (
        "named-away",
        false,
        Between::Away,
        "forwards naming another counter once their app relaunched on a reset, no write behind them",
        "runs of a forwarded call sent again by an app relaunched on a reset, no write behind it",
    ),
    (
        "named-away-behind",
        true,
        Between::Away,
        "forwards naming another counter once their app relaunched on a reset, a write behind them",
        "runs of a forwarded call sent again by an app relaunched on a reset, a write behind it",
    ),
];

/// What a store went through between two frames of one forward.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Between {
    /// The app died and opened it again.
    Relaunched,
    /// The component reset, and the running app emptied it in place
    /// (docs/spec/sync/reset.md, Carried).
    Emptied,
    /// The component reset as the app was closed, and the relaunched one emptied it signed out,
    /// before its account was admitted (docs/spec/sync/auth/switch.yaml, `PartitionedLane`).
    Away,
}

/// The rows a case's call stands as, over a world of its own.
type Measure = fn(&str, &str, &Path) -> Result<u64, String>;

/// What ended the forward's writer before its late frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    None,
    /// The component reset, and the store it emptied sealed the writer.
    Reset,
    /// `replicas:retire` removed the device.
    Removed,
}

impl End {
    /// What the writer's admission row says of it.
    const fn named(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Reset => Some("sealed"),
            Self::Removed => Some("retired"),
        }
    }
}

/// What the deployment did between the forward's answer and its late frame.
struct Case {
    name: &'static str,
    gate: &'static str,
    /// Bob's later pushes acknowledged the answer, so its receipt retired.
    retired: bool,
    end: End,
}

const CASES: [Case; 5] = [
    Case {
        name: "kept",
        gate: "runs of a forwarded call whose frame arrives again",
        retired: false,
        end: End::None,
    },
    Case {
        name: "retired",
        gate: "runs of a forwarded call whose frame arrives again once its receipt retired",
        retired: true,
        end: End::None,
    },
    Case {
        name: "kept-reset",
        gate: "runs of a forwarded call whose frame arrives again after a component reset",
        retired: false,
        end: End::Reset,
    },
    Case {
        name: "retired-reset",
        gate: "runs of a forwarded call whose frame arrives again once its receipt retired, after a component reset",
        retired: true,
        end: End::Reset,
    },
    Case {
        name: "removed",
        gate: "runs of a forwarded call whose frame arrives again once its device was removed",
        retired: false,
        end: End::Removed,
    },
];

/// The rows of `table` whose `field` is `value`.
pub(super) fn holding(
    world: &mut World,
    table: &str,
    field: &str,
    value: &str,
) -> Result<u64, String> {
    let rows = world.socket.rows(table)?;
    Ok(rows.iter().filter(|row| row[field] == value).count() as u64)
}

/// The epoch of the component's state (docs/spec/sync/reset.md, Epoch).
pub(super) fn epoch(world: &mut World) -> Result<String, String> {
    let stamps = world.socket.rows("contracts")?;
    let status = stamps.first().map(|stamp| stamp["status"].clone());
    match status {
        Some(status) if status["kind"] == "begun" => Ok(status["epoch"].to_string()),
        status => Err(format!("the component is not current: {status:?}")),
    }
}

/// The forwards of `name` Bob's device sent, each its frame and its mutation id.
pub(super) fn forwards(world: &mut World, name: &str) -> Vec<(String, String)> {
    let heard = world.socket.heard.take().unwrap_or_default();
    heard
        .into_iter()
        .filter_map(|frame| {
            let sent = serde_json::from_str::<serde_json::Value>(&frame).ok()?;
            let request = &sent["args"][0]["request"];
            (sent["type"] == "Mutation" && request["functionName"] == name)
                .then(|| request["mutationId"].as_str().map(str::to_owned))
                .flatten()
                .map(|id| (frame, id))
        })
        .collect()
}

/// The request of each frame heard since the last call, null where it carries none.
pub(super) fn requests(world: &mut World) -> Vec<serde_json::Value> {
    let heard = world.socket.heard.replace(Vec::new());
    heard
        .iter()
        .flatten()
        .filter_map(|frame| serde_json::from_str::<serde_json::Value>(frame).ok())
        .map(|frame| frame["args"][0]["request"].clone())
        .collect()
}

/// Bob's device, named by its replica, removed for good.
fn removed(world: &mut World, replica: &serde_json::Value) -> Result<(), String> {
    let args = serde_json::json!({ "replica": replica });
    world.socket.write("replicas:retire", &args)?;
    world.settle()
}

/// Bob's write of [`LATER`], and the replica its push named.
fn written(world: &mut World) -> Result<serde_json::Value, String> {
    world.socket.heard = Some(Vec::new());
    let later = object(&[
        ("run", text(LATER)),
        ("n", Value::Float64(0.0)),
        ("body", text("later")),
    ]);
    world.call(1, CallKind::Mutation, "reads:insert", &later)?;
    requests(world)
        .iter()
        .find(|request| request["record"]["a"]["run"] == LATER)
        .map(|request| request["replicaId"].clone())
        .ok_or_else(|| "no frame carried the write before the forward".to_owned())
}

/// Bob calls [`RETIRE`] of his own device: the rows the call stands as, and what its caller heard,
/// none for its answer (docs/spec/sync/retention.yaml, Retired).
fn retiring(pack: &str, program: &str, dir: &Path) -> Result<(u64, Option<String>), String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<(u64, Option<String>), String> {
        let replica = written(&mut world)?;
        let args = object(&[
            ("run", text(RUN)),
            ("n", Value::Float64(0.0)),
            (
                "replica",
                text(replica.as_str().ok_or("a push named no replica")?),
            ),
        ]);
        let call = drive(&mut world, CallKind::Mutation, RETIRE, &args)?;
        world.settle()?;
        let heard = match world.peer_mut(1)?.driven.settled(call) {
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                Some(format!("{:?} {}", failure.code, failure.message))
            }
            Some(_) => None,
            None => Some("nothing".to_owned()),
        };
        Ok((holding(&mut world, "reads", "run", RUN)?, heard))
    })();
    world.socket.close();
    ran
}

/// Bob writes, leaves the deployment and calls [`STRAYED`], which waits. His device is removed and
/// returns, its app relaunched meanwhile where `relaunched`, so no caller is left: the rows the call
/// stands as, and the code it ended with, heard or kept on its `rejected` revision.
fn waiting(
    pack: &str,
    program: &str,
    dir: &Path,
    relaunched: bool,
) -> Result<(u64, Option<String>), String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<(u64, Option<String>), String> {
        let stray = serde_json::json!({ "run": RUN, "body": "stray" });
        world.socket.write("reads:stray", &stray)?;
        let strays = world.socket.rows("strays")?;
        let id = strays.first().and_then(|row| row["_id"].as_str());
        let id = id.ok_or("the deployment holds no stray row")?.to_owned();
        let writer = written(&mut world)?;
        world.network(1, false)?;
        let args = object(&[
            ("run", text(RUN)),
            ("n", Value::Float64(0.0)),
            ("id", text(&id)),
        ]);
        let call = drive(&mut world, CallKind::Mutation, STRAYED, &args)?;
        world.settle()?;
        if world.peer_mut(1)?.driven.settled(call).is_some() {
            return Err("the call settled out of the deployment's reach".to_owned());
        }
        if relaunched {
            world.restart(1, false, &mut |driven| driven.relaunch_crashed(true))?;
        }
        removed(&mut world, &writer)?;
        world.network(1, true)?;
        let code = if relaunched {
            let none = object(&[]);
            let kept = world.call(1, CallKind::Query, REFUSALS, &none)?;
            let Some(Value::Array(kept)) = kept.get("page") else {
                return Err("the refused calls are no page".to_owned());
            };
            kept.first().and_then(super::oracle::rejected)
        } else {
            match world.peer_mut(1)?.driven.settled(call) {
                Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                    failure.code
                }
                Some(_) => Some("answered".to_owned()),
                None => None,
            }
        };
        Ok((holding(&mut world, "reads", "run", RUN)?, code))
    })();
    world.socket.close();
    ran
}

/// The rows the call stands as once its frame arrives late.
fn measured(pack: &str, program: &str, dir: &Path, case: &Case) -> Result<u64, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<u64, String> {
        let stray = serde_json::json!({ "run": RUN, "body": "stray" });
        world.socket.write("reads:stray", &stray)?;
        let strays = world.socket.rows("strays")?;
        let id = strays.first().and_then(|row| row["_id"].as_str());
        let id = id.ok_or("the deployment holds no stray row")?.to_owned();
        let insert = |world: &mut World| {
            let args = object(&[
                ("run", text(LATER)),
                ("n", Value::Float64(0.0)),
                ("body", text("later")),
            ]);
            world.call(1, CallKind::Mutation, "reads:insert", &args)
        };
        insert(&mut world)?;
        world.socket.heard = Some(Vec::new());
        let args = object(&[
            ("run", text(RUN)),
            ("n", Value::Float64(0.0)),
            ("id", text(&id)),
        ]);
        world.call(1, CallKind::Mutation, STRAYED, &args)?;
        let sent = forwards(&mut world, STRAYED);
        let [(frame, mutation)] = sent.as_slice() else {
            return Err(format!("not one forward went: {sent:?}"));
        };
        if holding(&mut world, "reads", "run", RUN)? != 1 {
            return Err("the forward did not run once at first".to_owned());
        }
        if case.retired {
            for _ in 0..3 {
                insert(&mut world)?;
            }
        }
        if case.end == End::Reset {
            let before = epoch(&mut world)?;
            world.socket.rotate()?;
            world.restart(1, true, &mut |driven| driven.relaunch_crashed(true))?;
            world.settle()?;
            if epoch(&mut world)? == before {
                return Err("the component never reset".to_owned());
            }
        }
        if case.end == End::Removed {
            let request = serde_json::from_str::<serde_json::Value>(frame)
                .map_err(|error| error.to_string())?["args"][0]["request"]
                .take();
            removed(&mut world, &request["replicaId"])?;
        }
        let kept = holding(&mut world, "receipts", "forwarded", mutation)?;
        if kept != u64::from(!case.retired && case.end == End::None) {
            return Err(format!("the deployment keeps {kept} receipts of the call"));
        }
        let ended = world
            .socket
            .rows("admissions")?
            .iter()
            .find(|row| row["readyThrough"].is_number() && !row["ended"].is_null())
            .and_then(|row| row["ended"].as_str().map(str::to_owned));
        if ended.as_deref() != case.end.named() {
            return Err(format!("the forward's writer ended: {ended:?}"));
        }
        let before = holding(&mut world, "reads", "run", RUN)?;
        if before != 1 {
            return Err(format!("{before} runs before the late frame"));
        }
        let answered = world.socket.read_as(Some(&token("bob")), frame)?;
        let answer = answered
            .iter()
            .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .find(|frame| frame["type"] == "MutationResponse")
            .ok_or("the late frame was never answered")?;
        world.settle()?;
        let runs = holding(&mut world, "reads", "run", RUN)?;
        println!(
            "belated {} {}",
            case.name,
            serde_json::json!({
                "receipts": kept, "runs": runs,
                "success": answer["success"], "result": answer["result"],
            })
        );
        Ok(runs)
    })();
    world.socket.close();
    ran
}

/// Bob writes and then forwards [`CLAIM`] behind that write, whose push is answered while the
/// forward waits on the upload of the file it names. His app dies, his store opens again under a
/// fresh writer and the upload lands: the frames it sent since, each `seal` where it names the forward's writer retired and `forward`
/// where it is the forward, in order, and the rows the call stands as.
fn sealed(pack: &str, program: &str, dir: &Path) -> Result<(Vec<&'static str>, u64), String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<(Vec<&'static str>, u64), String> {
        let claim = |body: Value, refuse: bool| {
            object(&[
                ("run", text(RUN)),
                ("n", Value::Float64(0.0)),
                ("body", body),
                ("refuse", Value::Boolean(refuse)),
            ])
        };
        world.call(1, CallKind::Mutation, CLAIM, &claim(text("first"), false))?;
        let row = serde_json::json!({ "run": RUN, "n": 0.0 });
        world.socket.write("reads:remove", &row)?;
        world.hold_uploads(1, true)?;
        let bytes = object(&[("bytes", Value::Float64(64.0))]);
        let file = world.call(1, CallKind::Action, "local/files:fileStore", &bytes)?;
        world.socket.heard = Some(Vec::new());
        let later = object(&[
            ("run", text(LATER)),
            ("n", Value::Float64(0.0)),
            ("body", text("later")),
        ]);
        drive(&mut world, CallKind::Mutation, "reads:insert", &later)?;
        drive(&mut world, CallKind::Mutation, CLAIM, &claim(file, true))?;
        world.settle()?;
        let written = requests(&mut world);
        let forward = |request: &&serde_json::Value| request["functionName"] == CLAIM;
        if written.iter().any(|request| forward(&request)) {
            return Err("the forward left before its file's upload landed".to_owned());
        }
        if holding(&mut world, "reads", "run", LATER)? != 1 {
            return Err("the write before the forward never landed".to_owned());
        }
        let writer = written
            .iter()
            .find(|request| request["record"]["a"]["run"] == LATER)
            .map(|request| request["replicaId"].clone())
            .ok_or("no frame carried the write before the forward")?;
        world.peer_mut(1)?.posting = Some(Vec::new());
        world.restart(1, true, &mut |driven| driven.relaunch_crashed(true))?;
        world.hold_uploads(1, false)?;
        let sent = requests(&mut world);
        let named = sent
            .iter()
            .find(forward)
            .map(|request| request["replicaId"].clone())
            .ok_or("the forward never went")?;
        if named != writer {
            return Err(format!("the forward names {named}, its write {writer}"));
        }
        let order = sent
            .iter()
            .flat_map(|request| {
                let retired = request["retired"].as_array();
                let seals = retired.is_some_and(|retired| retired.contains(&writer));
                let seal = seals.then_some("seal");
                seal.into_iter()
                    .chain(forward(&request).then_some("forward"))
            })
            .collect();
        Ok((order, holding(&mut world, "reads", "run", RUN)?))
    })();
    world.socket.close();
    ran
}

/// The write of [`LATER`] and the call of [`STRAYED`] over a stray row the deployment holds.
fn strayed(world: &mut World) -> Result<(Value, Value), String> {
    let stray = serde_json::json!({ "run": RUN, "body": "stray" });
    world.socket.write("reads:stray", &stray)?;
    let strays = world.socket.rows("strays")?;
    let id = strays.first().and_then(|row| row["_id"].as_str());
    let id = id.ok_or("the deployment holds no stray row")?;
    let later = object(&[
        ("run", text(LATER)),
        ("n", Value::Float64(0.0)),
        ("body", text("later")),
    ]);
    let call = object(&[
        ("run", text(RUN)),
        ("n", Value::Float64(0.0)),
        ("id", text(id)),
    ]);
    Ok((later, call))
}

/// Bob writes and calls [`STRAYED`] offline. Online the write runs and its answer never comes, his
/// app dies, and the relaunched one sends both: the forwards sent before the write was answered,
/// and the rows the call stands as (docs/spec/runtime/kernel.yaml, Barred).
fn behind(pack: &str, program: &str, dir: &Path) -> Result<(u64, u64), String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<(u64, u64), String> {
        let (later, call) = strayed(&mut world)?;
        world.network(1, false)?;
        drive(&mut world, CallKind::Mutation, "reads:insert", &later)?;
        drive(&mut world, CallKind::Mutation, STRAYED, &call)?;
        world.settle()?;
        world.socket.heard = Some(Vec::new());
        world.late = Some((1, "push", Vec::new()));
        world.network(1, true)?;
        let kept = world.late.take().map_or(0, |(_, _, kept)| kept.len());
        if kept == 0 || holding(&mut world, "reads", "run", LATER)? != 1 {
            return Err(format!(
                "{kept} answers of the write before the forward withheld"
            ));
        }
        let early = forwards(&mut world, STRAYED).len() as u64;
        world.socket.heard = Some(Vec::new());
        world.restart(1, true, &mut |driven| driven.relaunch_crashed(true))?;
        if forwards(&mut world, STRAYED).is_empty() {
            return Err("the forward never went".to_owned());
        }
        Ok((early, holding(&mut world, "reads", "run", RUN)?))
    })();
    world.socket.close();
    ran
}

/// The deployment refuses Bob's laptop, whose write his phone takes and pushes. The laptop calls
/// [`STRAYED`] and writes again: that write's rows while the call waits, and, once the laptop is
/// taken again, the writes never sent and the rows the call stands as
/// (docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/peers.yaml, Carried).
fn handed(pack: &str, program: &str, dir: &Path) -> Result<(u64, u64, u64), String> {
    const NEXT: &str = "belated-next";
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<(u64, u64, u64), String> {
        approved(&mut world, pack, dir, "bob", 3, 1)?;
        let (later, call) = strayed(&mut world)?;
        world.refuse(1, true)?;
        drive(&mut world, CallKind::Mutation, "reads:insert", &later)?;
        world.settle()?;
        if holding(&mut world, "reads", "run", LATER)? != 1 {
            return Err("bob's phone pushed nothing his laptop handed it".to_owned());
        }
        drive(&mut world, CallKind::Mutation, STRAYED, &call)?;
        let next = object(&[
            ("run", text(NEXT)),
            ("n", Value::Float64(0.0)),
            ("body", text("next")),
        ]);
        drive(&mut world, CallKind::Mutation, "reads:insert", &next)?;
        world.settle()?;
        if holding(&mut world, "reads", "run", RUN)? != 0 {
            return Err("the call ran while the deployment refused its device".to_owned());
        }
        let early = holding(&mut world, "reads", "run", NEXT)?;
        world.refuse(1, false)?;
        let left = 1_u64.saturating_sub(holding(&mut world, "reads", "run", NEXT)?);
        Ok((early, left, holding(&mut world, "reads", "run", RUN)?))
    })();
    world.socket.close();
    ran
}

/// Bob's [`STRAYED`] runs and its answer never comes, a write waiting behind it where `queued`. His
/// store goes through `between` and sends the call again: the counter each frame names, and the rows
/// the call stands as (docs/spec/storage/outbox.md, Late).
fn named(
    pack: &str,
    program: &str,
    dir: &Path,
    (queued, between): (bool, Between),
) -> Result<(Vec<Option<String>>, u64), String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<(Vec<Option<String>>, u64), String> {
        let (later, call) = strayed(&mut world)?;
        world.call(1, CallKind::Mutation, "reads:insert", &later)?;
        world.socket.heard = Some(Vec::new());
        world.late = Some((1, "forward", Vec::new()));
        drive(&mut world, CallKind::Mutation, STRAYED, &call)?;
        world.settle()?;
        if queued {
            drive(&mut world, CallKind::Mutation, "reads:insert", &later)?;
            world.settle()?;
        }
        let kept = world.late.take().map_or(0, |(_, _, kept)| kept.len());
        if kept == 0 || holding(&mut world, "reads", "run", RUN)? != 1 {
            return Err(format!("{kept} answers of the forward withheld"));
        }
        let first = forwards(&mut world, STRAYED);
        world.socket.heard = Some(Vec::new());
        match between {
            Between::Relaunched => {
                world.restart(1, true, &mut |driven| driven.relaunch_crashed(true))?;
            }
            Between::Away => {
                let emptied = world.peer_mut(1)?.emptied.len();
                world.network(1, false)?;
                world.socket.rotate()?;
                world.restart(1, true, &mut |driven| driven.relaunch_crashed(true))?;
                world.network(1, true)?;
                if world.peer_mut(1)?.emptied.len() == emptied {
                    return Err("the store was never emptied".to_owned());
                }
            }
            Between::Emptied => {
                let emptied = world.peer_mut(1)?.emptied.len();
                world.network(1, false)?;
                world.socket.rotate()?;
                world.network(1, true)?;
                if world.peer_mut(1)?.emptied.len() == emptied {
                    return Err("the store was never emptied".to_owned());
                }
            }
        }
        let again = forwards(&mut world, STRAYED);
        if first.len() != 1 || again.is_empty() {
            return Err(format!(
                "not one forward went, then another: {first:?} {again:?}"
            ));
        }
        let next = first
            .iter()
            .chain(&again)
            .map(|(frame, _)| {
                let frame = serde_json::from_str::<serde_json::Value>(frame)
                    .map_err(|error| error.to_string())?;
                let next = &frame["args"][0]["request"]["next"];
                Ok((!next.is_null()).then(|| next.to_string()))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok((next, holding(&mut world, "reads", "run", RUN)?))
    })();
    world.socket.close();
    ran
}

/// Bob's [`CLAIM`] of a row that stands is forwarded and refused. The row goes and the call's frame arrives again: the rows the refused call stands as
/// (docs/spec/storage/outbox.md, Twice).
fn refused(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<u64, String> {
        let claim = |body: Value, refuse: bool| {
            object(&[
                ("run", text(RUN)),
                ("n", Value::Float64(0.0)),
                ("body", body),
                ("refuse", Value::Boolean(refuse)),
            ])
        };
        world.call(1, CallKind::Mutation, CLAIM, &claim(text("held"), false))?;
        let bytes = object(&[("bytes", Value::Float64(64.0))]);
        let file = world.call(1, CallKind::Action, "local/files:fileStore", &bytes)?;
        world.socket.heard = Some(Vec::new());
        let call = drive(&mut world, CallKind::Mutation, CLAIM, &claim(file, true))?;
        world.settle()?;
        match world.peer_mut(1)?.driven.settled(call) {
            Some(CoreAnswer::Threw { .. } | CoreAnswer::Failed { .. }) => {}
            _ => return Err("the claim was not refused".to_owned()),
        }
        let sent = forwards(&mut world, CLAIM);
        let [(frame, _)] = sent.as_slice() else {
            return Err(format!("not one forward went: {sent:?}"));
        };
        let row = serde_json::json!({ "run": RUN, "n": 0.0 });
        world.socket.write("reads:remove", &row)?;
        if holding(&mut world, "reads", "run", RUN)? != 0 {
            return Err("the held row still stands".to_owned());
        }
        world.socket.read_as(Some(&token("bob")), frame)?;
        world.settle()?;
        holding(&mut world, "reads", "run", RUN)
    })();
    world.socket.close();
    ran
}

/// Bob calls [`STRAYED`] offline between two writes and the component resets, so his store, emptied
/// signed out through `between`, sends the call for the first time, his app setting an auth
/// provider where `provided`: the writes the deployment never took, and the rows the call stands
/// as (docs/spec/sync/auth/switch.yaml, `PartitionedLane`).
fn unrun(
    pack: &str,
    program: &str,
    dir: &Path,
    (provided, between): (bool, Between),
) -> Result<(u64, u64), String> {
    let open = if provided { booted } else { unprovided };
    let mut world = open(pack, program, dir)?;
    let ran = (|| -> Result<(u64, u64), String> {
        let (later, call) = strayed(&mut world)?;
        world.network(1, false)?;
        drive(&mut world, CallKind::Mutation, "reads:insert", &later)?;
        drive(&mut world, CallKind::Mutation, STRAYED, &call)?;
        drive(&mut world, CallKind::Mutation, "reads:insert", &later)?;
        world.settle()?;
        let emptied = world.peer_mut(1)?.emptied.len();
        world.socket.rotate()?;
        if between == Between::Away && provided {
            world.restart(1, true, &mut |driven| driven.relaunch_crashed(true))?;
        } else if between == Between::Away {
            let mut bob = world.peers.remove(1);
            bob.driven = bob.driven.relaunch_crashed(true)?;
            bob.arrive()?;
            world.peers.insert(1, bob);
        }
        world.network(1, true)?;
        if world.peer_mut(1)?.emptied.len() == emptied {
            return Err("the store was never emptied".to_owned());
        }
        let unsent = 2_u64.saturating_sub(holding(&mut world, "reads", "run", LATER)?);
        let runs = holding(&mut world, "reads", "run", RUN)?;
        Ok((unsent, runs))
    })();
    world.socket.close();
    ran
}

/// Bob writes and calls [`STRAYED`] offline, and his store is backed up. Online both run and three
/// later writes retire the call's receipt; then a second device opens the backup, which still holds
/// both: the rows the call stands as (docs/spec/sync/reclaim.yaml, Copies, Rotate).
fn copied(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<u64, String> {
        let (later, call) = strayed(&mut world)?;
        world.call(1, CallKind::Mutation, "reads:insert", &later)?;
        world.network(1, false)?;
        drive(&mut world, CallKind::Mutation, "reads:insert", &later)?;
        drive(&mut world, CallKind::Mutation, STRAYED, &call)?;
        world.settle()?;
        let copy = dir.join("copy");
        world.restart_between(1, false, &|db| super::copied::backup(db, &copy))?;
        world.network(1, true)?;
        for _ in 0..3 {
            world.call(1, CallKind::Mutation, "reads:insert", &later)?;
        }
        if holding(&mut world, "reads", "run", RUN)? != 1 {
            return Err("the first device's call did not run once".to_owned());
        }
        world.network(1, false)?;
        world.socket.heard = Some(Vec::new());
        let first = world.peers.get(1).ok_or("no bob")?;
        let mut second = Peer::new("bob", 3, first.driven.copy(&copy.join("device.db"))?);
        second.token = token("bob");
        second.boot()?;
        world.peers.push(second);
        world.network(2, true)?;
        let sent = forwards(&mut world, STRAYED);
        if sent.is_empty() {
            return Err("the copy never sent the call".to_owned());
        }
        holding(&mut world, "reads", "run", RUN)
    })();
    world.socket.close();
    ran
}

/// The gates of [`behind`], [`handed`], [`named`], [`refused`] and [`copied`]: whether each passed.
fn ordered(pack: &str, program: &str, dir: &Path) -> bool {
    let mut passed = true;
    let failed = |name: &str, error: String| {
        eprintln!("belated: {name}: {error}");
        false
    };
    let at = dir.join("behind");
    let measured = behind(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    passed &= match measured {
        Ok((early, runs)) => {
            println!(
                "belated behind {}",
                serde_json::json!({ "early": early, "runs": runs })
            );
            let first = bench_trace::exact("", EARLY, "forwards", early, 0);
            bench_trace::exact("", BEHIND, "runs", runs, 1) && first
        }
        Err(error) => failed("behind", error),
    };
    let at = dir.join("handed");
    let measured = handed(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    passed &= match measured {
        Ok((early, left, runs)) => {
            println!(
                "belated handed {}",
                serde_json::json!({ "early": early, "unsent": left, "runs": runs })
            );
            let first = bench_trace::exact("", HANDED, "writes", early, 0);
            let second = bench_trace::exact("", LEFT, "writes", left, 0);
            bench_trace::exact("", HANDING, "runs", runs, 1) && first && second
        }
        Err(error) => failed("handed", error),
    };
    for (name, queued, between, other, twice) in NAMED {
        let at = dir.join(name);
        let measured = named(pack, program, &at, (queued, between));
        std::fs::remove_dir_all(&at).ok();
        passed &= match measured {
            Ok((next, runs)) => {
                println!(
                    "belated {name} {}",
                    serde_json::json!({ "next": next, "runs": runs })
                );
                // A store with no record behind the call opens under a fresh writer and names none.
                let moved = next.iter().any(|again| match again {
                    Some(_) => again != &next[0],
                    None => queued || next[0].is_none(),
                });
                let first = bench_trace::exact("", other, "forwards", u64::from(moved), 0);
                bench_trace::exact("", twice, "runs", runs, 1) && first
            }
            Err(error) => failed(name, error),
        };
    }
    for (name, provided, between, unsent, runs) in UNRUN {
        let at = dir.join(name);
        let measured = unrun(pack, program, &at, (provided, between));
        std::fs::remove_dir_all(&at).ok();
        passed &= match measured {
            Ok((left, ran)) => {
                println!(
                    "belated {name} {}",
                    serde_json::json!({ "unsent": left, "runs": ran })
                );
                let first = bench_trace::exact("", unsent, "writes", left, 0);
                bench_trace::exact("", runs, "runs", ran, 1) && first
            }
            Err(error) => failed(name, error),
        };
    }
    for (name, measure, gate, bound) in [
        ("refused", refused as Measure, REFUSED, 0),
        ("copied", copied, COPIED, 1),
    ] {
        let at = dir.join(name);
        let measured = measure(pack, program, &at);
        std::fs::remove_dir_all(&at).ok();
        passed &= match measured {
            Ok(runs) => {
                println!("belated {name} {}", serde_json::json!({ "runs": runs }));
                bench_trace::exact("", gate, "runs", runs, bound)
            }
            Err(error) => failed(name, error),
        };
    }
    passed
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale belated <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join(RUN),
        PathBuf::from,
    );
    let mut passed = true;
    for case in &CASES {
        let at = dir.join(case.name);
        let measured = measured(pack, program, &at, case);
        std::fs::remove_dir_all(&at).ok();
        match measured {
            Ok(runs) => passed &= bench_trace::exact("", case.gate, "runs", runs, 1),
            Err(error) => {
                eprintln!("belated: {}: {error}", case.name);
                passed = false;
            }
        }
    }
    for (at, (name, runs, ends)) in WAITING.into_iter().enumerate() {
        let dir = dir.join(name);
        let measured = waiting(pack, program, &dir, at == 1);
        std::fs::remove_dir_all(&dir).ok();
        match measured {
            Ok((ran, code)) => {
                println!(
                    "belated {name} {}",
                    serde_json::json!({ "runs": ran, "code": code })
                );
                passed &= bench_trace::exact("", runs, "runs", ran, 0);
                let untyped = u64::from(code.as_deref() != Some(RECLAIMED));
                passed &= bench_trace::exact("", ends, "calls", untyped, 0);
            }
            Err(error) => {
                eprintln!("belated: {name}: {error}");
                passed = false;
            }
        }
    }
    let at = dir.join("retiring");
    let measured = retiring(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    match measured {
        Ok((ran, heard)) => {
            println!(
                "belated retiring {}",
                serde_json::json!({ "runs": ran, "heard": heard })
            );
            passed &= bench_trace::exact("", RETIRING, "runs", ran, 1);
            let unanswered = u64::from(heard.is_some());
            passed &= bench_trace::exact("", UNANSWERED, "calls", unanswered, 0);
        }
        Err(error) => {
            eprintln!("belated: retiring: {error}");
            passed = false;
        }
    }
    let at = dir.join("sealed");
    let measured = sealed(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    match measured {
        Ok((order, runs)) => {
            println!(
                "belated sealed {}",
                serde_json::json!({ "order": order, "runs": runs })
            );
            let early = order.iter().take_while(|sent| **sent == "seal").count() as u64;
            passed &= bench_trace::exact("", SEALS, "seals", early, 0);
            passed &= bench_trace::exact("", WAITED, "runs", runs, 1);
        }
        Err(error) => {
            eprintln!("belated: sealed: {error}");
            passed = false;
        }
    }
    passed &= ordered(pack, program, &dir);
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
