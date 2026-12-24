//! `based <pack> <socket> [dir]`: a device edits a collaborative text offline, twice, and another
//! device types into it before the first returns, over the bench application's deployment in
//! process as `paired.rs` plays it. Each [`Case`] is what stands between the edits and their push.
//!
//! Gated in each: the other device's text stands, for the handler took a collaborative argument
//! (docs/spec/fields/merge.yaml, Turn); each of the device's edits stands in the text once or is
//! refused `EMBEDDED_REJECTED` and kept as a `rejected` revision (docs/spec/principles.yaml,
//! `NoLoss`), and none is refused where a query still lists the row, whose page hands the device the
//! key to merge under (docs/spec/fields/log.yaml, Unshown); and what the device wrote after them
//! lands, the row's other fields and another row.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::Value;

use super::{Driven, Peer, World, object, page_rows, paginated};
use crate::scale::device::request;
use crate::scale::scratch;

const LIST: u32 = 40;
/// The run the device lists, the one the other device moves the row to, and the one the device
/// moves it to last.
const RUNS: [&str; 3] = ["listed", "away", "later"];
/// What the device types offline: the first in place of the text's second word, and the second,
/// made over it, at the start. No letter of either is one of the word's, whose characters a diff
/// would keep (docs/spec/fields/kinds.yaml, Diff).
const MINE: [&str; 2] = ["<a>", "<b>"];
/// What the other device types in place of the text's first word.
const THEIRS: &str = "(c)";
/// The words of the text both devices are shown.
const WORDS: usize = 30;
/// What it writes after them into the row's rich text, and the run of the row it creates last.
const AFTER: &str = "after";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    /// The other device types once and moves the row out of every query of the device.
    Moved,
    /// It types once and the row stays in the device's open query.
    Listed,
    /// The device created the row offline, and no query of it reads the row.
    Created,
    /// As `Moved`, the device's store emptied before it returns.
    Emptied,
    /// As `Listed`, the device's store emptied before it returns.
    Refilled,
}

impl Case {
    const ALL: [Self; 5] = [
        Self::Moved,
        Self::Listed,
        Self::Created,
        Self::Emptied,
        Self::Refilled,
    ];

    const fn moves(self) -> bool {
        matches!(self, Self::Moved | Self::Emptied)
    }

    /// What stands between the edits and their push, as a gate says it.
    const fn told(self) -> &'static str {
        match self {
            Self::Moved => "a row another device typed into and moved out of every query",
            Self::Listed => "a row another device typed into that a query still lists",
            Self::Created => "a row the device created offline and another device typed into first",
            Self::Emptied => {
                "a row another device typed into and moved out of every query, the store emptied since"
            }
            Self::Refilled => {
                "a row another device typed into that a query still lists, the store emptied since"
            }
        }
    }
}

/// What one case left once nothing was left to answer.
struct Outcome {
    /// The device's edits neither in the deployment's text once nor refused `EMBEDDED_REJECTED` and
    /// kept.
    lost: u64,
    /// Those refused.
    refused: u64,
    /// The other device's edit where it does not hold it, the word that deleted among it.
    theirs: u64,
    /// The words neither device deleted that it does not hold once.
    struck: u64,
    /// The writes the device made after its edits that the deployment lacks.
    behind: u64,
    /// Whether the device still reads `queued`.
    queued: bool,
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

/// The word at `at` of the text.
fn word(at: usize) -> String {
    format!("w{at:02} ")
}

fn list() -> Value {
    paginated(&[("run", text(RUNS[0]))])
}

fn retitle(id: &Value, title: &str) -> Value {
    object(&[("id", id.clone()), ("title", text(title))])
}

/// The one note device `at` lists: its id and its plain text.
fn note(world: &mut World, at: usize) -> Result<(Value, String), String> {
    let page = (world.loaded(at, CallKind::Query, "notes:rows", &list())?)
        .ok_or_else(|| format!("device {at}'s notes never load"))?;
    let rows = page_rows(page).ok_or("notes:rows answered no page")?;
    let row = rows.first().ok_or("no note is listed")?;
    row.get("_id")
        .cloned()
        .zip(row.get("plain").and_then(Value::as_str).map(str::to_owned))
        .ok_or_else(|| format!("the note reads {row:?}"))
}

/// The other device types into the note and, with `moves`, moves it away: the first device takes no
/// turn meanwhile.
fn typed(world: &mut World, moves: bool) -> Result<(), String> {
    let held = world.peers.remove(0);
    let (id, stands) = note(world, 0)?;
    if MINE.iter().any(|edit| stands.contains(edit)) {
        return Err(format!("the first device's edits landed first: {stands}"));
    }
    let made = retitle(&id, &format!("{THEIRS}{}", stands.replace(&word(0), "")));
    world.call(0, CallKind::Mutation, "notes:retitle", &made)?;
    world.settle()?;
    if moves {
        let away = object(&[("id", id), ("run", text(RUNS[1]))]);
        world.call(0, CallKind::Mutation, "notes:move", &away)?;
        world.settle()?;
    }
    world.peers.insert(0, held);
    Ok(())
}

/// What `case` left of note `id`.
fn left(world: &mut World, id: &Value, case: Case) -> Result<Outcome, String> {
    let rows = world.socket.rows("notes")?;
    let row = rows
        .iter()
        .find(|row| row["run"] != AFTER)
        .ok_or("the note is gone")?;
    let held = row["plain"].as_str().unwrap_or_default().to_owned();
    let behind = [
        row["body"]["text"] == AFTER,
        !case.moves() || row["run"] == RUNS[2],
        rows.iter().any(|row| row["run"] == AFTER),
    ];
    let of = |plain: bool| {
        let mut args = vec![("id", id.clone())];
        if plain {
            args.push(("plain", Value::Boolean(true)));
        }
        object(&args)
    };
    let revised = world.call(0, CallKind::Query, "notes:revised", &of(false))?;
    let archive = world.call(0, CallKind::Query, "notes:archive", &of(true))?;
    let queued = world.peer(0)?.status.as_ref().is_some_and(|s| s.queued);
    let kept: Vec<&str> = (archive.as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    let refused = (revised.as_array().into_iter().flatten())
        .filter(|revision| revision.get("origin").and_then(Value::as_str) == Some("rejected"))
        .filter(|revision| {
            revision.get("code").and_then(Value::as_str) == Some("EMBEDDED_REJECTED")
        })
        .count();
    let once = |edit: &str| held.matches(edit).count() == 1;
    let shown = if case == Case::Created { 0 } else { WORDS };
    // An edit made over the other keeps its text in its own revision too.
    let lost = MINE.iter().enumerate().filter(|(at, edit)| {
        let kept = refused == kept.len()
            && kept.iter().filter(|text| text.contains(**edit)).count() == MINE.len() - at;
        once(edit) == kept
    });
    Ok(Outcome {
        lost: lost.count() as u64,
        refused: refused as u64,
        theirs: u64::from(!once(THEIRS)) + held.matches(&word(0)).count() as u64,
        struck: (2..shown).filter(|at| !once(&word(*at))).count() as u64,
        behind: behind.iter().filter(|landed| !**landed).count() as u64,
        queued,
    })
}

fn played(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Outcome, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut second = Peer::new("alice", 2, Driven::apart(pack, &dir.join("second"))?);
    second.boot()?;
    world.peers.push(second);
    world.settle()?;
    let born = |run: &str| {
        object(&[
            ("run", text(run)),
            ("text", text("")),
            ("items", Value::Float64(0.0)),
        ])
    };
    if case == Case::Created {
        world.network(0, false)?;
    }
    let id = world.call(0, CallKind::Mutation, "notes:born", &born(RUNS[0]))?;
    world.settle()?;
    let mut stands = String::new();
    if case != Case::Created {
        stands = (0..WORDS).map(word).collect();
        let set = object(&[("id", id.clone()), ("plain", text(&stands))]);
        world.call(1, CallKind::Query, "notes:rows", &list())?;
        world.call(1, CallKind::Mutation, "notes:set", &set)?;
        world.settle()?;
        let peer = world.peer_mut(0)?;
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Watch {
            watch: LIST,
            provider,
            request: request(CallKind::Query, "notes:rows", &list()),
            hosted: true,
        }])?;
        world.settle()?;
        world.network(0, false)?;
    }
    let [over, start] = MINE;
    let first = if case == Case::Created {
        over.to_owned()
    } else {
        stands.replace(&word(1), over)
    };
    let second = format!("{start}{first}");
    for made in [first, second] {
        world.call(0, CallKind::Mutation, "notes:retitle", &retitle(&id, &made))?;
    }
    let body = object(&[("text", text(AFTER)), ("marks", Value::Array(Vec::new()))]);
    let write = object(&[("id", id.clone()), ("body", body)]);
    world.call(0, CallKind::Mutation, "notes:write", &write)?;
    if case.moves() {
        let later = object(&[("id", id.clone()), ("run", text(RUNS[2]))]);
        world.call(0, CallKind::Mutation, "notes:rerun", &later)?;
    }
    world.call(0, CallKind::Mutation, "notes:born", &born(AFTER))?;
    if case == Case::Created {
        let peer = world.peer_mut(0)?;
        peer.online = true;
        peer.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        world.socket.seat(1);
        while world.socket.rows("notes")?.is_empty() {
            let peer = world.peers.first_mut().ok_or("no first device")?;
            if !world.socket.step(&mut peer.driven)? {
                return Err("the device never sends the row it created".to_owned());
            }
        }
    }
    typed(&mut world, case.moves())?;
    if matches!(case, Case::Emptied | Case::Refilled) {
        let peer = world.peer_mut(0)?;
        peer.driven.corrupted();
        peer.driven.drive(Vec::new())?;
    }
    world.network(0, true)?;
    world.settle()?;
    let outcome = left(&mut world, &id, case);
    world.socket.close();
    outcome
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale based <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "based");
    let mut passed = true;
    for (at, case) in Case::ALL.into_iter().enumerate() {
        let at = dir.join(at.to_string());
        let played = std::fs::create_dir_all(&at)
            .map_err(|error| format!("{}: {error}", at.display()))
            .and_then(|()| played(pack, program, &at, case));
        let outcome = match played {
            Ok(outcome) => outcome,
            Err(error) => {
                eprintln!("based, {}: {error}", case.told());
                passed = false;
                continue;
            }
        };
        let listed = case == Case::Listed;
        let refused = if listed { outcome.refused } else { 0 };
        for (gate, missed) in [
            ("another device's edits undone", outcome.theirs),
            ("words neither device deleted that are gone", outcome.struck),
            (
                "offline edits neither held once nor refused and kept",
                outcome.lost,
            ),
            (
                "offline edits refused though a page hands their key",
                refused,
            ),
            ("later writes that never land", outcome.behind),
            ("devices left queued", u64::from(outcome.queued)),
        ] {
            let gate = format!("{gate}, of {}", case.told());
            passed &= bench_trace::exact("", &gate, "count", missed, 0);
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
