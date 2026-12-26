//! The merge race and the engine parity it holds (`packages/embedded/bench/run.ts --race merge`):
//! the chunk core's gates and its TypeScript port's parity (`chunk.rs`).

pub(crate) mod chunk;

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
        _ => {
            eprintln!("usage: bench-merge merge chunk ...");
            ExitCode::FAILURE
        }
    }
}
