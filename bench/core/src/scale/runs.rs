//! The engine's bookkeeping of held runs at `n` and `10n` held actions: `n` actions of the bench
//! application, each awaiting an effect nothing answers, then the effect entries the engine
//! examines per query run and per completed effect, and the held runs a settle examines per engine
//! call. A run touches its own effects, so none may grow with the others waiting.

use std::path::Path;
use std::rc::Rc;

use runtime::{Answer, ENGINE, Effect, Engine, Kind, Now, Outcome, Port, Rejected, Run, RunId};
use value::{Object, Value};

use super::device::WALL_MS;

struct Silent;

impl Port for Silent {
    fn read(&mut self, _op: u32, _args: &[u8]) -> Answer<'_> {
        Err(refusal())
    }

    fn write(&mut self, _op: u32, _args: &[u8]) -> Answer<'_> {
        Err(refusal())
    }

    fn effect(&mut self, _op: u32, _args: &[u8], _effect: Effect) -> Result<(), Rejected<'_>> {
        Ok(())
    }

    fn finish(&mut self, _run: RunId, _outcome: Outcome<'_>) {}
}

const fn refusal() -> Rejected<'static> {
    Rejected {
        name: None,
        code: None,
        refusal: None,
        message: "the gate's port answers no read",
        data: None,
    }
}

const NOW: Now = Now {
    wall_ms: WALL_MS,
    mono_ms: 0.0,
};
const SEED: [u8; 16] = *b"sixteen seed bit";
const RUNS: u64 = 20;

fn arguments() -> Vec<u8> {
    let mut args = Object::new();
    args.insert("id", Value::String("x".to_owned()));
    args.insert("reads", Value::Float64(1.0));
    Value::Object(args).encode()
}

fn start(engine: &mut Engine, id: u64, function: &str, kind: Kind) -> Result<(), String> {
    let args = arguments();
    engine
        .run(
            &mut Silent,
            Run {
                id: RunId(id),
                function,
                kind,
                args: &args,
                seed: SEED,
                now: NOW,
                bounded: false,
            },
        )
        .map_err(|error| error.to_string())
}

/// An engine over the pack at `root` holding `n` actions, each awaiting one effect.
fn held(root: &str, n: u64) -> Result<Engine, String> {
    let (folder, file) = pack::Folder::of(root).map_err(|error| error.to_string())?;
    let pack = pack::Installed::open(Rc::new(folder), &file, &ENGINE)
        .map_err(|error| error.to_string())?;
    let mut engine = Engine::open(pack, NOW, SEED).map_err(|error| error.to_string())?;
    for id in 1..=n {
        start(&mut engine, id, "local/files:fileGet", Kind::Action)?;
    }
    Ok(engine)
}

fn queries(root: &str, n: u64) -> Result<u64, String> {
    let mut engine = held(root, n)?;
    let before = engine.visits();
    for id in 0..RUNS {
        start(&mut engine, n + 1 + id, "local/linear:get", Kind::Query)?;
    }
    Ok((engine.visits() - before) / RUNS)
}

fn completions(root: &str, n: u64) -> Result<u64, String> {
    let mut engine = held(root, n)?;
    let before = engine.visits();
    for id in 0..RUNS {
        engine
            .complete(
                &mut Silent,
                NOW,
                Effect(id),
                Err(Rejected {
                    message: "refused",
                    ..refusal()
                }),
            )
            .map_err(|error| error.to_string())?;
    }
    Ok((engine.visits() - before) / RUNS)
}

fn settles(root: &str, n: u64) -> Result<u64, String> {
    let mut engine = held(root, n)?;
    let before = engine.examined();
    for id in 0..RUNS {
        start(&mut engine, n + 1 + id, "local/linear:get", Kind::Query)?;
    }
    for id in 0..RUNS {
        engine
            .complete(
                &mut Silent,
                NOW,
                Effect(id),
                Err(Rejected {
                    message: "refused",
                    ..refusal()
                }),
            )
            .map_err(|error| error.to_string())?;
    }
    Ok((engine.examined() - before) / (2 * RUNS))
}

pub(super) fn run(pack: &str, dir: &Path, n: u64) -> Result<bool, String> {
    let placed = super::device::place(pack, &dir.join("runs"))?;
    let (small, large) = (queries(&placed.root, n)?, queries(&placed.root, 10 * n)?);
    let mut pass = super::flat(
        "D10",
        "held actions",
        "effect entries examined per query run",
        n,
        small,
        large,
    );
    let (small, large) = (
        completions(&placed.root, n)?,
        completions(&placed.root, 10 * n)?,
    );
    pass &= super::flat(
        "D10",
        "completions",
        "effect entries examined per completed effect",
        n,
        small,
        large,
    );
    let (small, large) = (settles(&placed.root, n)?, settles(&placed.root, 10 * n)?);
    pass &= super::flat(
        "D10",
        "settle pending",
        "held runs examined per engine call",
        n,
        small,
        large,
    );
    Ok(pass)
}
