//! The core's gates over an application's pack, each counted at `n` and `10n` and printed as the
//! `gate` lines `packages/embedded/bench/run.ts --race scale` reads:
//!
//! - `host`: the allocations of a native host loop reading one turn's effects as their number and
//!   their answers grow (`host.rs`);
//! - `sized <pack> <socket> [dir]`: a collaborative record past Convex's document bound is refused
//!   `EMBEDDED_INADMISSIBLE` as its push is minted, kept whole, and reaches no deployment call
//!   (`sized.rs`).
//! - `foreseen <pack> <socket> [dir]`: records whose reads near Convex's limit of bytes read, each
//!   that a device accepted run by the deployment (`foreseen.rs`).
//! - `handed <pack> <socket> [dir]`: a nested call handed index ranges makes as many as plain
//!   Convex lets it, on a device and on the deployment (`handed.rs`).
//! - `exhausted <pack> [dir]`: a mutation whose handler holds past Convex's function memory limit
//!   answers `limitExceeded` with Convex's text and writes nothing (`exhausted.rs`).
//! - `fielded`: what the meter predicts a record's replay reads over the rows its fields name
//!   (`fielded.rs`).
//! - `held`: what the meter predicts a record's replay spends over the held fields it writes,
//!   against what a cloud deployment counted for one (`held.rs`).
//! - `inserted`: what the meter predicts a record's replay writes over the rows it inserts of a
//!   table no collaborative value names, against plain Convex's row each (`inserted.rs`).
//! - `sign <pack> [dir]`: the core's install of a signed pack, its refusals of a changed, unsigned
//!   or foreign one, and what verifying costs (`sign.rs`, the `device` feature).
//! - `repacked <pack> [dir]`: the writes a store lacks once a second pack, its schema changed, serves
//!   the instance the first served (`repacked.rs`).
//! - `sealer`: the device's keys against what a deployment answers it (`sealer/attacks.rs`), and
//!   `layouts <path>`: every frozen layout the sealer holds (`sealer/layouts.rs`).
//! - `urls`: the core's lease accounting over seeded random histories of subscribers.
//! - `rejoins`: what rejoining `n` and `10n` relaunched calls by their receipts reads, and that
//!   each replay joins its relaunched call.

mod device;
pub(crate) mod edited;
mod exhausted;
mod foreseen;
mod handed;
mod heavy;
mod host;
mod keysload;
mod note;
mod paired;
mod repacked;
mod sealer;
mod sign;
mod sized;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_driver::scale::driver;
use bench_store::scale::store;
use bench_trace::{flat, gate, linear, lines, none};

/// docs/spec/runtime/tabs.yaml, Suspended; docs/spec/mutations/online.yaml, Offline: the receipts
/// `n` and `10n` relaunched calls' replays read to join them; docs/spec/storage/end.md, Corrupt: the
/// barriers and deferred calls placing `n` and `10n` kept forwards a corrupt end carried rebuilds,
/// behind as many calls deferred since and all at one barrier, in the two batches an emptying
/// places (the requeue's waiting forwards, then the replays'), and whether each finds its own call.
fn rejoins() -> ExitCode {
    let (n, m) = (100, 1_000);
    let (small, joined) = kernel::Rejoined::new(n).rejoin();
    let (large, joined_m) = kernel::Rejoined::new(m).rejoin();
    let read = linear(
        "S2",
        "relaunched rejoins",
        "receipts read",
        u64::from(n),
        small,
        large,
    );
    let all = joined == n && joined_m == m;
    println!(
        "{}",
        gate(
            "S2",
            "relaunched rejoins joined",
            "replays joined to their relaunched call",
            (u64::from(n), u64::from(m)),
            (joined, joined_m),
            "= n",
            all,
        )
    );
    let (small, kept) = kernel::Kept::new(n).relaunch();
    let (large, kept_m) = kernel::Kept::new(m).relaunch();
    let looked = linear(
        "S2",
        "kept forwards rejoin",
        "barriers and deferred calls the placements rebuilt",
        u64::from(n),
        small,
        large,
    );
    let own = kept == n && kept_m == m;
    println!(
        "{}",
        gate(
            "S2",
            "kept forwards rejoin their call",
            "kept forwards a corrupt end carried placed under their own call",
            (u64::from(n), u64::from(m)),
            (kept, kept_m),
            "= n",
            own,
        )
    );
    if read && all && looked && own {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A run's own directory, removed as the run ends.
struct Scratch(PathBuf);

impl std::ops::Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A run's own directory under the one its caller names, else the harness's.
fn scratch(dir: Option<&String>, name: &str) -> Scratch {
    let parent = dir.map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    );
    Scratch(parent.join(format!("{name}-{}", std::process::id())))
}

/// What runs one measure over the arguments after its name.
type Measure = fn(&[String]) -> ExitCode;

/// Each measure under the name `run` takes it by.
const MEASURES: &[(&str, Measure)] = &[
    ("sealer", |_| lines(sealer::run())),
    ("layouts", sealer::layouts::run),
    ("rejoins", |_| rejoins()),
    ("sign", sign::run),
    ("repacked", repacked::run),
    ("exhausted", exhausted::run),
    ("oracle", paired::oracle::run),
    ("foreseen", foreseen::run),
    ("handed", handed::run),
    ("sized", sized::run),
    ("host", |_| host::run()),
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
