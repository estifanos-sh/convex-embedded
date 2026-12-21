//! `dormant <pack> <socket> [dir]`: a reopened query's answers while a row it reads is held only by
//! a dormant page, over the bench application's deployment in process as `paired.rs` plays it.
//! Alice holds row 1 of a run on two watches, a list of the run and a view of the row; she
//! relaunches and opens the list alone, so the view's page is dormant, and the deployment deletes
//! the row, which the list's answer drops and the dormant page keeps (docs/spec/sync/pages.yaml,
//! Held). Offline she edits row 2, and relaunches online: until the list's first answer of the
//! session lands, its run reads the deleted row, so no answer of it may list the row
//! (docs/spec/queries/watches.yaml, Upgraded); the view's page, opened in the same turn, is awake
//! only once its own answer lands (docs/spec/sync/pages.yaml, `CatchUp`). A list that returns a
//! paginated query's page array is an ordinary answer, served whole once it lands
//! (docs/spec/queries/pagination.yaml, Unnamed).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::{Driven, Peer, World, object, request};

const LIST: u32 = 31;
const VIEW: u32 = 32;

/// What the list answered from the relaunch online on.
struct Listed {
    /// Answers of the list that showed the deleted row.
    stale: u64,
    /// The list's last answer once the world was quiet: the `n` and body of each row.
    last: Option<Vec<(f64, String)>>,
}

fn rows(answer: &CoreAnswer) -> Option<Vec<(f64, String)>> {
    let CoreAnswer::Returned { value } = answer else {
        return None;
    };
    let Ok(Value::Array(rows)) = Value::decode(value) else {
        return None;
    };
    Some(
        rows.iter()
            .filter_map(|row| {
                let Value::Float64(n) = row.get("n")? else {
                    return None;
                };
                let body = row.get("body")?.as_str()?.to_owned();
                Some((*n, body))
            })
            .collect(),
    )
}

fn watched(world: &mut World, inputs: Vec<(u32, &str, Value)>) -> Result<(), String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    peer.driven.drive(
        inputs
            .into_iter()
            .map(|(watch, name, args)| CoreInput::Watch {
                watch,
                provider,
                request: request(CallKind::Query, name, &args),
                hosted: true,
            })
            .collect(),
    )
}

/// The deployment moves row `from` of the run to `to`.
fn shifted(world: &mut World, from: u32, to: u32) -> Result<(), String> {
    world.socket.write(
        "reads:shift",
        &serde_json::json!({ "run": "dormant", "from": from, "to": to }),
    )?;
    world.settle()
}

fn relaunched(world: &mut World, online: bool) -> Result<(), String> {
    world.relaunched(0, online, &mut |mut driven| {
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })
}

fn measured(
    pack: &str,
    program: &str,
    dir: &Path,
    list: &str,
    roused: bool,
) -> Result<Listed, String> {
    let mut world = World::open(program)?;
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    let run = || Value::String("dormant".to_owned());
    let stale = world.socket.write(
        "reads:insert",
        &serde_json::json!({ "run": "dormant", "n": 1, "body": "x" }),
    )?;
    world.socket.write(
        "reads:insert",
        &serde_json::json!({ "run": "dormant", "n": 2, "body": "y" }),
    )?;
    let stale = stale
        .as_str()
        .ok_or("the insert returned no id")?
        .to_owned();
    let listing = || (LIST, list, object(&[("run", run())]));
    let viewing = || {
        (
            VIEW,
            "reads:row",
            object(&[("id", Value::String(stale.clone()))]),
        )
    };
    watched(&mut world, vec![listing(), viewing()])?;
    world.settle()?;
    relaunched(&mut world, true)?;
    watched(&mut world, vec![listing()])?;
    world.settle()?;
    shifted(&mut world, 1, 50)?;
    world.network(0, false)?;
    world.loaded(
        0,
        CallKind::Mutation,
        "reads:bump",
        &object(&[
            ("run", run()),
            ("n", Value::Float64(2.0)),
            ("body", Value::String("edited".to_owned())),
        ]),
    )?;
    relaunched(&mut world, true)?;
    let from = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .map_or(0, Vec::len);
    let mut opened = vec![listing()];
    if roused {
        opened.insert(0, viewing());
    }
    watched(&mut world, opened)?;
    world.settle()?;
    world.socket.close();
    let answers: Vec<Vec<(f64, String)>> = world
        .peers
        .first()
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flat_map(|published| published.iter().skip(from))
        .filter(|publication| publication.subscribers.contains(&LIST))
        .filter_map(|publication| publication.answer.as_ref().and_then(rows))
        .collect();
    Ok(Listed {
        stale: answers
            .iter()
            .filter(|rows| rows.iter().any(|(_, body)| body == "x"))
            .count() as u64,
        last: answers.last().cloned(),
    })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale dormant <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("dormant"),
        PathBuf::from,
    );
    let mut passes = Vec::new();
    for (name, list, roused) in [
        ("dormant", "reads:under", false),
        ("roused", "reads:under", true),
        ("paged", "reads:paged", false),
    ] {
        let at = dir.join(name);
        let measured = measured(pack, program, &at, list, roused);
        std::fs::remove_dir_all(&at).ok();
        let listed = match measured {
            Ok(listed) => listed,
            Err(error) => {
                eprintln!("dormant {name}: {error}");
                return ExitCode::FAILURE;
            }
        };
        println!(
            "dormant {}",
            serde_json::json!({ "row": name, "stale": listed.stale, "last": listed.last })
        );
        let whole = listed.last.as_deref() == Some(&[(2.0, "edited".to_owned())][..]);
        for (gated, count, bound) in [
            (
                "answers listing a row only a dormant page holds",
                listed.stale,
                0,
            ),
            (
                "lists whose last answer is not the deployment's",
                u64::from(!whole),
                0,
            ),
        ] {
            let pass = count == bound;
            println!(
                "{}",
                gate(
                    format!("core dormant {name}"),
                    gated,
                    "answers",
                    (1, 1),
                    (count, count),
                    &format!("= {bound}"),
                    pass
                )
            );
            passes.push(pass);
        }
    }
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
