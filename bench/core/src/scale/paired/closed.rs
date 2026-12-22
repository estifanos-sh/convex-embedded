//! `closed <pack> <socket> [dir]`: a forwarded call waiting at its barrier while its host closes,
//! over the bench application's deployment in process as `paired.rs` plays it. Alice claims row 0
//! of a run offline, so its push waits unsent, then claims the row again, refused where it is
//! taken: her device's run throws, so the deployment decides the call and it waits at the barrier
//! of the push before it (docs/spec/mutations/online.yaml, Offline). Her host closes the store.
//! The close answers the call as it answers every unanswered call, and keeps it: her next launch,
//! online, sends it, and the deployment refuses it as taken (docs/spec/mutations/online.yaml,
//! Offline; docs/spec/storage/outbox.md, Forwarded). Then she writes a table no schema names by a
//! handler that catches a refusal, and writes a row by whether an id is one of that table's, both
//! which the deployment decides; reads it and asks whose the id is, online and offline, which both
//! sides refuse in the same words; and reaches it from local functions, which refuse it. Offline she
//! also writes what a handler caught reaching a device-only table, which the deployment's run writes
//! alike (docs/spec/mutations/replay.yaml, Deployment; docs/spec/search/vector.yaml, Surface).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::{Socket, World, object, request};

const RUN: &str = "closed";
/// docs/spec/errors/codes.yaml, Rethrown; docs/spec/errors/names.yaml, Embedded
const CROSSED: &str = r#"[{"said":"ConvexError: taken","data":"taken"},{"said":"ConvexError: Replicated functions cannot access non-replicated table finds.","data":{"code":"EMBEDDED_UNSUPPORTED","message":"Replicated functions cannot access non-replicated table finds."}}]"#;

/// What the device and the deployment showed at each step.
struct Closed {
    /// What the call answered before its host closed the store.
    early: Option<String>,
    /// What the call answered once its host closed the store.
    answered: Option<String>,
    /// The claims the deployment ran of the call once the store opened again online.
    relaunched: usize,
    strayed: Strayed,
}

/// What a table no schema names showed.
struct Strayed {
    /// What the write of a table no schema names answered, and its rows on the deployment.
    stray: (String, usize),
    /// Whether the device answered, offline, the write by whether an id is one of that table's, and
    /// the body its row holds on the deployment once online.
    named: (bool, String),
    /// What each read of it answered online, then offline.
    reads: Vec<String>,
    /// What each local function reaching it answered.
    locals: Vec<String>,
    /// What a mutation's handler caught of each reach of a device-only table, its own and a nested
    /// call's, as the device's run wrote it offline and as the deployment's did.
    caught: (String, String),
    /// What a mutation's handler caught of each call Convex refuses.
    misused: String,
    /// What an action caught of the mutations it called that refused.
    crossed: String,
}

/// The forwards of `reads:claim` the deployment ran and refused.
fn claimed(socket: &mut Socket) -> Result<usize, String> {
    Ok(socket
        .refused()?
        .iter()
        .filter(|forward| forward["path"] == "reads:claim")
        .count())
}

fn claim(body: &str, refuse: bool) -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(0.0)),
        ("body", Value::String(body.to_owned())),
        ("refuse", Value::Boolean(refuse)),
    ])
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Closed, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.online = false;
    peer.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    world.call(0, CallKind::Mutation, "reads:claim", &claim("first", false))?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, "reads:claim", &claim("second", true))
        },
    }])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let early = peer.driven.settled(call).map(|answer| kind(&answer));
    let close = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Close { call: close }])?;
    let answered = peer.driven.settled(call).map(|answer| kind(&answer));
    world.relaunched(0, true, &mut |mut driven| {
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })?;
    world.settle()?;
    let relaunched = claimed(&mut world.socket)?;
    let strayed = strayed(&mut world)?;
    world.socket.close();
    Ok(Closed {
        early,
        answered,
        relaunched,
        strayed,
    })
}

/// What reaches a table no schema names, online and off.
fn strayed(world: &mut World) -> Result<Strayed, String> {
    let written = object(&[
        ("run", Value::String(RUN.to_owned())),
        ("body", Value::String("written".to_owned())),
    ]);
    let stray = match world.call(0, CallKind::Mutation, "reads:stray", &written) {
        Ok(value) => value.as_str().unwrap_or("no body").to_owned(),
        Err(refused) => refused,
    };
    let rows = world.socket.rows("strays")?;
    let id = rows
        .first()
        .and_then(|row| row["_id"].as_str())
        .unwrap_or("none");
    let id = ("id", Value::String(id.to_owned()));
    let named = object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(1.0)),
        id.clone(),
    ]);
    let asked = |world: &mut World, kind: CallKind, name: &str, args: &Value| {
        world
            .call(0, kind, name, args)
            .map_or_else(|refused| refused, |_| "returned".to_owned())
    };
    let reached = object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(2.0)),
        id.clone(),
    ]);
    let id = object(&[id]);
    let read = |world: &mut World| {
        [
            asked(world, CallKind::Query, "reads:strays", &object(&[])),
            asked(world, CallKind::Query, "reads:straying", &id),
        ]
    };
    let mut reads = read(world).to_vec();
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.online = false;
    peer.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    reads.extend(read(world));
    let locals = [
        (CallKind::Mutation, "local/linear:strayWrite"),
        (CallKind::Action, "local/linear:straySearch"),
    ]
    .map(|(kind, name)| asked(world, kind, name, &object(&[])))
    .to_vec();
    let crossed = world.call(0, CallKind::Action, "local/linear:crossed", &object(&[]))?;
    let early_named = world
        .loaded(0, CallKind::Mutation, "reads:strayed", &named)?
        .is_some();
    let device = world.call(0, CallKind::Mutation, "reads:caught", &reached)?;
    let device = device.as_str().unwrap_or("no text").to_owned();
    let misusing = object(&[("run", Value::String(RUN.to_owned()))]);
    let misused = world.call(0, CallKind::Mutation, "reads:misused", &misusing)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.online = true;
    peer.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    world.settle()?;
    let written = world.socket.rows("reads")?;
    let body = |n: f64| {
        written
            .iter()
            .find(|row| row["run"] == RUN && row["n"] == n)
            .and_then(|row| row["body"].as_str())
            .unwrap_or("no row")
            .to_owned()
    };
    Ok(Strayed {
        stray: (stray, rows.len()),
        named: (early_named, body(1.0)),
        caught: (device, body(2.0)),
        misused: misused.as_str().unwrap_or("no text").to_owned(),
        crossed: crossed.as_str().unwrap_or("no text").to_owned(),
        reads,
        locals,
    })
}

fn kind(answer: &CoreAnswer) -> String {
    match answer {
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => format!(
            "{} {}",
            failure.code.as_deref().unwrap_or("uncoded"),
            failure.message
        ),
        CoreAnswer::Left => "left".to_owned(),
        CoreAnswer::Returned { .. } => "returned".to_owned(),
        _ => "other".to_owned(),
    }
}

fn told(closed: &Closed) -> serde_json::Value {
    serde_json::json!({
        "early": closed.early,
        "answered": closed.answered,
        "relaunched": closed.relaunched,
        "stray": closed.strayed.stray.0,
        "strays": closed.strayed.stray.1,
        "named": closed.strayed.named,
        "reads": closed.strayed.reads,
        "locals": closed.strayed.locals,
        "caught": closed.strayed.caught,
        "misused": closed.strayed.misused,
        "crossed": closed.strayed.crossed,
    })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale closed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("closed"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let closed = match measured {
        Ok(closed) => closed,
        Err(error) => {
            eprintln!("closed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!("closed {}", told(&closed));
    let unanswered = closed
        .answered
        .as_deref()
        .is_some_and(|answer| answer.starts_with("EMBEDDED_CLOSED"));
    let passes = [
        (
            "forwarded calls at their barrier answered before their host closes",
            u64::from(closed.early.is_some()),
            0,
        ),
        (
            "forwarded calls at their barrier the close answers as unanswered",
            u64::from(unanswered),
            1,
        ),
        (
            "forwarded calls the deployment runs once their store opens again online",
            closed.relaunched as u64,
            1,
        ),
        (
            "writes of a table no schema names that land on the deployment and answer their row",
            u64::from(closed.strayed.stray.0 == "written" && closed.strayed.stray.1 == 1),
            1,
        ),
        (
            "reads of a table no schema names refused as the deployment refuses them, online and off",
            closed.strayed.reads.iter().filter(|read| read.ends_with(
                "EMBEDDED_UNSUPPORTED Replicated functions cannot access non-replicated table strays.",
            )).count() as u64,
            4,
        ),
        (
            "writes by whether an id is of a table no schema names that wait offline and land as the deployment tells it",
            u64::from(!closed.strayed.named.0 && closed.strayed.named.1 == "named"),
            1,
        ),
        (
            "local reaches of a table no schema names refused",
            closed.strayed.locals.iter().filter(|local| local.ends_with(
                "EMBEDDED_UNSUPPORTED Local functions cannot access non-replicated table strays.",
            )).count() as u64,
            2,
        ),
        (
            "Convex's own refusals a device's handler caught as Convex's plain errors",
            closed.strayed.misused.matches("{\"plain\":\"Error: ").count() as u64,
            9,
        ),
        (
            "refusals of an action's nested calls it caught as the ConvexError the handler threw or the deployment does",
            u64::from(closed.strayed.crossed == CROSSED),
            1,
        ),
        (
            "writes of a device-only table's caught refusals the deployment's run writes as the device's did",
            u64::from(
                closed.strayed.caught.0 == closed.strayed.caught.1
                    && closed.strayed.caught.0.matches("\"message\":\"Replicated functions cannot access").count() == 8,
            ),
            1,
        ),
    ]
    .map(|(name, count, bound)| {
        bench_trace::exact("core close forwarded", name, "calls", count, bound)
    });
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
