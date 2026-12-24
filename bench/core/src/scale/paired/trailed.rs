//! `trailed <pack> <socket> [dir]`: a query closed while the chunks of a row it showed are still
//! read, over the bench application's deployment in process as `paired.rs` plays it. Alice's second
//! device watches a title both devices type into and types once: its page shows the row past the
//! chunks it holds, and its read of them is on the wire. Her first device types into the title, so
//! that read answers `renew` (docs/spec/fields/feeds.yaml, Renewed), and the query closes before a
//! page can hand the capability it asks under next. The row leaves its follow
//! (docs/spec/sync/driver.yaml, Follow), so no answer brings its chunks, and no wait may name one:
//! gated, the device reads idle, and a mutation the deployment runs for it, of another title it
//! holds none of, resolves (docs/spec/sync/hosted.yaml, Resolved; docs/spec/sync/status.yaml, Idle).
//!
//! The title keeps the text its page showed, which the head the device holds trails, so a write of
//! it stays the deployment's to run (docs/spec/fields/base.yaml, Trailed). Gated: the second device
//! types into it with the query closed, and both devices then read one text holding every edit once.
//!
//! Then a device edits a row no query of it reads ([`unread`]): an accepted write is sent whether or
//! not anything on screen reads its row, and a clean close and a reopening leave it queued
//! (docs/spec/principles.yaml, `NoLoss`).
//!
//! Last, a device creates a row and types into it out of reach ([`first`]), and another device types
//! into the row between the answer of its creation and the push of what was typed: gated, the
//! deployment holds that text.
//!
//! Not gated: an answered edit of the device's own on a row a watched page lists that stands
//! unfollowed holds `queued` until the page lands it (docs/spec/fields/sequencer.yaml, Lag). No
//! schedule here reaches it, for a push folds its own record.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::Value;

use super::{Driven, Peer, World, object, page_rows, paginated};
use crate::scale::device::request;
use crate::scale::scratch;

const LIST: u32 = 40;
/// The run of the title both devices type into, and of the one the second never held.
const RUNS: [&str; 2] = ["left", "other"];
const TITLE: &str = "one two three";
/// Every edit of the shared title, each typed at its start, in order.
const TYPED: [&str; 5] = ["held ", "lead ", "own ", "first ", "later "];

fn list(run: &str) -> Value {
    paginated(&[("run", Value::String(run.to_owned()))])
}

/// The one title of `run` as device `at` reads it: its id and its text.
fn title(world: &mut World, at: usize, run: &str) -> Result<(Value, String), String> {
    let page = (world.loaded(at, CallKind::Query, "titles:paged", &list(run))?)
        .ok_or_else(|| format!("device {at}'s {run} never loads"))?;
    let rows = page_rows(page).ok_or("titles:paged answered no page")?;
    let row = rows
        .first()
        .ok_or_else(|| format!("{run} lists no title"))?;
    let text = row.get("title").and_then(Value::as_str);
    row.get("_id")
        .cloned()
        .zip(text.map(str::to_owned))
        .ok_or_else(|| format!("{run}'s title reads {row:?}"))
}

/// `text` typed at the start of title `id`.
fn typed(id: &Value, text: &str) -> Value {
    object(&[
        ("id", id.clone()),
        ("pos", Value::Float64(0.0)),
        ("remove", Value::Float64(0.0)),
        ("text", Value::String(text.to_owned())),
    ])
}

/// Device `at`'s call of `titles:edit`, its frames unanswered.
fn types(world: &mut World, at: usize, args: &Value) -> Result<(), String> {
    let driven = &mut world.peer_mut(at)?.driven;
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "titles:edit", args),
    }])
}

/// Whether `effect` sends a mutation.
fn pushes(effect: &CoreEffect) -> bool {
    matches!(effect, CoreEffect::Send { message, .. } if message.starts_with(r#"{"type":"Mutation""#))
}

/// What the second device did once its query closed.
struct Measured {
    /// Whether it still read `queued` with nothing left to answer.
    queued: bool,
    /// Whether the mutation of the other title resolved.
    resolved: bool,
    /// Whether its edit of the title whose query it closed did.
    merged: bool,
    /// The shared title as each device reads it.
    texts: [String; 2],
}

/// Whether `text` holds the title and every edit typed into it once: the two devices' edits at one
/// place land in either order.
fn whole(text: &str) -> bool {
    let typed: usize = TYPED.iter().map(|edit| edit.len()).sum();
    text.ends_with(TITLE)
        && text.len() == typed + TITLE.len()
        && TYPED.iter().all(|edit| text.matches(edit).count() == 1)
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Measured, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut second = Peer::new("alice", 2, Driven::apart(pack, &dir.join("second"))?);
    second.boot()?;
    world.peers.push(second);
    world.settle()?;
    let mut ids = Vec::new();
    for run in RUNS {
        let seed = [
            ("run", Value::String(run.to_owned())),
            ("n", Value::Float64(0.0)),
            ("title", Value::String(TITLE.to_owned())),
        ];
        world.call(0, CallKind::Mutation, "titles:seed", &object(&seed))?;
        world.settle()?;
        ids.push(title(&mut world, 0, run)?.0);
    }
    let [shared, other] = ids.as_slice() else {
        return Err("two titles".to_owned());
    };
    let peer = world.peer_mut(1)?;
    let provider = peer.provider;
    peer.driven.drive(vec![CoreInput::Watch {
        watch: LIST,
        provider,
        request: request(CallKind::Query, "titles:paged", &list(RUNS[0])),
        hosted: true,
    }])?;
    world.settle()?;
    let [held, lead, own, first, later] = TYPED;
    world.call(1, CallKind::Mutation, "titles:edit", &typed(shared, held))?;
    world.settle()?;
    // The first device's edit lands before the second's push is answered, so that push's page
    // shows the row past the chunks the second holds: a page landing a lone own record reads no
    // chunk (docs/spec/fields/log.yaml, Issued).
    types(&mut world, 1, &typed(shared, own))?;
    types(&mut world, 0, &typed(shared, lead))?;
    world.socket.seat(1);
    let peer = world.peers.first_mut().ok_or("no first device")?;
    world.socket.answer(&mut peer.driven)?;
    // Its push answered and its page landed, the read of the row's chunks unanswered.
    world.socket.seat(2);
    let peer = world.peers.get_mut(1).ok_or("no second device")?;
    while peer.driven.wire.iter().any(pushes) {
        world.socket.step(&mut peer.driven)?;
    }
    if peer.driven.wire.is_empty() {
        return Err("the second device reads no chunks once its page landed".to_owned());
    }
    types(&mut world, 0, &typed(shared, first))?;
    world.socket.seat(1);
    let peer = world.peers.first_mut().ok_or("no first device")?;
    world.socket.answer(&mut peer.driven)?;
    // The query closed, then every frame answered in the order it was sent.
    world.socket.seat(2);
    let peer = world.peers.get_mut(1).ok_or("no second device")?;
    peer.driven
        .drive(vec![CoreInput::Unwatch { watch: LIST }])?;
    while world.socket.step(&mut peer.driven)? {}
    world.settle()?;
    let status = world.peer(1)?.status.as_ref();
    let queued = status.ok_or("the second device emitted no status")?.queued;
    let resolved = world
        .loaded(1, CallKind::Mutation, "titles:edit", &typed(other, own))?
        .is_some();
    let merged = world
        .loaded(1, CallKind::Mutation, "titles:edit", &typed(shared, later))?
        .is_some();
    world.settle()?;
    let texts =
        [0, 1].map(|at| title(&mut world, at, RUNS[0]).map_or_else(|error| error, |read| read.1));
    world.socket.close();
    Ok(Measured {
        queued,
        resolved,
        merged,
        texts,
    })
}

/// Edits of a row no query of the device reads, as each step left them.
struct Unread {
    /// Those the deployment lacks with the device open and online, nothing left to answer.
    unsent: u64,
    /// Rows created after them that the deployment lacks meanwhile.
    behind: u64,
    /// Those it lacks once the device closed clean and reopened online.
    lost: u64,
    /// The codes of the `rejected` revisions the device then keeps of the row.
    rejected: Vec<String>,
}

/// Alice creates a row, and each time her device reopens online she edits its text with no query
/// reading the row: the first edit follows the create the store still holds, the second an edit
/// the deployment answered. She creates another row, and the device closes clean and reopens once
/// more. With `listed`, a query read the row once between two edits and closed.
fn unread(pack: &str, program: &str, dir: &Path, listed: bool) -> Result<Unread, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let text = |text: &str| Value::String(text.to_owned());
    let born = |run: &str| {
        object(&[
            ("run", text(run)),
            ("how", text("alone")),
            ("field", text("text")),
            ("last", text("born")),
        ])
    };
    let id = world.call(0, CallKind::Mutation, "borns:insert", &born("unread"))?;
    world.settle()?;
    let lacks = |world: &mut World, run: &str, edit: &str| {
        let rows = world.socket.rows("borns")?;
        let lands = |row: &serde_json::Value| row["run"] == run && row["text"] == edit;
        Ok::<_, String>(u64::from(!rows.iter().any(lands)))
    };
    let mut unsent = 0;
    let edits: &[&str] = if listed {
        &["first", "read", "second"]
    } else {
        &["first", "second"]
    };
    for &edit in edits {
        world.restart_between(0, true, &|_| Ok(()))?;
        let args = object(&[("id", id.clone()), ("value", text(edit))]);
        world.call(0, CallKind::Mutation, "borns:typed", &args)?;
        world.settle()?;
        unsent += lacks(&mut world, "unread", edit)?;
        if listed && edit == "first" {
            let named = object(&[("id", id.clone())]);
            world.call(0, CallKind::Query, "borns:row", &named)?;
            world.settle()?;
        }
    }
    world.call(0, CallKind::Mutation, "borns:insert", &born("after"))?;
    world.settle()?;
    let behind = lacks(&mut world, "after", "born")?;
    world.restart_between(0, true, &|_| Ok(()))?;
    let lost = lacks(&mut world, "unread", "second")?;
    let history = world.call(0, CallKind::Query, "borns:history", &object(&[("id", id)]))?;
    world.socket.close();
    let page = history.get("page").and_then(Value::as_array);
    Ok(Unread {
        unsent,
        behind,
        lost,
        rejected: (page.into_iter().flatten())
            .filter_map(super::oracle::rejected)
            .collect(),
    })
}

/// Alice's first device creates a row offline and types into it. It returns, and once the
/// deployment holds the row her second device types into it before the first sends another frame:
/// the edits typed first that the deployment then lacks.
fn first(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    const MINE: &str = "mine ";
    const THEIRS: &str = "one two three theirs";
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut second = Peer::new("alice", 2, Driven::apart(pack, &dir.join("second"))?);
    second.boot()?;
    world.peers.push(second);
    world.settle()?;
    world.network(0, false)?;
    let text = |text: &str| Value::String(text.to_owned());
    let born = object(&[
        ("run", text("first")),
        ("how", text("alone")),
        ("field", text("text")),
        ("last", text(TITLE)),
    ]);
    let id = world.call(0, CallKind::Mutation, "borns:insert", &born)?;
    let typed = |value: &str| object(&[("id", id.clone()), ("value", text(value))]);
    let mine = typed(&format!("{MINE}{TITLE}"));
    world.call(0, CallKind::Mutation, "borns:typed", &mine)?;
    let peer = world.peer_mut(0)?;
    peer.online = true;
    peer.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    world.socket.seat(1);
    while world.socket.rows("borns")?.is_empty() {
        let peer = world.peers.first_mut().ok_or("no first device")?;
        if !world.socket.step(&mut peer.driven)? {
            return Err("the first device never sends the row it created".to_owned());
        }
    }
    // The first device takes no turn while the second types.
    let held = world.peers.remove(0);
    let theirs = typed(THEIRS);
    world.call(
        0,
        CallKind::Query,
        "borns:row",
        &object(&[("id", id.clone())]),
    )?;
    world.call(0, CallKind::Mutation, "borns:typed", &theirs)?;
    let rows = world.socket.rows("borns")?;
    if !rows.iter().any(|row| row["text"] == THEIRS) {
        return Err("the second device's text never landed before the first's turn".to_owned());
    }
    world.peers.insert(0, held);
    world.settle()?;
    let rows = world.socket.rows("borns")?;
    let [row] = rows.as_slice() else {
        return Err(format!("one row, not {}", rows.len()));
    };
    let kept = row["text"].as_str().ok_or("the row holds no text")?;
    world.socket.close();
    Ok(u64::from(!kept.contains(MINE)))
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale trailed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "trailed");
    let measured = std::fs::create_dir_all(&*dir)
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            measured(pack, program, &dir).and_then(|closed| {
                let unread = |listed| unread(pack, program, &dir.join("unread"), listed);
                let first = first(pack, program, &dir.join("first"))?;
                Ok((closed, unread(false)?, unread(true)?, first))
            })
        });
    let (
        Measured {
            queued,
            resolved,
            merged,
            texts,
        },
        unread,
        listed,
        first,
    ) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("trailed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "trailed {}",
        serde_json::json!({ "queued": queued, "resolved": resolved, "merged": merged, "texts": texts })
    );
    println!(
        "unread {}",
        serde_json::json!({ "unsent": unread.unsent, "behind": unread.behind, "lost": unread.lost, "rejected": unread.rejected })
    );
    println!(
        "listed {}",
        serde_json::json!({ "unsent": listed.unsent, "behind": listed.behind, "lost": listed.lost, "rejected": listed.rejected })
    );
    let passes = [
        (
            "edits of a row no query reads that an open, online device never sends",
            unread.unsent,
        ),
        (
            "writes a device never sends once it edits a row only a closed query lists, or refuses itself",
            listed.unsent + listed.behind + listed.lost + listed.rejected.len() as u64,
        ),
        (
            "rows created after an edit of a row no query reads that an open, online device never sends",
            unread.behind,
        ),
        (
            "edits of a row no query reads that the deployment lacks once the device reopened",
            unread.lost,
        ),
        (
            "rejected revisions no run decided of a row no query reads, once the device reopened",
            unread.rejected.len() as u64,
        ),
        (
            "edits typed into a row before its creation was answered that the deployment lacks once another device types into it first",
            first,
        ),
        (
            "devices that never read idle once a query closed with a row's chunks unread",
            u64::from(queued),
        ),
        (
            "mutations of another row that never resolve once a query closed with a row's chunks unread",
            u64::from(!resolved),
        ),
        (
            "edits of the row whose query closed with its chunks unread that never resolve",
            u64::from(!merged),
        ),
        (
            "devices whose text of the row never loads, lacks or repeats an edit, or differs from the other's",
            texts
                .iter()
                .filter(|text| !whole(text) || **text != texts[0])
                .count() as u64,
        ),
    ]
    .map(|(gate, missed)| bench_trace::exact("", gate, "count", missed, 0));
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
