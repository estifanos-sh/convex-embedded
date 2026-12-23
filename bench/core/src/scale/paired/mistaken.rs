//! `mistaken <pack> <socket> [dir]`: every call a handler gets wrong
//! (`packages/embedded/bench/linear/convex/mistaken.ts`), what its handler caught held to what a
//! plain Convex function's catches. Offline, Alice runs each mistake in a mutation of its own,
//! which writes what it caught of its own call and of a nested one's; online the deployment runs
//! each again and writes the same row; and the plain twin runs it on the deployment as an
//! application without Embedded does. A mistake only Embedded refuses has no twin, so the device's
//! row and the deployment's are held to each other (docs/spec/principles.yaml, Convex;
//! docs/spec/errors/names.yaml, Convex, Embedded).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::Value;

use super::{World, object};
use crate::scale::scratch;

const RUN: &str = "mistaken";

/// What a handler caught of its own mistaken call, then of a nested call's.
type Caught = [String; 2];

struct Mistake {
    name: String,
    /// What the plain twin caught, or none where only Embedded refuses the call.
    plain: Option<Caught>,
    device: Option<Caught>,
    hosted: Option<Caught>,
}

impl Mistake {
    /// How many of its sides caught, of the call `at` (its own or a nested one), what they should,
    /// and how many sides are held.
    fn alike(&self, at: usize) -> (u64, u64) {
        let side = |caught: &Option<Caught>| caught.as_ref().map(|caught| caught[at].clone());
        let (device, hosted) = (side(&self.device), side(&self.hosted));
        match side(&self.plain) {
            Some(plain) => (
                [device, hosted]
                    .into_iter()
                    .filter(|caught| caught.as_ref() == Some(&plain))
                    .count() as u64,
                2,
            ),
            None => (u64::from(device.is_some() && device == hosted), 1),
        }
    }
}

fn caught(texts: Option<&serde_json::Value>) -> Option<Caught> {
    let texts = texts?.as_array()?;
    Some([
        texts.first()?.as_str()?.to_owned(),
        texts.get(1)?.as_str()?.to_owned(),
    ])
}

fn network(world: &mut World, online: bool) -> Result<(), String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.online = online;
    peer.driven
        .drive(vec![CoreInput::Network { online }])
        .map(drop)
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Vec<Mistake>, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut mistakes = Vec::new();
    loop {
        let args = serde_json::json!({ "run": RUN, "at": mistakes.len() });
        let twin = world.socket.write("mistakesPlain:tried", &args)?;
        let Some(name) = twin["name"].as_str() else {
            break;
        };
        mistakes.push(Mistake {
            name: name.to_owned(),
            plain: caught(twin.get("caught")),
            device: None,
            hosted: None,
        });
    }
    network(&mut world, false)?;
    for (at, mistake) in (0_u32..).zip(&mut mistakes) {
        let args = object(&[
            ("run", Value::String(RUN.to_owned())),
            ("at", Value::Float64(f64::from(at))),
        ]);
        match world.call(0, CallKind::Mutation, "mistakes:tried", &args) {
            Ok(answered) => {
                let texts = serde_json::from_str(answered.as_str().unwrap_or("null"));
                mistake.device = caught(texts.ok().as_ref());
            }
            Err(error) => println!(
                "mistaken: the device's whole call failed on {}: {error}",
                mistake.name
            ),
        }
    }
    network(&mut world, true)?;
    world.settle()?;
    for row in world.socket.rows("reads")? {
        if row["run"] != RUN {
            continue;
        }
        let mistake = row["n"]
            .as_u64()
            .and_then(|at| usize::try_from(at).ok())
            .and_then(|at| mistakes.get_mut(at));
        let texts = serde_json::from_str(row["body"].as_str().unwrap_or("null"));
        if let Some(mistake) = mistake {
            mistake.hosted = caught(texts.ok().as_ref());
        }
    }
    world.socket.close();
    Ok(mistakes)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale mistaken <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "mistaken");
    let measured = std::fs::create_dir_all(dir.parent().unwrap_or(&dir))
        .and_then(|()| std::fs::create_dir(&dir))
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let measured = measured(pack, program, &dir);
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let mistakes = match measured {
        Ok(mistakes) => mistakes,
        Err(error) => {
            eprintln!("mistaken: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut passed = !mistakes.is_empty();
    let mut nested = (0, 0);
    for mistake in &mistakes {
        let (alike, sides) = mistake.alike(0);
        let (called, callers) = mistake.alike(1);
        nested = (nested.0 + called, nested.1 + callers);
        if alike != sides || called != callers {
            println!(
                "mistaken {}",
                serde_json::json!({
                    "name": mistake.name,
                    "plain": mistake.plain,
                    "device": mistake.device,
                    "hosted": mistake.hosted,
                })
            );
        }
        let held = if mistake.plain.is_some() {
            "sides that catch what plain Convex throws"
        } else {
            "refusals the device and the deployment catch alike"
        };
        passed &= bench_trace::exact(&mistake.name, held, "sides", alike, sides);
    }
    passed &= bench_trace::exact(
        "nested calls",
        "mistakes their caller catches as plain Convex's does, or alike where only Embedded refuses",
        "sides",
        nested.0,
        nested.1,
    );
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
