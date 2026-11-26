//! The core's gates over an application's pack, each counted at `n` and `10n` and printed as the
//! `gate` lines `packages/embedded/bench/run.ts --race scale` reads:
//!
//! - `tick`: the bytes and allocations of a replication turn's `tick` effect as rows change
//!   (`tick.rs`);
//! - `host`: the allocations of a native host loop reading one turn's effects as their number and
//!   their answers grow (`host.rs`);
//! - `device <pack>`: the core's waiting watches and hosted calls (`device.rs`, the `device`
//!   feature), a rewritten result's holders (`rewritten.rs`), a copy answered over rows deleted
//!   offline (`slotted.rs`), and its reopen of an ended store
//!   (`reopen.rs`).
//! - `deleted <pack> [dir]`: a store's list once the deployment deleted all but a few of its rows,
//!   reopened, and what the reopen costs (`deleted.rs`, the `device` feature).
//! - `auth <pack>`: what one `setAuth` costs the core with `n` watches open (`auth.rs`, the
//!   `device` feature).
//! - `typing <pack> [dir]`: what a keystroke into a row of a long list costs while every page of
//!   the list is watched (`typing.rs`, the `device` feature).
//! - `slid <pack> [dir]`: a watch sliding over the rows the device wrote (`slid.rs`, `device`).
//! - `entered <pack> [dir]`: what a session files into the partition it is bound to before its
//!   identity answers, from the core's own start, a refused token and a kept one, and the
//!   deployment's own mutations it sends under a mismatch and after a failed token fetch, in call order
//!   (`entered.rs`, the `device` feature).
//! - `cleared [dir]`: a clear of a partition whose push is on the wire, its answer lost, then
//!   another identity's session or a reopen: the replicas the push goes under and the rotation
//!   once it is answered (`cleared.rs`, the `device` feature).
//! - `failover [dir]`: what a leader change costs the new leader's core with `n` workers and `k`
//!   mutations in flight, and the walk of its races (`failover.rs`, the `device` feature).
//! - `carry <pack> [dir]`: a page's writes across its leader's death at every step of a carry,
//!   and what a receipt costs (`carry.rs`, the `device` feature).
//! - `sign <pack> [dir]`: the core's install of a signed pack, its refusals of a changed, unsigned
//!   or foreign one, and what verifying costs (`sign.rs`, the `device` feature).
//! - `meter`: the device meter's frames and lineage lookups driven alone, a refused nested start
//!   and the lookups the deployment holds until a nested mutation (the `device` feature).

mod auth;
mod carried;
mod carry;
mod cleared;
mod deleted;
mod device;
mod dormant;
pub(crate) mod edited;
mod entered;
mod failover;
mod found;
mod fresh;
mod host;
mod masked;
mod members;
mod reopen;
mod revised;
mod rewritten;
mod rolled;
mod runs;
mod saved;
mod scheduled;
mod sealer;
mod siblings;
mod sign;
mod slid;
mod slotted;
mod stand;
mod taken;
mod tick;
mod typing;
mod watched;

use std::process::ExitCode;

use bench_driver::scale::driver;
use bench_store::scale::store;
use bench_trace::{flat, gate, linear, lines, none, one};

/// The `meter` probe: each check of `kernel::meter_probe`, what it measured beside what it should.
fn meter() -> ExitCode {
    match kernel::meter_probe() {
        Ok(checks) => {
            let mut pass = true;
            for (name, measured, want) in checks {
                println!("meter: {name}: {measured}, {want} wanted");
                pass &= measured == want;
            }
            if pass {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("sealer") => lines(sealer::run()),
        Some("device") => device::run(&args[1..]),
        Some("deleted") => deleted::run(&args[1..]),
        Some("dormant") => dormant::run(&args[1..]),
        Some("revised") => revised::run(&args[1..]),
        Some("rolled") => rolled::run_alone(&args[1..]),
        Some("auth") => auth::auth(&args[1..]),
        Some("failover") => failover::run(&args[1..]),
        Some("carry") => carry::run(&args[1..]),
        Some("schedule") => scheduled::run(&args[1..]),
        Some("sign") => sign::run(&args[1..]),
        Some("fresh") => fresh::run(&args[1..]),
        Some("typing") => typing::run(&args[1..]),
        Some("taken") => taken::run(&args[1..]),
        Some("slid") => slid::run(&args[1..]),
        Some("members") => members::run(&args[1..]),
        Some("found") => found::run(&args[1..]),
        Some("watched") => watched::run(&args[1..]),
        Some("stand") => stand::run(&args[1..]),
        Some("cleared") => cleared::run(&args[1..]),
        Some("masked") => masked::run(&args[1..]),
        Some("entered") => entered::run(&args[1..]),
        Some("tick") => tick::run(),
        Some("host") => host::run(),
        Some("meter") => meter(),
        _ => {
            eprintln!(
                "usage: bench-core scale sealer | device | deleted | dormant | revised | rolled | auth | failover | carry | schedule | sign | fresh | typing | taken | slid | members | found | watched | stand | cleared | masked | entered | tick | host | meter"
            );
            ExitCode::FAILURE
        }
    }
}
