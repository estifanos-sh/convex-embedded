//! The merge race and the engine parity it holds (`packages/embedded/bench/run.ts --race merge`):
//!
//! - `chunk`: the writers redesign's chunk core, its gates and its TypeScript port's parity
//!   (`chunk.rs`);
//! - `fold`: design D's order-free fold, its laws gated and its calls replayed for the TypeScript
//!   port (`fold.rs`);
//! - `kinds`: the schemas the fold's harnesses name (`kinds.rs`);
//! - `reach`: one record reaching a text in each of `n` list items, its bytes and blocks an op
//!   at `n` and `10n` (`reach.rs`);
//! - `resident.rs`: the edit histories `named` and `reach` replay;
//! - `seed`: a text's seed as a view, its bytes, install and gate (`seed.rs`).

pub(crate) mod apps;
mod chunk;
mod fold;
pub(crate) mod kinds;
mod named;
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
        Some((measure, rest)) if measure == "seed" => exit(seed::run(rest)),
        _ => {
            eprintln!(
                "usage: bench-merge merge chunk ... | fold ... | named ... | reach <n> | seed ..."
            );
            ExitCode::FAILURE
        }
    }
}
