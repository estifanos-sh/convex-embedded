//! `lost <pack> <socket> [dir]`: calls that landed, lost their answer, then saw their store emptied,
//! over the bench application's deployment in process as `paired.rs` plays it, each on a device
//! whose replica is keyed by its slot (docs/spec/fields/ids.yaml, Owner). The deployment runs the
//! call and the socket dies before the device hears anything of it; the app relaunches over a store
//! its layout cannot read, so the open empties it and the outbox replays the call
//! (docs/spec/storage/outbox.md, Recovery, Reconcile) under the name it ran under, which its claim
//! or forward carries (docs/spec/storage/outbox.md, Named), so the deployment answers it from the
//! receipt it filed (docs/spec/storage/outbox.md, Twice;
//! docs/spec/mutations/admission.yaml, Resend).
//!
//! - `core lost answer`: a call its device ran (`attachments:attach`), replayed under its claim:
//!   the deployment runs it no more, answers it from its receipt, never `acked`, and the row
//!   stands once.
//! - `core lost forward`: a call the deployment decides (`reads:claim` of a row the device holds
//!   and the deployment no longer does, so the device's run refuses it), forwarded again: the
//!   deployment refuses none of it.
//! - `core lost relaunched`: calls its device ran offline under a writer the deployment never
//!   admitted, one inserting a row and one inserting a row with a collaborative text, its store
//!   emptied before they were sent: each replays under its claim's writer and key, the ids it
//!   minted owned by that writer's prefix, and each row stands once, the text whole.
//! - `core lost renamed`: a call its device ran offline under a writer the deployment never
//!   admitted, replayed under the device's own writer, whose answer is lost and whose store empties
//!   again: the second replay claims the writer the first ran under, the deployment runs it once
//!   and answers the second from its receipt, never `acked`, and the row stands once.
//! - `core lost reforwarded`: the same of a call the deployment decides, forwarded offline over
//!   a row the deployment removed before it ran: the second forward names the writer the first ran
//!   under, and the deployment refuses none of it.
//! - `core lost reordered`: a call its device ran offline under a writer the deployment never
//!   admitted, then a call the deployment decides that reads its row, forwarded offline, the store
//!   emptied twice before either was sent: the call replays before the forward, which the
//!   deployment refuses over the call's row (docs/spec/storage/outbox.md, Reconcile).
//! - `core lost lowered`: Alice adds a mark to a memo above one of Bob's she heard over their link
//!   alone, which the deployment then logs with other ops. Bob's row as logged lands on her device
//!   while the deployment is still to run her push, so her device lowers her record's frontier
//!   (docs/spec/fields/log.yaml, Lowered); the push runs, and her app ends before it hears so.
//!   Opened again, it sends the record rewritten under its seed. The deployment answers it from its
//!   receipt (docs/spec/mutations/admission.yaml, Claim), and her device keeps no
//!   refusal of it and shows the marks the deployment holds.
//! - `core lost action`: a deployment action (`actions:echo`) the deployment runs and whose
//!   socket dies before the device hears its answer: the device dials again and answers its caller
//!   `Connection lost while action was in flight`, never sending it again, as Convex's client
//!   does (`convex/src/browser/sync/request_manager.ts`, `restart`); one asked offline is refused
//!   `EMBEDDED_OFFLINE` and never sent once the device is back (docs/spec/sync/hosted.yaml, Action).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::moved::{pair, read, refusals};
use super::ordered::watch;
use super::{Cut, Dies, Severs, World, object, request};

const RUN: &str = "lost";
const TITLE: &str = "a title written offline";
/// The marks the deployment holds at the end of [`lowered`].
const MARKS: &str = "1,-2,3";
/// Alice's standing list of the vault's memos in [`lowered`], whose page brings the marks' log.
const WATCH: u32 = 90;

/// One case's counts: `(name, unit, count, bound)` each.
type Counted = Vec<(&'static str, &'static str, u64, u64)>;
/// One case: its gate item and its harness.
type Case = (
    &'static str,
    fn(&str, &str, &Path) -> Result<Counted, String>,
);

/// Alice's device calls `name` with `args`, the deployment runs it and the device hears nothing;
/// the app relaunches over a store its layout cannot read and settles. The pushes the deployment
/// ran since the relaunch.
fn severed(world: &mut World, name: &str, args: &Value) -> Result<Vec<serde_json::Value>, String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, name, args)
        },
    }])?;
    world.socket.seat(peer.session);
    if !world.socket.severed(&mut peer.driven, Severs::Carried)? {
        return Err(format!("{name}: its push was never sent"));
    }
    let before = world.socket.pushes()?.len();
    world.relaunched(0, true, &mut |mut driven| {
        driven.unlaid()?;
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })?;
    world.settle()?;
    let pushes = world.socket.pushes()?;
    Ok(pushes.get(before..).unwrap_or_default().to_vec())
}

/// `core lost answer`
fn answer(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let replayed = severed(
        &mut world,
        "attachments:attach",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(0.0)),
        ]),
    )?;
    let sum = |count: &dyn Fn(&serde_json::Value) -> Option<u64>| {
        replayed.iter().filter_map(count).sum::<u64>()
    };
    let rows = world
        .socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .count() as u64;
    world.socket.close();
    Ok(vec![
        (
            "records the emptied store replayed",
            "records",
            sum(&|push| push["sent"].as_u64()),
            1,
        ),
        (
            "runs the deployment made again of a call it answered",
            "runs",
            sum(&|push| push["stepped"]["calls"].as_u64()),
            0,
        ),
        (
            "answers told acked of a call whose receipt the deployment keeps",
            "answers",
            sum(&|push| push["acked"].as_u64()),
            0,
        ),
        ("rows the call stands as", "rows", rows, 1),
    ])
}

fn claim(body: &str, refuse: bool) -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(0.0)),
        ("body", Value::String(body.to_owned())),
        ("refuse", Value::Boolean(refuse)),
    ])
}

/// `core lost forward`
fn forward(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    world.call(0, CallKind::Mutation, "reads:claim", &claim("first", false))?;
    world
        .socket
        .write("reads:remove", &serde_json::json!({ "run": RUN, "n": 0.0 }))?;
    severed(&mut world, "reads:claim", &claim("second", true))?;
    claimed(world)
}

/// The forwards of `reads:claim` the deployment refused, and whether the run's rows stand as the
/// second claim alone; closes the socket.
fn claimed(mut world: World) -> Result<Counted, String> {
    let refused = world
        .socket
        .refused()?
        .iter()
        .filter(|forward| forward["path"] == "reads:claim")
        .count() as u64;
    let bodies: Vec<String> = world
        .socket
        .rows("reads")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .filter_map(|row| row["body"].as_str().map(str::to_owned))
        .collect();
    world.socket.close();
    Ok(vec![
        (
            "forwards the deployment refused of a call it applied",
            "calls",
            refused,
            0,
        ),
        (
            "rows the forwarded call stands as",
            "rows",
            u64::from(bodies == ["second"]),
            1,
        ),
    ])
}

/// The app relaunches online over a store its layout cannot read.
fn emptied(world: &mut World) -> Result<(), String> {
    world.relaunched(0, true, &mut |mut driven| {
        driven.unlaid()?;
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })
}

/// Alice's device runs each of `calls` offline, the app relaunches online over an emptied store
/// and its socket dies at the first push `severs` names as `dies` says, the device hearing nothing
/// of it; then the store empties again and settles. The pushes the deployment ran since the first
/// relaunch.
fn renaming(
    world: &mut World,
    calls: &[(&str, Value)],
    (severs, dies): (Severs, Dies),
) -> Result<Vec<serde_json::Value>, String> {
    world.network(0, false)?;
    for (name, args) in calls {
        let peer = world.peers.first_mut().ok_or("no device")?;
        let call = peer.driven.next_call();
        let stand = Stand::Provider {
            provider: peer.provider,
        };
        peer.driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                stand,
                ..request(CallKind::Mutation, name, args)
            },
        }])?;
    }
    let before = world.socket.pushes()?.len();
    world.socket.cut = Cut::Armed { severs, dies };
    emptied(world)?;
    world.settle()?;
    let cut = world.socket.cut == Cut::Died;
    world.socket.cut = Cut::Whole;
    if !cut {
        return Err("the emptied store's replay was never sent".to_owned());
    }
    emptied(world)?;
    world.settle()?;
    let pushes = world.socket.pushes()?;
    Ok(pushes.get(before..).unwrap_or_default().to_vec())
}

/// `core lost relaunched`
fn relaunched(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    world.network(0, false)?;
    for (name, args) in [
        (
            "attachments:attach",
            object(&[
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(0.0)),
            ]),
        ),
        (
            "titles:seed",
            object(&[
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(0.0)),
                ("title", Value::String(TITLE.to_owned())),
            ]),
        ),
    ] {
        world.call(0, CallKind::Mutation, name, &args)?;
    }
    emptied(&mut world)?;
    world.settle()?;
    let rows = world
        .socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .count() as u64;
    let titles = world
        .socket
        .rows("titles")?
        .iter()
        .filter(|row| row["run"] == RUN && row["title"] == TITLE)
        .count() as u64;
    world.socket.close();
    Ok(vec![
        ("rows the call stands as", "rows", rows, 1),
        (
            "rows the field-writing call stands as, its text whole",
            "rows",
            titles,
            1,
        ),
    ])
}

/// `core lost renamed`
fn renamed(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let attach = object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(0.0)),
    ]);
    let replayed = renaming(
        &mut world,
        &[("attachments:attach", attach)],
        (Severs::Carried, Dies::Ran { first: None }),
    )?;
    let rows = world
        .socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .count() as u64;
    world.socket.close();
    Ok(vec![
        (
            "runs the deployment made of one call",
            "runs",
            replayed
                .iter()
                .filter_map(|push| push["stepped"]["calls"].as_u64())
                .sum(),
            1,
        ),
        (
            "answers told acked of a call whose receipt the deployment keeps",
            "answers",
            replayed
                .iter()
                .filter_map(|push| push["acked"].as_u64())
                .sum(),
            0,
        ),
        ("rows the call stands as", "rows", rows, 1),
    ])
}

/// `core lost reforwarded`
fn reforwarded(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    renaming(
        &mut world,
        &[
            ("reads:claim", claim("first", false)),
            ("reads:claim", claim("second", true)),
        ],
        (
            Severs::Forward,
            Dies::Ran {
                first: Some(("reads:remove", serde_json::json!({ "run": RUN, "n": 0.0 }))),
            },
        ),
    )?;
    claimed(world)
}

/// `core lost reordered`
fn reordered(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    renaming(
        &mut world,
        &[
            ("reads:claim", claim("first", false)),
            ("reads:claim", claim("second", true)),
        ],
        (Severs::Carried, Dies::Unsent),
    )?;
    let bodies: Vec<String> = world
        .socket
        .rows("reads")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .filter_map(|row| row["body"].as_str().map(str::to_owned))
        .collect();
    world.socket.close();
    let stood = |body: &str| bodies.iter().filter(|each| *each == body).count() as u64;
    Ok(vec![
        ("rows the call stands as", "rows", stood("first"), 1),
        (
            "rows the forward stands as, which reads the call's row",
            "rows",
            stood("second"),
            0,
        ),
    ])
}

/// The records of `heard` adding mark `n`, as sent, and the results that answered them.
fn sent(heard: &[String], n: f64) -> (Vec<serde_json::Value>, Vec<serde_json::Value>) {
    let (mut records, mut asked, mut results) = (Vec::new(), Vec::new(), Vec::new());
    for frame in heard {
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(frame) else {
            continue;
        };
        let record = &frame["args"][0]["request"]["record"];
        if frame["type"] == "Mutation" && record["n"] == "vaults:mark" && record["a"]["n"] == n {
            records.push(record.clone());
            asked.push(frame["requestId"].clone());
        } else if frame["type"] == "MutationResponse" && asked.contains(&frame["requestId"]) {
            results.push(frame["result"].clone());
        }
    }
    (records, results)
}

/// The marks the deployment holds of the first memo, joined by commas.
fn deployed(world: &mut World) -> Result<String, String> {
    let rows = world.socket.rows("memos")?;
    let marks = rows
        .iter()
        .find(|row| row["n"] == 0.0)
        .and_then(|row| row["marks"].as_array())
        .ok_or("the deployment holds no marks")?;
    let marks: Vec<String> = marks
        .iter()
        .map(|mark| mark["sub"][0].to_string())
        .collect();
    Ok(marks.join(","))
}

/// `core lost lowered`
fn lowered(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let (mut world, [vault, _], [memo, _]) = pair((pack, program, dir), "lowered")?;
    let mark = |world: &mut World, at: usize, n: f64| {
        let args = object(&[
            ("memo", Value::String(memo.clone())),
            ("n", Value::Float64(n)),
            ("run", Value::String(format!("{RUN}{at}"))),
        ]);
        world
            .call(at, CallKind::Mutation, "vaults:mark", &args)
            .map(drop)
    };
    let marks = |world: &mut World, at: usize| read(world, at, "vaults:marks", (&vault, &memo));
    mark(&mut world, 0, 1.0)?;
    world.settle()?;
    for at in 0..2 {
        let shown = marks(&mut world, at)?;
        if shown != "1" {
            return Err(format!("device {at} holds the marks {shown}"));
        }
    }
    watch(
        &mut world,
        0,
        WATCH,
        "vaults:memos",
        &object(&[("vault", Value::String(vault.clone()))]),
    )?;
    world.refuse(0, true)?;
    world.refuse(1, true)?;
    mark(&mut world, 1, 2.0)?;
    world.settle()?;
    let heard = marks(&mut world, 0)?;
    if heard != "1,2" {
        return Err(format!("alice did not hear bob's mark: {heard}"));
    }
    mark(&mut world, 0, 3.0)?;
    world.socket.write(
        "notes:flag",
        &serde_json::json!({ "run": format!("{RUN}1") }),
    )?;
    world.refuse(1, false)?;
    let alice = world.peer(0)?.session;
    world.socket.heard = Some(Vec::new());
    world.socket.withhold("embedded:push");
    world.refuse(0, false)?;
    world.socket.seat(alice);
    world.socket.unheard()?;
    world.restart_between(0, true, &|_| Ok(()))?;
    let (records, results) = sent(&world.socket.heard.take().unwrap_or_default(), 3.0);
    let [first, again] = records.as_slice() else {
        return Err(format!("alice's record was sent {} times", records.len()));
    };
    if first["s"] != again["s"] || first["w"] == again["w"] {
        return Err("alice's record did not go again lowered".to_owned());
    }
    let held = deployed(&mut world)?;
    if held != MARKS {
        return Err(format!("the deployment holds the marks {held}"));
    }
    // docs/spec/mutations/revisions.yaml, Sequenced: a write applied as Head keeps one of no code.
    let kept = refusals(&mut world, 0, &memo)?
        .iter()
        .filter(|code| !code.is_empty())
        .count() as u64;
    let online = marks(&mut world, 0)?;
    world.network(0, false)?;
    world.restart_between(0, false, &|_| Ok(()))?;
    let offline = marks(&mut world, 0)?;
    world.socket.close();
    Ok(vec![
        (
            "answers telling a device its applied record is another",
            "answers",
            results
                .iter()
                .filter(|result| result.to_string().contains("reclaimed"))
                .count() as u64,
            0,
        ),
        (
            "writes the deployment applied kept under a refusal's code on their device",
            "revisions",
            kept,
            0,
        ),
        (
            "reads of the marks other than the deployment's, online and reopened offline",
            "reads",
            u64::from(online != MARKS) + u64::from(offline != MARKS),
            0,
        ),
    ])
}

/// Device 0 asks the action `name` with `args`: its call.
fn act(world: &mut World, name: &str, args: &Value) -> Result<u32, String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Action, name, args)
        },
    }])?;
    world.socket.seat(peer.session);
    Ok(call)
}

/// Whether device 0 answered `call` failed with `code` or a message holding `words`.
fn refused(world: &mut World, call: u32, code: Option<&str>, words: &str) -> Result<bool, String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    Ok(match peer.driven.settled(call) {
        Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => {
            failure.code.as_deref() == code && failure.message.contains(words)
        }
        _ => false,
    })
}

/// `core lost action`
fn action(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let args = object(&[("text", Value::String(RUN.to_owned()))]);
    let call = act(&mut world, "actions:echo", &args)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    if !world.socket.severed(&mut peer.driven, Severs::Action)? {
        return Err("actions:echo was never sent".to_owned());
    }
    let socket = peer.socket.take().ok_or("no socket")?;
    peer.driven.drive(vec![CoreInput::Closed {
        socket,
        reason: "lost".to_owned(),
        code: None,
    }])?;
    world.settle()?;
    let lost = refused(
        &mut world,
        call,
        None,
        "Connection lost while action was in flight",
    )?;
    world.network(0, false)?;
    let offline = act(&mut world, "actions:echo", &args)?;
    world.settle()?;
    let unsent = refused(&mut world, offline, Some("EMBEDDED_OFFLINE"), "")?;
    world.network(0, true)?;
    let runs = world.socket.sent.get("Action").copied().unwrap_or(0);
    world.socket.close();
    Ok(vec![
        (
            "runs the deployment made of the actions asked",
            "runs",
            runs,
            1,
        ),
        (
            "actions whose socket died answered lost in flight",
            "answers",
            u64::from(lost),
            1,
        ),
        (
            "actions asked offline refused EMBEDDED_OFFLINE",
            "answers",
            u64::from(unsent),
            1,
        ),
    ])
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale lost <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("lost"),
        PathBuf::from,
    );
    let cases: [Case; 8] = [
        ("core lost answer", answer),
        ("core lost forward", forward),
        ("core lost relaunched", relaunched),
        ("core lost renamed", renamed),
        ("core lost reforwarded", reforwarded),
        ("core lost reordered", reordered),
        ("core lost lowered", lowered),
        ("core lost action", action),
    ];
    let mut pass = true;
    for (item, case) in cases {
        let at = dir.join(item.replace(' ', "-"));
        let measured = case(pack, program, &at);
        std::fs::remove_dir_all(&at).ok();
        let counted = match measured {
            Ok(counted) => counted,
            Err(error) => {
                eprintln!("{item}: {error}");
                pass = false;
                continue;
            }
        };
        for (name, unit, count, bound) in counted {
            let held = bench_trace::exact(item, name, unit, count, bound);
            pass &= held;
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
