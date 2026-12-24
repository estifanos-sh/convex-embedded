//! `cleared <pack> <socket> [dir]`: an edit made offline of a text cleared while its device was
//! away, over the bench application's deployment in process as `paired.rs` plays it. Bob's device
//! types one letter into the middle of a note's text offline, a rich text's bold with the letters
//! beside it. Alice clears the text and types "cd", at once or after she types past the bound where
//! he typed, so a fold re-keys his chunk, and clears and types the text [`ROUNDS`] times, until the
//! deployment deletes the maps that place an edit of the first
//! (docs/spec/fields/merge.yaml, Floor). Bob comes back, and the text holds his letter and hers
//! and nothing cleared (docs/spec/principles.yaml, `NoLoss`). He wrote on the chunks an edit of his
//! landed before, so a push after the maps went is refused `embeddedRekey` and keyed again, or on
//! the seed of the row's value (docs/spec/fields/log.yaml, Rekeyed, Sown).

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::parked::{drive, text};
use super::{Driven, Peer, World, object, page_rows, paginated};
use crate::scale::scratch;

const RUN: &str = "cleared";
/// The text's length, past the bound a chunk splits at.
const LENGTH: usize = 20_000;
/// The times Alice clears the text and types another before she clears it last.
const ROUNDS: usize = 12;

#[derive(Clone, Copy, PartialEq)]
enum Of {
    Plain,
    Rich,
}

/// What Bob's edit is written on.
#[derive(Clone, Copy, PartialEq)]
enum On {
    Chunks,
    Seed,
}

impl Of {
    /// The call writing the note's text whole, `bold` its one mark's range.
    fn write(self, id: &Value, to: &str, bold: Option<(u32, u32)>) -> (&'static str, Value) {
        let of = |field, value| object(&[("id", id.clone()), (field, value)]);
        match self {
            Self::Plain => ("notes:retitle", of("title", text(to))),
            Self::Rich => {
                let marks = bold.map(|(from, to)| {
                    object(&[
                        ("from", Value::Float64(from.into())),
                        ("to", Value::Float64(to.into())),
                        ("key", text("bold")),
                        ("value", Value::Boolean(true)),
                    ])
                });
                let marks = Value::Array(marks.into_iter().collect());
                let body = object(&[("text", text(to)), ("marks", marks)]);
                ("notes:write", of("body", body))
            }
        }
    }

    /// The text a row of `notes` holds, each bold stretch of it in brackets.
    fn shown(self, note: &Value) -> Option<String> {
        match self {
            Self::Plain => note.get("plain")?.as_str().map(str::to_owned),
            Self::Rich => {
                let body = note.get("body")?;
                let Value::Array(marks) = body.get("marks")? else {
                    return None;
                };
                let mut shown = body.get("text")?.as_str()?.to_owned();
                for mark in marks.iter().rev() {
                    for (name, bracket) in [("to", ']'), ("from", '[')] {
                        let Value::Float64(at) = mark.get(name)? else {
                            return None;
                        };
                        shown.insert(format!("{at:.0}").parse().ok()?, bracket);
                    }
                }
                Some(shown)
            }
        }
    }

    /// Whether `shown` holds Bob's letter, bold where he bolded it, and Alice's two, alone.
    fn kept(self, shown: &str) -> bool {
        let his = match self {
            Self::Plain => "b",
            Self::Rich => "[b]",
        };
        ["cd", "c", "", "d"].iter().any(|before| {
            shown.strip_prefix(before).is_some_and(|rest| {
                rest.strip_prefix(his)
                    .is_some_and(|after| format!("{before}{after}") == "cd")
            })
        })
    }
}

/// The one note device `at` lists.
fn listed(world: &mut World, at: usize) -> Result<Value, String> {
    let list = paginated(&[("run", text(RUN))]);
    let page = (world.loaded(at, CallKind::Query, "notes:rows", &list)?)
        .ok_or_else(|| format!("device {at}'s notes never load"))?;
    let rows = page_rows(page).ok_or("notes:rows answered no page")?;
    (rows.into_iter().next()).ok_or_else(|| format!("device {at} lists no note"))
}

/// What the two devices show in the end, and Bob's pushes the deployment refused `embeddedRekey`.
fn measured(
    pack: &str,
    program: &str,
    dir: &Path,
    (of, on, rounds): (Of, On, usize),
) -> Result<([String; 2], usize), String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let id = world.call(0, CallKind::Mutation, "notes:create", &object(&[]))?;
    let named = object(&[("id", id.clone()), ("run", text(RUN))]);
    world.call(0, CallKind::Mutation, "notes:rerun", &named)?;
    listed(&mut world, 0)?;
    let writes = |world: &mut World, at: usize, id: &Value, to: &str| {
        let (name, args) = of.write(id, to, None);
        world.call(at, CallKind::Mutation, name, &args)?;
        world.settle()
    };
    let first = "a".repeat(LENGTH);
    writes(&mut world, 0, &id, &first)?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let his = listed(&mut world, 1)?;
    let his = his.get("_id").cloned().ok_or("bob's note reads no id")?;
    let half = "a".repeat(LENGTH / 2);
    let mut typed = format!("{half}b{half}");
    if on == On::Chunks {
        writes(&mut world, 1, &his, &format!("{first}z"))?;
        typed.push('z');
    }
    world.network(1, false)?;
    let (name, args) = of.write(&his, &typed, Some((9_998, 10_003)));
    drive(&mut world, CallKind::Mutation, name, &args)?;
    world.settle()?;
    if rounds > 0 {
        for grown in 1..=3 {
            let more = "g".repeat(LENGTH / 2 * grown);
            writes(&mut world, 0, &id, &format!("{half}{more}{half}"))?;
        }
    }
    for round in 0..rounds {
        writes(&mut world, 0, &id, "")?;
        writes(
            &mut world,
            0,
            &id,
            &"qwertyuiop".repeat(LENGTH / 10 + round),
        )?;
    }
    for to in ["", "c", "cd"] {
        writes(&mut world, 0, &id, to)?;
    }
    world.socket.heard = Some(Vec::new());
    world.network(1, true)?;
    world.settle()?;
    let heard = world.socket.heard.take().unwrap_or_default();
    let rekeyed = heard
        .iter()
        .filter(|frame| frame.contains("MutationResponse") && frame.contains("embeddedRekey"))
        .count();
    let mut shown = [String::new(), String::new()];
    for (at, shown) in shown.iter_mut().enumerate() {
        *shown = of
            .shown(&listed(&mut world, at)?)
            .ok_or("a note reads no text")?;
    }
    world.socket.close();
    Ok((shown, rekeyed))
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale cleared <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "cleared");
    let mut passes = true;
    for (of, on, rounds) in [
        (Of::Plain, On::Chunks, 0),
        (Of::Plain, On::Chunks, ROUNDS),
        (Of::Plain, On::Seed, 0),
        (Of::Plain, On::Seed, ROUNDS),
        (Of::Rich, On::Chunks, 0),
        (Of::Rich, On::Chunks, ROUNDS),
        (Of::Rich, On::Seed, 0),
        (Of::Rich, On::Seed, ROUNDS),
    ] {
        let name = format!(
            "a {} text cleared {}, edited offline on its {}",
            if of == Of::Plain { "plain" } else { "rich" },
            if rounds == 0 {
                "once"
            } else {
                "until its maps go"
            },
            if on == On::Chunks { "chunks" } else { "seed" },
        );
        let at = dir.join(name.replace([' ', ','], "-"));
        let (shown, rekeyed) = match measured(pack, program, &at, (of, on, rounds)) {
            Ok(measured) => measured,
            Err(error) => {
                eprintln!("cleared: {name}: {error}");
                return ExitCode::FAILURE;
            }
        };
        for shown in &shown {
            let start: String = shown.chars().take(12).collect();
            println!(
                "cleared {name}: {} long '{start}', {rekeyed} pushes keyed again",
                shown.len()
            );
        }
        passes &= bench_trace::exact(
            "",
            &format!("devices that show {name}, other than as the letters typed since"),
            "devices",
            shown.iter().filter(|shown| !of.kept(shown)).count() as u64,
            0,
        );
        passes &= bench_trace::exact(
            "",
            &format!("pushes of {name}, refused for keys whose maps went"),
            "pushes",
            rekeyed as u64,
            u64::from(on == On::Chunks && rounds > 0),
        );
    }
    if passes {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
