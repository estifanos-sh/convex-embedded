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
//! - `core lost beneath`: Alice adds to a memo's marks, a list written by its log, or its lines, one
//!   held in chunks, above Bob's edit, which she heard over their link alone, then labels another
//!   memo. Bob's record leaves the field as it stands on the deployment, where a page returned him
//!   the memo and where none did, is refused there, never reaches it, reaches it after hers, or
//!   reaches it once she removed him from the vault. Hers lands whichever it is, for Convex applies
//!   an honest member's mutation, and the deployment can run this one's handler at head
//!   (docs/spec/principles.yaml, Convex). docs/spec/fields/log.yaml, Stated, asks the refusal
//!   today, so the fix amends that rule. The label lands behind it, and online she reads what the
//!   deployment holds (docs/spec/sync/peers.yaml, Switched).
//!   She writes the marks through her handler's own read, or hands them whole, Bob's among them. In
//!   one case her store is emptied before she returns, in one it changes its writer, and in one the
//!   application adds a mark beside them. What she puts inside Bob's own mark lands only once his is logged, and is hers to see
//!   refused otherwise. A mark's numbers her client hands with Bob's among them land under a declared
//!   argument, and are refused under none, where the deployment cannot tell his from hers.
//!   The mark she adds on her second device, linked to her first, shows there too, as a line does
//!   (docs/spec/sync/peers.yaml, Overlaid).
//! - `core lost tailed`: Alice adds a mark to a memo, the deployment runs her push and her socket
//!   dies before she hears so, and Bob adds one after it. Back online, her push sent again and not
//!   answered yet, she opens the vault's memos: the marks' tail brings her own mark, on which her
//!   device waits for the push. It asks no tail twice alike until the push answers, then shows Bob's
//!   mark (docs/spec/fields/feeds.yaml, Tail).
//! - `core lost action`: a deployment action (`actions:echo`) the deployment runs and whose
//!   socket dies before the device hears its answer: the device dials again and answers its caller
//!   `Connection lost while action was in flight`, never sending it again, as Convex's client
//!   does (`convex/src/browser/sync/request_manager.ts`, `restart`); one asked offline is refused
//!   `EMBEDDED_OFFLINE` and never sent once the device is back (docs/spec/sync/hosted.yaml, Action).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::audiences::{opened, vaults};
use super::moved::{memos, pair, read, refusals};
use super::ordered::watch;
use super::reseated::approved;
use super::{Cut, Dies, Severs, World, object, request};
use crate::scale::scratch;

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

/// Alice's device relaunched online, its store writing under a fresh writer
/// (docs/spec/sync/reclaim.yaml, Rotate).
fn rotated(world: &mut World) -> Result<(), String> {
    let standing = world.peer(0)?.driven.core.standing();
    world.restart_between(0, true, &|path| {
        let store = storage::EmbeddedStore::open(
            &path.to_string_lossy(),
            "",
            &standing,
            super::super::device::entropy(),
            crate::KEY,
            super::super::device::now(1),
        )
        .map_err(|error| error.to_string())?;
        store
            .replica()
            .rotate(None)
            .map_err(|error| error.to_string())?;
        store.close().map_err(|error| error.to_string())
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
        let record = &frame["args"][0]["request"]["records"][0];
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
    let kept = refusals(&mut world, 0, &memo)?.len() as u64;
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

/// The tail reads [`tailed`] has answered, one asked after them left unanswered.
const TAILS: usize = 16;

/// `core lost tailed`
fn tailed(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let (mut world, [vault, _], [memo, _]) = pair((pack, program, dir), "tailed")?;
    Shared::Marks.append(&mut world, 0, (&memo, "1"), false)?;
    world.settle()?;
    let alice = world.peer(0)?.session;
    world.socket.withhold("embedded:push");
    Shared::Marks.append(&mut world, 0, (&memo, "2"), false)?;
    if world.socket.withholds() == 0 {
        return Err("alice's push was never sent".to_owned());
    }
    world.socket.seat(alice);
    world.socket.unheard()?;
    world.refuse(0, true)?;
    Shared::Marks.append(&mut world, 1, (&memo, "3"), false)?;
    world.settle()?;
    let held = Shared::Marks.deployed(&mut world)?;
    if held != "1,2,3" {
        return Err(format!("the deployment holds the marks {held}"));
    }
    world.socket.withhold("embedded:push");
    world.refuse(0, false)?;
    if world.socket.withholds() == 0 {
        return Err("alice's push was not sent again".to_owned());
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    let listed = object(&[("vault", Value::String(vault.clone()))]);
    peer.driven.drive(vec![CoreInput::Watch {
        watch: WATCH,
        provider: peer.provider,
        request: request(CallKind::Query, "vaults:memos", &listed),
        hosted: true,
    }])?;
    let asked = std::cell::RefCell::new(Vec::new());
    world.socket.seat(peer.session);
    world.socket.answering(&mut peer.driven, &|frame| {
        let mut asked = asked.borrow_mut();
        let before = asked.len();
        let changes = frame["modifications"].as_array().into_iter().flatten();
        asked.extend(
            changes
                .map(|change| &change["args"][0]["request"])
                .filter(|request| request["kind"] == "tail")
                .map(serde_json::Value::to_string),
        );
        asked.len() > before && before >= TAILS
    })?;
    let mut asked = asked.into_inner();
    let reads = asked.len();
    if reads == 0 {
        return Err("alice's device read no tail".to_owned());
    }
    asked.sort_unstable();
    asked.dedup();
    let peer = world.peers.first_mut().ok_or("no device")?;
    world.socket.seat(peer.session);
    world.socket.unwithhold(&mut peer.driven)?;
    world.settle()?;
    let shown = read(&mut world, 0, "vaults:marks", (&vault, &memo))?;
    world.socket.close();
    Ok(vec![
        (
            "tail reads that stopped at a push not answered yet and were asked again unchanged",
            "reads",
            (reads - asked.len()) as u64,
            0,
        ),
        (
            "marks logged after hers her device does not show once its push answers",
            "reads",
            u64::from(shown != held),
            0,
        ),
    ])
}

/// What became of Bob's record, which Alice's stands on.
#[derive(Clone, Copy, PartialEq)]
enum Beneath {
    /// Its handler left the field as it stood, a page having returned Bob the row.
    Unwritten,
    /// The same, no page having returned him the row.
    Unshown,
    Refused,
    /// It never reaches the deployment.
    Away,
    /// The same, her store emptied before she returns.
    Emptied,
    /// The same, her store writing under another writer once she returns.
    Rotated,
    /// It reaches the deployment after Alice's.
    Later,
    /// The same, the application having added "9" on the deployment before either.
    Joined,
    /// The same, once she removed him from the vault.
    Removed,
}

impl Beneath {
    /// What the marks may read once both of them are back.
    const fn both(self) -> &'static [&'static str] {
        match self {
            Self::Later => &["0,1,2,3", "0,1,3,2"],
            Self::Joined => &[
                "0,1,2,3,9",
                "0,1,2,9,3",
                "0,1,3,2,9",
                "0,1,3,9,2",
                "0,1,9,2,3",
                "0,1,9,3,2",
            ],
            _ => &["0,1,3"],
        }
    }
}

/// The field the two write.
#[derive(Clone, Copy, PartialEq)]
enum Shared {
    /// The marks, a list written by its log.
    Marks,
    /// The marks, Alice's call handing them whole.
    Whole,
    /// The lines, a list held in chunks.
    Lines,
}

impl Shared {
    const fn field(self) -> &'static str {
        match self {
            Self::Marks | Self::Whole => "marks",
            Self::Lines => "lines",
        }
    }

    /// What the deployment holds of it in the first memo.
    fn deployed(self, world: &mut World) -> Result<String, String> {
        let rows = world.socket.rows("memos")?;
        let held = rows
            .iter()
            .find(|row| row["n"] == 0.0)
            .and_then(|row| row[self.field()].as_array())
            .ok_or("the deployment holds no list")?;
        let parts: Vec<String> = held
            .iter()
            .map(|item| {
                item["text"]
                    .as_str()
                    .map_or_else(|| item["sub"][0].to_string(), str::to_owned)
            })
            .collect();
        Ok(parts.join(","))
    }

    /// Device `at` adds `text` to it in `memo`.
    fn append(
        self,
        world: &mut World,
        at: usize,
        (memo, text): (&str, &str),
        refuses: bool,
    ) -> Result<(), String> {
        let args = object(&[
            ("memo", Value::String(memo.to_owned())),
            ("to", Value::String(self.field().to_owned())),
            ("text", Value::String(text.to_owned())),
            ("run", Value::String(format!("{RUN}{at}"))),
            ("refuses", Value::Boolean(refuses)),
        ]);
        world
            .call(at, CallKind::Mutation, "vaults:append", &args)
            .map(drop)
    }

    /// Alice adds "3" to it in `memo`, through the handler's read or handing it whole.
    fn stand(self, world: &mut World, (vault, memo): (&str, &str)) -> Result<(), String> {
        if self != Self::Whole {
            return self.append(world, 0, (memo, "3"), false);
        }
        let mut marks = shown_marks(world, 0, (vault, memo))?;
        marks.push(object(&[("sub", Value::Array(vec![Value::Float64(3.0)]))]));
        let args = object(&[
            ("memo", Value::String(memo.to_owned())),
            ("marks", Value::Array(marks)),
        ]);
        world
            .call(0, CallKind::Mutation, "vaults:remark", &args)
            .map(drop)
    }
}

/// `memo`'s marks as device `at` shows them, each with the id its next write names it by.
fn shown_marks(
    world: &mut World,
    at: usize,
    (vault, memo): (&str, &str),
) -> Result<Vec<Value>, String> {
    let asked = world.peer_mut(at)?.driven.next_call();
    let args = object(&[
        ("memo", Value::String(memo.to_owned())),
        ("vault", Value::String(vault.to_owned())),
        ("read", Value::Float64(f64::from(asked))),
    ]);
    let row = world.loaded(at, CallKind::Query, "vaults:opened", &args)?;
    match row.as_ref().map(|row| row.get("marks")) {
        Some(Some(Value::Array(marks))) => Ok(marks.clone()),
        Some(None) => Ok(Vec::new()),
        _ => Err(format!("device {at} reads no marks")),
    }
}

/// What Alice's write came to.
#[derive(Default)]
struct Stood {
    /// The codes her device keeps of refused writes, and the times the deployment's list was not
    /// the one her write leaves.
    missing: u64,
    /// Her online reads other than the deployment's list.
    apart: u64,
    /// Her label of the other memo, where the deployment lacks it.
    unlabelled: u64,
}

/// `core lost beneath`: Alice's write and her label, Bob's record settled as `beneath` says, read
/// once she is back and, where he returns after her, once he is.
fn beneath(at: (&str, &str, &Path), shared: Shared, beneath: Beneath) -> Result<Stood, String> {
    let (mut world, [vault, _], [memo, other]) = pair(at, "beneath")?;
    let query = format!("vaults:{}", shared.field());
    let shows = |world: &mut World, at: usize| read(world, at, &query, (&vault, &memo));
    let refuses = beneath == Beneath::Refused;
    shared.append(&mut world, 0, (&memo, "0"), false)?;
    world.settle()?;
    let listed = object(&[("vault", Value::String(vault.clone()))]);
    watch(&mut world, 0, WATCH, "vaults:memos", &listed)?;
    watch(&mut world, 0, WATCH + 1, "vaults:members", &listed)?;
    if beneath != Beneath::Unshown {
        watch(&mut world, 1, WATCH, "vaults:memos", &listed)?;
    }
    world.settle()?;
    shared.append(&mut world, 0, (&memo, "1"), false)?;
    world.settle()?;
    world.refuse(0, true)?;
    world.refuse(1, true)?;
    shared.append(&mut world, 1, (&memo, "2"), refuses)?;
    world.settle()?;
    let heard = shows(&mut world, 0)?;
    if heard != "0,1,2" {
        return Err(format!("alice did not hear bob's write: {heard}"));
    }
    shared.stand(&mut world, (&vault, &memo))?;
    let label = object(&[
        ("memo", Value::String(other)),
        ("label", Value::String(RUN.to_owned())),
    ]);
    world.call(0, CallKind::Mutation, "vaults:relabel", &label)?;
    if matches!(
        beneath,
        Beneath::Unwritten | Beneath::Unshown | Beneath::Refused
    ) {
        world.socket.write(
            "notes:flag",
            &serde_json::json!({ "run": format!("{RUN}1") }),
        )?;
        world.refuse(1, false)?;
        let bare = shared.deployed(&mut world)?;
        if bare != "0,1" {
            return Err(format!("bob's record wrote the field: {bare}"));
        }
    }
    if beneath == Beneath::Removed {
        let rows = world.socket.rows("vaultMembers")?;
        let bob = rows
            .iter()
            .filter(|row| row["vault"] == vault.as_str())
            .filter_map(|row| row["user"].as_str())
            .find(|user| user.contains("bob"))
            .ok_or("the vault seats no bob")?;
        let args = object(&[
            ("vault", Value::String(vault.clone())),
            ("user", Value::String(bob.to_owned())),
        ]);
        world.call(0, CallKind::Mutation, "vaults:remove", &args)?;
    }
    if beneath == Beneath::Joined {
        let rows = world.socket.rows("memos")?;
        let hosted = rows.iter().find(|row| row["n"] == 0.0).ok_or("no memo")?;
        let args = serde_json::json!({ "memo": hosted["_id"], "n": 9 });
        world.socket.write("vaults:joinMark", &args)?;
    }
    match beneath {
        Beneath::Emptied => emptied(&mut world)?,
        Beneath::Rotated => rotated(&mut world)?,
        _ => {}
    }
    let alice = world.peer(0)?.session;
    world.refuse(0, false)?;
    world.socket.seat(alice);
    world.settle()?;
    let mut stood = Stood::default();
    let mut look = |world: &mut World, whole: &[&str]| -> Result<(), String> {
        let held = shared.deployed(world)?;
        stood.missing += u64::from(!whole.contains(&held.as_str()));
        stood.apart += u64::from(shows(world, 0)? != held);
        Ok(())
    };
    look(
        &mut world,
        if beneath == Beneath::Joined {
            &["0,1,3,9", "0,1,9,3"]
        } else {
            &["0,1,3"]
        },
    )?;
    if matches!(beneath, Beneath::Later | Beneath::Joined | Beneath::Removed) {
        world.refuse(1, false)?;
        world.settle()?;
        look(&mut world, beneath.both())?;
    }
    let labelled = |row: &serde_json::Value| row["n"] == 1.0 && row["label"] == RUN;
    stood.unlabelled = u64::from(!world.socket.rows("memos")?.iter().any(labelled));
    stood.missing += refusals(&mut world, 0, &memo)?.len() as u64;
    world.socket.close();
    Ok(stood)
}

/// Alice's client shows a mark's numbers "0,1" and Bob's "2" over their link alone, and hands them
/// without the 1 and with a 3 more, as the whole list its argument declares or under no declared
/// argument, which the deployment cannot tell from writing his 2 again
/// (docs/spec/fields/log.yaml, Stated). What the deployment holds once she is back, and once he is,
/// and the refusals she keeps.
fn renumbered(at: (&str, &str, &Path), declared: bool) -> Result<([String; 2], usize), String> {
    std::fs::remove_dir_all(at.2).ok();
    let (mut world, [vault, _], [memo, _]) = pair(at, "renumbered")?;
    let write = |world: &mut World, at: usize, sub: &[f64], declared: bool| {
        let sub = Value::Array(sub.iter().copied().map(Value::Float64).collect());
        if !declared {
            let args = object(&[("memo", Value::String(memo.clone())), ("sub", sub)]);
            return world
                .call(at, CallKind::Mutation, "vaults:handSub", &args)
                .map(drop);
        }
        let mut mark = shown_marks(world, at, (&vault, &memo))?
            .into_iter()
            .next()
            .and_then(|mark| match mark {
                Value::Object(mark) => Some(mark),
                _ => None,
            })
            .unwrap_or_default();
        mark.insert("sub".to_owned(), sub);
        let args = object(&[
            ("memo", Value::String(memo.clone())),
            ("marks", Value::Array(vec![Value::Object(mark)])),
        ]);
        world
            .call(at, CallKind::Mutation, "vaults:remark", &args)
            .map(drop)
    };
    let held = |world: &mut World| -> Result<String, String> {
        let rows = world.socket.rows("memos")?;
        let row = rows.iter().find(|row| row["n"] == 0.0).ok_or("no memo")?;
        let sub = row["marks"][0]["sub"].as_array().ok_or("no mark")?;
        Ok(sub
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(","))
    };
    write(&mut world, 0, &[0.0, 1.0], true)?;
    world.settle()?;
    let listed = object(&[("vault", Value::String(vault.clone()))]);
    for at in 0..2 {
        watch(&mut world, at, WATCH, "vaults:memos", &listed)?;
    }
    world.settle()?;
    world.refuse(0, true)?;
    world.refuse(1, true)?;
    write(&mut world, 1, &[0.0, 1.0, 2.0], true)?;
    world.settle()?;
    let heard = read(&mut world, 0, "vaults:marks", (&vault, &memo))?;
    if heard != "0+1+2" {
        return Err(format!("alice did not hear bob's number: {heard}"));
    }
    write(&mut world, 0, &[0.0, 2.0, 3.0], declared)?;
    let mut left = <[String; 2]>::default();
    for (at, left) in left.iter_mut().enumerate() {
        let session = world.peer(at)?.session;
        world.refuse(at, false)?;
        world.socket.seat(session);
        world.settle()?;
        *left = held(&mut world)?;
    }
    let kept = refusals(&mut world, 0, &memo)?.len();
    world.socket.close();
    Ok((left, kept))
}

/// Alice puts a "3" inside the mark "2" Bob added, which she heard over their link alone, and he
/// comes back before her or after. The marks the deployment holds once both are back, and the
/// refusals she keeps: what she wrote has a place only once his mark is logged
/// (docs/spec/fields/log.yaml, Stated).
fn inside(at: (&str, &str, &Path), before: bool) -> Result<(String, usize), String> {
    std::fs::remove_dir_all(at.2).ok();
    let (mut world, [vault, _], [memo, _]) = pair(at, "inside")?;
    let listed = object(&[("vault", Value::String(vault.clone()))]);
    for at in 0..2 {
        Shared::Marks.append(&mut world, at, (&memo, &at.to_string()), false)?;
        world.settle()?;
    }
    for at in 0..2 {
        watch(&mut world, at, WATCH, "vaults:memos", &listed)?;
    }
    world.settle()?;
    world.refuse(0, true)?;
    world.refuse(1, true)?;
    Shared::Marks.append(&mut world, 1, (&memo, "2"), false)?;
    world.settle()?;
    let mut marks = shown_marks(&mut world, 0, (&vault, &memo))?;
    let (3, Some(Value::Object(his))) = (marks.len(), marks.last_mut()) else {
        return Err("alice did not hear bob's mark".to_owned());
    };
    his.insert(
        "sub".to_owned(),
        Value::Array(vec![Value::Float64(2.0), Value::Float64(3.0)]),
    );
    let args = object(&[
        ("memo", Value::String(memo.clone())),
        ("marks", Value::Array(marks)),
    ]);
    world.call(0, CallKind::Mutation, "vaults:remark", &args)?;
    for at in if before { [1, 0] } else { [0, 1] } {
        let session = world.peer(at)?.session;
        world.refuse(at, false)?;
        world.socket.seat(session);
        world.settle()?;
    }
    let rows = world.socket.rows("memos")?;
    let row = rows.iter().find(|row| row["n"] == 0.0).ok_or("no memo")?;
    let held = row["marks"]
        .as_array()
        .ok_or("no marks")?
        .iter()
        .map(|mark| mark["sub"].to_string())
        .collect();
    let kept = refusals(&mut world, 0, &memo)?.len();
    world.socket.close();
    Ok((held, kept))
}

/// Alice's "3" over Bob's "2", both away and linked, then Bob back alone and his record refused: what
/// she reads before the deployment hears from her (docs/spec/fields/merge.yaml, Replaced).
fn withdrawn(at: (&str, &str, &Path), shared: Shared) -> Result<String, String> {
    let (mut world, [vault, _], [memo, _]) = pair(at, "withdrawn")?;
    let query = format!("vaults:{}", shared.field());
    let shows = |world: &mut World, at: usize| read(world, at, &query, (&vault, &memo));
    shared.append(&mut world, 0, (&memo, "0"), false)?;
    world.settle()?;
    let listed = object(&[("vault", Value::String(vault.clone()))]);
    watch(&mut world, 0, WATCH, "vaults:memos", &listed)?;
    watch(&mut world, 0, WATCH + 1, "vaults:members", &listed)?;
    watch(&mut world, 1, WATCH, "vaults:memos", &listed)?;
    world.settle()?;
    shared.append(&mut world, 0, (&memo, "1"), false)?;
    world.settle()?;
    world.refuse(0, true)?;
    world.refuse(1, true)?;
    shared.append(&mut world, 1, (&memo, "2"), true)?;
    world.settle()?;
    shared.append(&mut world, 0, (&memo, "3"), false)?;
    world.settle()?;
    let linked = shows(&mut world, 0)?;
    if linked != "0,1,2,3" {
        return Err(format!("alice does not show both edits: {linked}"));
    }
    world.socket.write(
        "notes:flag",
        &serde_json::json!({ "run": format!("{RUN}1") }),
    )?;
    world.refuse(1, false)?;
    world.settle()?;
    let left = shows(&mut world, 0)?;
    let held = shared.deployed(&mut world)?;
    if held != "0,1" {
        return Err(format!("a record reached the deployment: {held}"));
    }
    world.socket.close();
    Ok(left)
}

/// What Alice shows, away and linked to Bob, once he added "2" to `shared` and once she added "3",
/// and what he shows then, device `wrote` having written its "0" and "1" while the other only showed them
/// (docs/spec/sync/peers.yaml, Placed). Both show every edit once both are back.
fn showed(at: (&str, &str, &Path), shared: Shared, wrote: usize) -> Result<[String; 3], String> {
    std::fs::remove_dir_all(at.2).ok();
    let (mut world, [vault, _], [memo, _]) = pair(at, "showed")?;
    let query = format!("vaults:{}", shared.field());
    let shows = |world: &mut World, at: usize| read(world, at, &query, (&vault, &memo));
    let listed = object(&[("vault", Value::String(vault.clone()))]);
    watch(&mut world, 0, WATCH, "vaults:memos", &listed)?;
    watch(&mut world, 0, WATCH + 1, "vaults:members", &listed)?;
    watch(&mut world, 1, WATCH, "vaults:memos", &listed)?;
    for text in ["0", "1"] {
        shared.append(&mut world, wrote, (&memo, text), false)?;
        world.settle()?;
    }
    for at in 0..2 {
        world.refuse(at, true)?;
    }
    shared.append(&mut world, 1, (&memo, "2"), false)?;
    world.settle()?;
    let heard = shows(&mut world, 0)?;
    shared.append(&mut world, 0, (&memo, "3"), false)?;
    world.settle()?;
    let [over, his] = [shows(&mut world, 0)?, shows(&mut world, 1)?];
    for at in [1, 0] {
        world.refuse(at, false)?;
        world.settle()?;
    }
    let held = shared.deployed(&mut world)?;
    let back = [shows(&mut world, 0)?, shows(&mut world, 1)?];
    if held != "0,1,2,3" || back.iter().any(|shown| *shown != held) {
        return Err(format!("back online, {held} is shown as {back:?}"));
    }
    world.socket.close();
    Ok([heard, over, his])
}

/// [`showed`]: the edits the link leaves off either screen, and hers out of order.
fn unheard(at: (&str, &str, &Path)) -> Result<Counted, String> {
    let (mut unsent, mut unplaced, mut unordered, mut above) = (0, 0, 0, 0);
    for shared in [Shared::Marks, Shared::Lines] {
        for (wrote, late) in [(0, &mut unsent), (1, &mut unplaced)] {
            let [heard, over, his] = showed(at, shared, wrote)?;
            *late += u64::from(!heard.contains('2'));
            unordered += u64::from(!over.starts_with("0,1"));
            above += u64::from(wrote == 0 && !his.contains('3'));
        }
    }
    Ok(vec![
        (
            "offline edits of a field a peer only showed missing from her screen, linked to him",
            "reads",
            unsent,
            0,
        ),
        (
            "offline edits of a peer's missing from her screen, linked to him, of a field she only showed",
            "reads",
            unplaced,
            0,
        ),
        (
            "fields out of order on her screen once she wrote over a peer's edit, linked to him",
            "reads",
            unordered,
            0,
        ),
        (
            "offline edits of hers missing from a peer's screen, linked to her, once he wrote a field he only showed",
            "reads",
            above,
            0,
        ),
    ])
}

/// Alice's second device, approved before she makes the vault, adds "2" to `shared` away from the
/// deployment, linked to her first: what the first shows.
fn linked((pack, program, dir): (&str, &str, &Path), shared: Shared) -> Result<String, String> {
    std::fs::remove_dir_all(dir).ok();
    let (mut world, pay) = opened(pack, program, &dir.join("linked"))?;
    approved(&mut world, pack, dir, "alice", 3, 0)?;
    let made = vaults(&mut world, &pay, (1, 1), "linked")?;
    let vault = made.first().ok_or("no vault")?;
    let [memo, _] = memos(&mut world, [vault, vault])?;
    let listed = object(&[("vault", Value::String(vault.clone()))]);
    for (at, name) in ["vaults:memos", "vaults:named", "vaults:members"]
        .into_iter()
        .enumerate()
    {
        let watched = WATCH + u32::try_from(at).map_err(|error| error.to_string())?;
        watch(&mut world, 0, watched, name, &listed)?;
        watch(&mut world, 1, watched, name, &listed)?;
    }
    world.settle()?;
    for (at, text) in [(1, "0"), (0, "1")] {
        shared.append(&mut world, at, (&memo, text), false)?;
        world.settle()?;
    }
    for at in 0..2 {
        world.refuse(at, true)?;
    }
    shared.append(&mut world, 1, (&memo, "2"), false)?;
    world.settle()?;
    let query = format!("vaults:{}", shared.field());
    let own = read(&mut world, 1, &query, (vault, &memo))?;
    if own != "0,1,2" {
        return Err(format!("her second device does not show its own: {own}"));
    }
    let shown = read(&mut world, 0, &query, (vault, &memo))?;
    world.socket.close();
    Ok(shown)
}

/// The marks' cases of `core lost beneath`: how Alice writes, what becomes of Bob's record, and the
/// gates of [`Stood::missing`] and [`Stood::apart`].
const UNDER: [(Shared, Beneath, [&str; 2]); 9] = [
    (
        Shared::Marks,
        Beneath::Unwritten,
        [
            "marks refused or missing for standing on a peer's whose record left them as they stood",
            "reads other than the deployment's after a mark stood on one whose record left them as they stood",
        ],
    ),
    (
        Shared::Marks,
        Beneath::Unshown,
        [
            "marks refused or missing for standing on such a peer's no page returned the memo",
            "reads other than the deployment's after a mark stood on such a peer's no page returned the memo",
        ],
    ),
    (
        Shared::Marks,
        Beneath::Refused,
        [
            "marks refused or missing for standing on a peer's whose record was refused",
            "reads other than the deployment's after a mark stood on one whose record was refused",
        ],
    ),
    (
        Shared::Marks,
        Beneath::Away,
        [
            "marks refused or missing for standing on a peer's who never returns",
            "reads other than the deployment's after a mark stood on one of a peer who never returns",
        ],
    ),
    (
        Shared::Marks,
        Beneath::Emptied,
        [
            "marks refused or missing for standing on a peer's not logged, her store emptied before she returns",
            "reads other than the deployment's after such a mark, her store emptied before she returns",
        ],
    ),
    (
        Shared::Marks,
        Beneath::Later,
        [
            "marks refused or missing for standing on a peer's who returns later",
            "reads other than the deployment's after a mark stood on one of a peer who returns later",
        ],
    ),
    (
        Shared::Marks,
        Beneath::Joined,
        [
            "marks refused or missing for standing on a peer's who returns later, the application's beside it",
            "reads other than the deployment's after a mark stood on one of a peer who returns later, the application's beside it",
        ],
    ),
    (
        Shared::Marks,
        Beneath::Removed,
        [
            "marks refused or missing for standing on a peer's she removed",
            "reads other than the deployment's after a mark stood on one of a peer she removed",
        ],
    ),
    (
        Shared::Whole,
        Beneath::Later,
        [
            "marks handed whole refused or missing for holding a peer's who returns later",
            "reads other than the deployment's after marks handed whole held one of a peer who returns later",
        ],
    ),
];

/// [`withdrawn`] of the marks and the lines: what of hers left her screen, what of his did not.
fn away((pack, program, dir): (&str, &str, &Path)) -> Result<Counted, String> {
    let (mut missing, mut kept) = (0, 0);
    for shared in [Shared::Marks, Shared::Lines] {
        std::fs::remove_dir_all(dir).ok();
        let shown = withdrawn((pack, program, dir), shared)?;
        missing += u64::from(!shown.contains('3'));
        let stays = shown.contains('2');
        if shared == Shared::Lines && stays {
            return Err(format!(
                "bob's device did not say his line was refused: {shown}"
            ));
        }
        kept += u64::from(stays);
    }
    Ok(vec![
        (
            "writes of hers off her screen while she is away, the peer's edit they stood on refused",
            "reads",
            missing,
            0,
        ),
        (
            "refused edits of a peer's still on her screen while she is away, his device having said so",
            "reads",
            kept,
            0,
        ),
    ])
}

/// `core lost beneath`
fn stood(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut counted = Vec::new();
    let mut unlabelled = 0;
    let mut run = |shared, under| -> Result<Stood, String> {
        std::fs::remove_dir_all(dir).ok();
        let stood = beneath((pack, program, dir), shared, under)?;
        unlabelled += stood.unlabelled;
        Ok(stood)
    };
    for (shared, under, [missing, apart]) in UNDER {
        let stood = run(shared, under)?;
        counted.push((missing, "writes", stood.missing, 0));
        counted.push((apart, "reads", stood.apart, 0));
    }
    let mut lines = Stood::default();
    for under in [
        Beneath::Unwritten,
        Beneath::Refused,
        Beneath::Away,
        Beneath::Later,
        Beneath::Removed,
    ] {
        let stood = run(Shared::Lines, under)?;
        lines.missing += stood.missing;
        lines.apart += stood.apart;
    }
    counted.push((
        "lines refused or missing for standing on a peer's, whatever became of his record",
        "writes",
        lines.missing,
        0,
    ));
    counted.push((
        "reads other than the deployment's after a line stood on a peer's",
        "reads",
        lines.apart,
        0,
    ));
    counted.push((
        "labels of another memo missing behind a write that stood on a peer's",
        "writes",
        unlabelled,
        0,
    ));
    let ([alone, both], kept) = renumbered((pack, program, dir), false)?;
    counted.push((
        "lists handed under no declared argument, holding a peer's number not logged, that landed or doubled it",
        "writes",
        u64::from(alone != "0,1" || both != "0,1,2" || kept != 1),
        0,
    ));
    let ([alone, both], kept) = renumbered((pack, program, dir), true)?;
    counted.push((
        "declared lists holding a peer's number not logged refused, or his doubled or lost",
        "writes",
        u64::from(alone != "0,3" || !["0,2,3", "0,3,2"].contains(&both.as_str()) || kept != 0),
        0,
    ));
    let first = inside((pack, program, dir), true)?;
    let last = inside((pack, program, dir), false)?;
    counted.push((
        "writes inside a peer's mark that landed otherwise than its being logged says, or went unheard",
        "writes",
        u64::from(first != ("[0][1][2,3]".to_owned(), 0))
            + u64::from(last != ("[0][1][2]".to_owned(), 1)),
        0,
    ));
    counted.extend(away((pack, program, dir))?);
    counted.extend(unheard((pack, program, dir))?);
    std::fs::remove_dir_all(dir).ok();
    let moved = beneath((pack, program, dir), Shared::Marks, Beneath::Rotated)?;
    counted.push((
        "marks refused or missing for standing on a peer's not logged, her writer changed before she returns",
        "writes",
        moved.missing,
        0,
    ));
    counted.push((
        "reads other than the deployment's after such a mark, her writer changed before she returns",
        "reads",
        moved.apart,
        0,
    ));
    let line = linked((pack, program, dir), Shared::Lines)?;
    if line != "0,1,2" {
        return Err(format!(
            "her first device does not show her second's line: {line}"
        ));
    }
    counted.push((
        "marks of her second device her first, linked to it, does not show offline",
        "reads",
        u64::from(linked((pack, program, dir), Shared::Marks)? != "0,1,2"),
        0,
    ));
    Ok(counted)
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
    let dir = scratch(args.get(2), "lost");
    let cases: [Case; 10] = [
        ("core lost answer", answer),
        ("core lost forward", forward),
        ("core lost relaunched", relaunched),
        ("core lost renamed", renamed),
        ("core lost reforwarded", reforwarded),
        ("core lost reordered", reordered),
        ("core lost lowered", lowered),
        ("core lost beneath", stood),
        ("core lost tailed", tailed),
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
