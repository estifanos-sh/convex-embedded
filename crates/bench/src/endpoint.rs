//! `endpoint`: the stock iroh 1.4.1 peers, dialed endpoint and `iroh-relay` the `nearby` check
//! runs the vendored endpoint against, each a process of its own (`stock.rs`):
//!
//! - `peer`, `target`, `relay`: the stock processes the check spawns.

mod stock;

use std::process::ExitCode;

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args.split_first() {
        Some((what, rest)) if what == "peer" => {
            stock::peers(rest);
            ExitCode::SUCCESS
        }
        Some((what, rest)) if what == "target" => {
            stock::target(rest);
            ExitCode::SUCCESS
        }
        Some((what, _)) if what == "relay" => {
            stock::relays();
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: bench endpoint peer | target | relay");
            ExitCode::FAILURE
        }
    }
}
