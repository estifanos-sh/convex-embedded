//! `bench-peer <measure>`: the stock iroh and `iroh-relay` processes the `nearby` check runs the
//! vendored endpoint against, driven by `packages/embedded/bench/run.ts`. Never shipped.
//!
//! - `endpoint peer|target|relay|gate|probe`: the stock processes, and the vendored endpoint against
//!   them or a relay by URL (`endpoint.rs`);
//! - `book lay|members`: the address book the `nearby` check's devices open (`book.rs`);
//! - `link form|stream|waiting|lost|fresh|placed|behind|slots|spent|hostile|declared|socket|idle|all`: the link machine's tree, streams and lifecycle (`link.rs`);
//! - `fingers`: a room's overlay, its degree, head bytes and a withholder routed around (`fingers.rs`);
//! - `rooms`: one room's streams as bytes between real device keys and a real store (`rooms.rs`).
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::unused_result_ok,
    reason = "a harness: its scratch directories and report writes are best effort"
)]

mod book;
mod endpoint;
mod fingers;
mod link;
mod rooms;

use std::process::ExitCode;

use bench_trace::KEY;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "endpoint" => endpoint::run(rest),
        Some((measure, rest)) if measure == "book" => book::run(rest),
        Some((measure, rest)) if measure == "link" => link::run(rest),
        Some((measure, _)) if measure == "fingers" => fingers::run(),
        Some((measure, rest)) if measure == "rooms" => rooms::run(rest),
        _ => {
            eprintln!(
                "usage: bench-peer endpoint peer | target | relay | gate | probe <url> | book lay | members | link form | stream | waiting | lost | fresh | placed | behind | slots | spent | hostile | declared | socket | idle | all | fingers | rooms all"
            );
            ExitCode::FAILURE
        }
    }
}
