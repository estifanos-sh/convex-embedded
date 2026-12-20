//! The merge race and the engine parity it holds (`packages/embedded/bench/run.ts --race merge`):
//!
//! - `chunk`: the writers redesign's chunk core, its gates and its TypeScript port's parity
//!   (`chunk.rs`);
//! - `fold`: design D's order-free fold, its laws gated and its calls replayed for the TypeScript
//!   port (`fold.rs`);
//! - `kinds`: the schemas the fold's harnesses name (`kinds.rs`);

pub(crate) mod chunk;
mod fold;
pub(crate) mod kinds;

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
        _ => {
            eprintln!("usage: bench-merge merge chunk ... | fold ...");
            ExitCode::FAILURE
        }
    }
}
