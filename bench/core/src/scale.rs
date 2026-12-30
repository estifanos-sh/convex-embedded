//! The core's harness over an application's pack: `bench-core scale oracle`, the room world
//! `packages/embedded/bench/run.ts --race oracle` drives, and `scale relaid`, `scale cleared` and
//! `scale files`, `scale outrun`, `scale switching`, `scale created`, `scale unheld` and
//! `scale unsent`, the gates its
//! `--race gates --rows relaid,cleared,files,outrun,switching,created,unheld,unsent` runs.
//! `scale swept` is a process `scale cleared` starts.

mod cleared;
mod created;
mod device;
pub(crate) mod edited;
mod files;
mod heavy;
mod keysload;
mod outrun;
mod paired;
mod relaid;
mod switching;
mod unheld;
mod unsent;
mod wire;

use std::process::ExitCode;

use wire as driver;

/// What runs one measure over the arguments after its name.
type Measure = fn(&[String]) -> ExitCode;

/// Each measure under the name `run` takes it by.
const MEASURES: &[(&str, Measure)] = &[
    ("oracle", paired::oracle::run),
    ("relaid", relaid::run),
    ("cleared", cleared::run),
    ("swept", cleared::share),
    ("created", created::run),
    ("unheld", unheld::run),
    ("unsent", unsent::run),
    ("files", files::run),
    ("outrun", outrun::run),
    ("switching", switching::run),
    ("streams", paired::streams::run),
];

pub(crate) fn run(args: &[String]) -> ExitCode {
    let found = args.split_first().and_then(|(asked, rest)| {
        let (_, measure) = MEASURES.iter().find(|(name, _)| name == asked)?;
        Some(measure(rest))
    });
    found.unwrap_or_else(|| {
        let usage: Vec<&str> = MEASURES.iter().map(|(name, _)| *name).collect();
        eprintln!("usage: bench-core scale {}", usage.join(" | "));
        ExitCode::FAILURE
    })
}
