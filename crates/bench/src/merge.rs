//! The merge race and the engine parity it holds (`packages/embedded/bench/run.ts --race merge`):
//!
//! - `chunk`: the writers redesign's chunk core, its gates and its TypeScript port's parity
//!   (`chunk.rs`);
//! - `fold`: design D's order-free fold, its laws gated and its calls replayed for the TypeScript
//!   port (`fold.rs`);
//! - `kinds`: the schemas the fold's harnesses name (`kinds.rs`);
//! - `reach`: one record reaching a text in each of `n` list items, its bytes and blocks an op
//!   at `n` and `10n` (`reach.rs`);
//! - `resident`: what a device holds for a rich text it folds by replaying its log
//!   (`resident.rs`);
//! - `seed`: a text's seed as a view, its bytes, install and gate (`seed.rs`);
//! - `race`: editing traces through ours and the published text CRDTs (`race.rs`, built with the
//!   `rivals` feature).

pub(crate) mod apps;
mod chunk;
mod fold;
pub(crate) mod kinds;
mod named;
#[cfg(feature = "rivals")]
mod race;
mod reach;
mod resident;
mod seed;

use std::process::ExitCode;

fn exit(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("{failure}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args.split_first() {
        Some((measure, rest)) if measure == "chunk" => exit(chunk::run(rest)),
        Some((measure, rest)) if measure == "fold" => exit(fold::run(rest)),
        Some((measure, rest)) if measure == "named" => exit(named::run(rest)),
        Some((measure, rest)) if measure == "reach" => exit(reach::run(rest)),
        Some((measure, rest)) if measure == "resident" => exit(resident::run(rest)),
        Some((measure, rest)) if measure == "seed" => exit(seed::run(rest)),
        #[cfg(feature = "rivals")]
        Some((measure, rest)) if measure == "race" => exit(race::run(rest)),
        _ => {
            eprintln!(
                "usage: bench merge chunk ... | fold ... | named ... | reach <n> | resident <records> | seed ... | race <report.json> <trace.json>..."
            );
            ExitCode::FAILURE
        }
    }
}
