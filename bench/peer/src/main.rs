//! `bench-peer <measure>`: the stock iroh and `iroh-relay` processes the endpoint gate runs the
//! vendored endpoint against, driven by `packages/embedded/bench/run.ts`. Never shipped.
//!
//! - `endpoint gate|probe`: the stock processes, and the vendored endpoint against
//!   them or a relay by URL (`endpoint.rs`);
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::unused_result_ok,
    reason = "a harness: its scratch directories and report writes are best effort"
)]

mod endpoint;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "endpoint" => endpoint::run(rest),
        _ => {
            eprintln!("usage: bench-peer endpoint gate | probe <url>");
            ExitCode::FAILURE
        }
    }
}
