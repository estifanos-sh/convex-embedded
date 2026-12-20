//! `forwarded <pack> <socket> [dir]`: a replicated mutation that calls a component the deployment
//! installs is the deployment's to decide, whatever its handler makes of the device's refusal
//! (docs/spec/mutations/replay.yaml, Deployment), over the bench application's deployment in
//! process as `paired.rs` plays it.
//!
//! Alice calls `counted:caught`, whose handler catches what its sharded counter call throws:
//! online, the call lands once and answers what the deployment's run returned, `true`, never the
//! device run's caught `false`; made offline, it waits across a relaunch and lands once when she
//! is back online. Her `counted:audited`, whose handler catches what `log.audit` throws, answers
//! the deployment's run's `true` too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::Value;

use super::{Driven, Peer, Socket, World, object, request};

/// What the deployment's sharded counter holds of `name`.
fn counted(world: &mut World, name: &str) -> Result<f64, String> {
    Ok(world
        .socket
        .rows("shardedCounter/counters")?
        .iter()
        .filter(|row| row["name"].as_str() == Some(name))
        .filter_map(|row| row["value"].as_f64())
        .fold(0.0, |sum, value| sum + value))
}

fn caught(name: &str) -> Value {
    object(&[("name", Value::String(name.to_owned()))])
}

/// The online call's answer and count, the offline call's count before the relaunch, after it
/// and once online, and its answer.
fn forwarded(pack: &str, program: &str, dir: &Path) -> Result<serde_json::Value, String> {
    let mut world = World {
        socket: Socket::open(program)?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        unlinked: 0,
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        late: None,
    };
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;

    let online = world.call(0, CallKind::Mutation, "counted:caught", &caught("online"));
    let audited = world.call(
        0,
        CallKind::Mutation,
        "counted:audited",
        &object(&[("action", Value::String("visited".to_owned()))]),
    );
    let landed = counted(&mut world, "online")?;

    world.network(0, false)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "counted:caught", &caught("offline")),
    }])?;
    world.settle()?;
    let waited = world
        .peers
        .first_mut()
        .ok_or("no device")?
        .driven
        .settled(call);
    let before = counted(&mut world, "offline")?;
    world.restart_between(0, false, &|_| Ok(()))?;
    let relaunched = counted(&mut world, "offline")?;
    world.network(0, true)?;
    world.settle()?;
    let after = counted(&mut world, "offline")?;
    let again = world.call(0, CallKind::Mutation, "counted:caught", &caught("offline"));
    let twice = counted(&mut world, "offline")?;

    let said = |answer: &Result<Value, String>| match answer {
        Ok(Value::Boolean(landed)) => serde_json::json!(landed),
        Ok(other) => serde_json::json!(format!("{other:?}")),
        Err(error) => serde_json::json!(error),
    };
    Ok(serde_json::json!({
        "online": { "answer": said(&online), "counted": landed, "audited": said(&audited) },
        "offline": {
            "settled offline": waited.is_some(),
            "counted offline": before,
            "counted relaunched offline": relaunched,
            "counted online": after,
            "a later call's answer": said(&again),
            "counted after it": twice,
        },
    }))
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale forwarded <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/forwarded"),
        PathBuf::from,
    );
    let outcome = forwarded(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let found = match outcome {
        Ok(found) => found,
        Err(error) => {
            eprintln!("RED forwarded: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!("forwarded {found}");
    let pass = found["online"]["answer"] == serde_json::json!(true)
        && found["online"]["counted"] == serde_json::json!(1.0)
        && found["online"]["audited"] == serde_json::json!(true)
        && found["offline"]["settled offline"] == serde_json::json!(false)
        && found["offline"]["counted offline"] == serde_json::json!(0.0)
        && found["offline"]["counted relaunched offline"] == serde_json::json!(0.0)
        && found["offline"]["counted online"] == serde_json::json!(1.0)
        && found["offline"]["a later call's answer"] == serde_json::json!(true)
        && found["offline"]["counted after it"] == serde_json::json!(2.0);
    println!(
        "gate {}",
        serde_json::json!({ "gate": "a replicated mutation calling an installed component, or log.audit, its handler catching the device's refusal, is the deployment's to decide: online it lands once with the deployment's answer, offline it waits across a relaunch and lands once (mutations/replay.yaml, Deployment)", "pass": pass })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        eprintln!("RED forwarded: {found}");
        ExitCode::FAILURE
    }
}
