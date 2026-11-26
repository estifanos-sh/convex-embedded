//! The quadratics gates and cost laws, each counted at `n` and `10n` and printed as the `gate`
//! lines `packages/embedded/bench/run.ts --race scale` reads:
//!
//! - `store`: the device store's paths (`store.rs`), with `<dir>` to keep its stores in; its
//!   session's placement and queuing commit alone as `sessions`;
//! - `cipher`: the store sealed at rest: a copy opened under another key, the nonces drawn, the
//!   AEAD calls, and the tamper rows (`cipher.rs`), with `<dir>` as `store`;
//! - `fielded`: a field's cost under what the device holds (`fielded.rs`) and a page write's
//!   dropped members (`exited.rs`), with `<dir>` as `store`;
//!   `feed` and `rich` its feed alone, `fold <dir>` the field log's own laws (`fold.rs`);
//! - `peered`: another member's field-log rows placed, fed, waiting and closed (`peered.rs`),
//!   with `<dir>` as `store`;
//! - `search`: the search index's re-index and term choice (`search.rs`), with `<dir>` as `store`;
//! - `order`: the device's index order against Convex's over drawn values of every type
//!   (`order.rs`), with `<dir>` as `store`;
//! - `engine`: the engine's paths and cost laws (`engine.rs`);
//! - `seal`: sealing's acts, each counted in bytes, scalar multiplications, signatures, verifies
//!   and AEAD calls (`seal.rs`);
//! - `walk [mixed]`: what a page behind deleted rows, a write behind them and a queue's head cost
//!   at each size, and what plain workloads write, or a queue beside 100 MB nobody deletes
//!   (`walk.rs`); a table, not a gate;
//! - `idwalk <fixture>`: the device's id walk against the cases its TypeScript twin reads
//!   (`idwalk.rs`);
//! - `lsm`: the LSM's memtable range deletions, deletions' weight, the deletions a queue and an
//!   index churn leave, and the entries a scan parses (`lsm.rs`);
//! - `driver`: the replication driver's sessions, scopes and owners (`driver.rs`), and a
//!   reopened store's held pages watched again (`rewatch.rs`), a reopened store's first turns
//!   (`launch.rs`), a write applied beside a page the store refused (`refusal.rs`), a write
//!   committed nanoseconds after the time every page answered at (`commits.rs`), a write its
//!   answer does not carry (`blind.rs`, alone as `blind`), a record's insert a page carries
//!   before its answer (`adopted.rs`, alone as `adopted`), the push calls a record stream
//!   makes beside unrelated turns (`batching.rs`, alone as `batching`), the bytes a framed
//!   record's push entry adds (`stated.rs`, alone as `stated`), and after a call that
//!   failed, in halves (`alone.rs`, alone as `alone`), and the held fields' share of a turn
//!   (`turns.rs`, alone as `driver turns`) with a page past its field's chunk answer
//!   (`behind.rs`);
//! - `tick`: the bytes and allocations of a replication turn's `tick` effect as rows change
//!   (`tick.rs`, the `device` feature);
//! - `host`: the allocations of a native host loop reading one turn's effects as their number and
//!   their answers grow (`host.rs`, the `device` feature);
//! - `rows`: the allocations of the host ABI's walk of a page's rows as the rows grow
//!   (`rows.rs`, the `device` feature);
//! - `device <pack>`: the core's waiting watches and hosted calls (`device.rs`, the `device`
//!   feature), a rewritten result's holders (`rewritten.rs`), a copy answered over rows deleted
//!   offline (`slotted.rs`), and its reopen of an ended store
//!   (`reopen.rs`, alone as `reopen <pack>`).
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
//! - `counter [dir]`: a replica seeded short of 2^53 − 1: the records short of it land, and the
//!   next is refused `limitExceeded` and writes nothing (`counter.rs`).
//! - `failover [dir]`: what a leader change costs the new leader's core with `n` workers and `k`
//!   mutations in flight, and the walk of its races (`failover.rs`, the `device` feature).
//! - `carry <pack> [dir]`: a page's writes across its leader's death at every step of a carry,
//!   and what a receipt costs (`carry.rs`, the `device` feature).
//! - `sign <pack> [dir]`: the core's install of a signed pack, its refusals of a changed, unsigned
//!   or foreign one, and what verifying costs (`sign.rs`, the `device` feature).
//! - `meter`: the device meter's frames and lineage lookups driven alone, a refused nested start
//!   and the lookups the deployment holds until a nested mutation (the `device` feature).
//! - `core <pack> [dir]`: what each operation of the notes demo costs the core, on the kernel and
//!   through the host crate's C ABI, a deployment played in process (`floor.rs`, the `device`
//!   feature); a table, not a gate.

#[cfg(not(target_arch = "wasm32"))]
mod adopted;
#[cfg(not(target_arch = "wasm32"))]
mod alone;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod auth;
#[cfg(not(target_arch = "wasm32"))]
mod based;
#[cfg(not(target_arch = "wasm32"))]
mod batching;
#[cfg(not(target_arch = "wasm32"))]
mod behind;
#[cfg(not(target_arch = "wasm32"))]
mod blind;
#[cfg(not(target_arch = "wasm32"))]
mod block;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod carried;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod carry;
#[cfg(not(target_arch = "wasm32"))]
mod cipher;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod cleared;
#[cfg(not(target_arch = "wasm32"))]
mod commits;
#[cfg(not(target_arch = "wasm32"))]
mod corrupt;
#[cfg(not(target_arch = "wasm32"))]
mod counter;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod deleted;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod device;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod dormant;
#[cfg(not(target_arch = "wasm32"))]
mod driver;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
pub(crate) mod edited;
mod engine;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod entered;
#[cfg(not(target_arch = "wasm32"))]
mod exited;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod failover;
#[cfg(not(target_arch = "wasm32"))]
mod fielded;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
pub(crate) mod floor;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod fold;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod found;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod fresh;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod host;
#[cfg(not(target_arch = "wasm32"))]
mod idwalk;
#[cfg(not(target_arch = "wasm32"))]
mod lacked;
#[cfg(not(target_arch = "wasm32"))]
mod launch;
#[cfg(not(target_arch = "wasm32"))]
mod lsm;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod masked;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod members;
#[cfg(not(target_arch = "wasm32"))]
mod order;
#[cfg(not(target_arch = "wasm32"))]
mod outbox;
#[cfg(not(target_arch = "wasm32"))]
mod peered;
#[cfg(not(target_arch = "wasm32"))]
mod refs;
#[cfg(not(target_arch = "wasm32"))]
mod refusal;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod released;
#[cfg(not(target_arch = "wasm32"))]
mod remoteloss;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod reopen;
#[cfg(not(target_arch = "wasm32"))]
mod reopened;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod revised;
#[cfg(not(target_arch = "wasm32"))]
mod rewatch;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod rewritten;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod rolled;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod rows;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod runs;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod saved;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod scheduled;
#[cfg(not(target_arch = "wasm32"))]
mod seal;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod sealer;
#[cfg(not(target_arch = "wasm32"))]
mod search;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod siblings;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod sign;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod slid;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod slotted;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod stand;
#[cfg(not(target_arch = "wasm32"))]
mod standing;
#[cfg(not(target_arch = "wasm32"))]
mod stated;
#[cfg(not(target_arch = "wasm32"))]
mod stays;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod store;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod taken;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod tick;
#[cfg(not(target_arch = "wasm32"))]
mod turns;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod typing;
#[cfg(not(target_arch = "wasm32"))]
mod walk;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod watched;

use std::fmt::Display;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::process::ExitCode;

/// One gate's line, as `run.ts --race scale` reads it: `gate` and its JSON, the gate's audit
/// item, name and unit, the sizes `n` and `m` it ran at (`10n`, or the larger size its own law
/// names), its count at each, the bound it is held to and whether it holds.
pub(crate) fn gate<T: Display>(
    item: impl Display,
    name: &str,
    unit: &str,
    (n, m): (u64, u64),
    (at, at_m): (T, T),
    bound: &str,
    pass: bool,
) -> String {
    let text = |text: &str| serde_json::Value::String(text.to_owned());
    format!(
        "gate {{\"item\":{},\"gate\":{},\"unit\":{},\"n\":{n},\"m\":{m},\"at\":{at},\"atM\":{at_m},\"bound\":{},\"pass\":{pass}}}",
        text(&item.to_string()),
        text(name),
        text(unit),
        text(bound),
    )
}

/// A gate flat when its count at `10n` is at most twice its count at `n`; prints its line.
pub(crate) fn flat(
    item: impl Display,
    name: &str,
    unit: &str,
    n: u64,
    small: u64,
    large: u64,
) -> bool {
    let pass = large <= 2 * small.max(1);
    println!(
        "{}",
        gate(item, name, unit, (n, 10 * n), (small, large), "<= 2x", pass)
    );
    pass
}

#[cfg(not(target_arch = "wasm32"))]
/// A gate held to none at either size: a path that must not touch what it counts. Prints its
/// line.
pub(crate) fn none(
    item: impl Display,
    name: &str,
    unit: &str,
    n: u64,
    small: u64,
    large: u64,
) -> bool {
    let pass = small == 0 && large == 0;
    println!(
        "{}",
        gate(item, name, unit, (n, 10 * n), (small, large), "= 0", pass)
    );
    pass
}

#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
/// A gate held to one at either size; prints its line.
pub(crate) fn one(
    item: impl Display,
    name: &str,
    unit: &str,
    n: u64,
    small: u64,
    large: u64,
) -> bool {
    let pass = small == 1 && large == 1;
    println!(
        "{}",
        gate(item, name, unit, (n, 10 * n), (small, large), "= 1", pass)
    );
    pass
}

#[cfg(not(target_arch = "wasm32"))]
/// A gate linear when its count at `10n` is at most twenty times its count at `n`, for a path its
/// law costs by the value it is handed: a quadratic takes a hundred times. Prints its line.
pub(crate) fn linear(
    item: impl Display,
    name: &str,
    unit: &str,
    n: u64,
    small: u64,
    large: u64,
) -> bool {
    let pass = large <= 20 * small.max(1);
    println!(
        "{}",
        gate(
            item,
            name,
            unit,
            (n, 10 * n),
            (small, large),
            "<= 20x",
            pass
        )
    );
    pass
}

/// Runs a harness keeping its stores in `args`' second, or under the temporary directory.
#[cfg(not(target_arch = "wasm32"))]
fn stores(
    args: &[String],
    run: &dyn Fn(&std::path::Path) -> Result<(), storage::StorageError>,
) -> ExitCode {
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    );
    match run(&dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Whether `args` asks a harness to run its gate groups last to first (`--reverse`), which shows
/// each group's lines independent of what ran before it.
fn reverse(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--reverse")
}

fn lines(lines: Result<Vec<String>, String>) -> ExitCode {
    match lines {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// A gate run's verdict as a store run answers it: a gate not held fails naming `what`.
#[cfg(not(target_arch = "wasm32"))]
/// The `meter` probe: each check of `kernel::meter_probe`, what it measured beside what it should.
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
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

#[cfg(not(target_arch = "wasm32"))]
fn verdict(
    held: Result<bool, storage::StorageError>,
    what: &str,
) -> Result<(), storage::StorageError> {
    if held? {
        Ok(())
    } else {
        Err(storage::StorageError::Invariant(what.to_owned()))
    }
}

#[expect(clippy::too_many_lines, reason = "one arm a harness")]
pub(crate) fn run(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        #[cfg(not(target_arch = "wasm32"))]
        Some("store") => stores(args, &|dir| store::run(dir, reverse(args))),
        #[cfg(not(target_arch = "wasm32"))]
        Some("sessions") => stores(args, &|dir| {
            verdict(
                store::sessions(dir),
                "a session's placement or queuing commit is not flat",
            )
        }),
        Some("cipher") => stores(args, &cipher::run),
        #[cfg(not(target_arch = "wasm32"))]
        Some("stays") => stores(args, &|dir| {
            verdict(stays::run(dir), "a replay gate is not held")
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("based") => stores(args, &|dir| {
            verdict(
                based::run(dir, args.get(2).map(String::as_str)),
                "a write lost what its client was not handed",
            )
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("fielded") => stores(args, &|dir| {
            verdict(fielded::run(dir), "a field gate is not held")
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("peered") => stores(args, &|dir| {
            verdict(peered::run(dir), "a placed field row broke its rule")
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("search") => stores(args, &search::run),
        #[cfg(not(target_arch = "wasm32"))]
        Some("settles") => stores(args, &|dir| {
            verdict(store::settles(dir), "a settlement gate is not flat")
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("order") => stores(args, &|dir| {
            verdict(order::run(dir), "the index order is apart from Convex's")
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("refs") => stores(args, &|dir| {
            verdict(refs::run(dir), "a refs gate is not held")
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("commit") => stores(args, &|dir| {
            verdict(store::commit(dir), "a commit gate is not flat")
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("bytes") => stores(args, &|dir| {
            verdict(store::bytes(dir), "a bytes gate is not flat")
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("block") => lines(block::run(&args.get(1).map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        ))),
        Some("engine") => lines(engine::run()),
        #[cfg(not(target_arch = "wasm32"))]
        Some("seal") => lines(seal::run()),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("sealer") => lines(sealer::run()),
        #[cfg(not(target_arch = "wasm32"))]
        Some("lsm") => lsm::run(),
        #[cfg(not(target_arch = "wasm32"))]
        Some("walk") => walk::run(args),
        #[cfg(not(target_arch = "wasm32"))]
        Some("idwalk") => idwalk::run(args),
        #[cfg(not(target_arch = "wasm32"))]
        Some("outbox") => outbox::run(&args[1..]),
        #[cfg(not(target_arch = "wasm32"))]
        Some("driver") => driver::run(args),
        #[cfg(not(target_arch = "wasm32"))]
        Some("fold") => fold::run(&args[1..]),
        #[cfg(not(target_arch = "wasm32"))]
        Some("rich") => stores(args, &|dir| {
            verdict(fielded::feeds(dir), "a feed gate is not held")
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("launch") => stores(args, &|dir| {
            verdict(
                launch::run(dir).map_err(storage::StorageError::Invariant),
                "a relaunched driver costs what the store holds",
            )
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("reopened") => stores(args, &|dir| {
            verdict(
                reopened::run(dir).map_err(storage::StorageError::Invariant),
                "a followed field's rows and the pages naming them",
            )
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("adopted") => stores(args, &|dir| {
            verdict(
                adopted::run(dir).map_err(storage::StorageError::Invariant),
                "a record's insert a page carries is held beside the device's",
            )
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("alone") => stores(args, &|dir| {
            verdict(
                alone::run(dir).map_err(storage::StorageError::Invariant),
                "a failed call's records cost more calls than its halvings bound",
            )
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("stated") => stores(args, &|dir| {
            verdict(
                stated::run(dir).map_err(storage::StorageError::Invariant),
                "a framed record's push adds more than its chain",
            )
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("batching") => stores(args, &|dir| {
            verdict(
                batching::run(dir).map_err(storage::StorageError::Invariant),
                "a push's batch depends on turns that are not its lane's",
            )
        }),
        #[cfg(not(target_arch = "wasm32"))]
        Some("blind") => stores(args, &|dir| {
            verdict(
                blind::run(dir).map_err(storage::StorageError::Invariant),
                "a write its answer does not carry is not kept until released",
            )
        }),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("device") => device::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("deleted") => deleted::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("dormant") => dormant::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("revised") => revised::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("reopen") => reopen::run_alone(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("rolled") => rolled::run_alone(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("fan") => device::fan(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("auth") => auth::auth(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("failover") => failover::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("carry") => carry::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("schedule") => scheduled::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("sign") => sign::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("fresh") => fresh::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("typing") => typing::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("taken") => taken::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("slid") => slid::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("members") => members::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("found") => found::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("watched") => watched::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("stand") => stand::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("cleared") => cleared::run(&args[1..]),
        #[cfg(not(target_arch = "wasm32"))]
        Some("counter") => counter::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("masked") => masked::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("entered") => entered::run(&args[1..]),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("tick") => tick::run(),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("host") => host::run(),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("rows") => rows::run(),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some("meter") => meter(),
        _ => {
            eprintln!(
                "usage: bench scale store [dir] [--reverse] | fielded [dir] | stays [dir] | fold <dir> | search [dir] | feed [dir] | settles [dir] | bytes [dir] | rich [dir] | engine | lsm | driver | launch [dir] | tick | host | rows | device <pack> | deleted <pack> [dir] | dormant <pack> [dir] | revised <pack> [dir] | reopen <pack> | fan <pack> | auth <pack> | failover [dir] | carry <pack> [dir] | schedule <pack> | sign <pack> [dir] | fresh <pack> [dir] | typing <pack> [dir] | stand <pack> [dir] | watched <pack> [dir] | cleared [dir] | counter [dir] | masked <pack> [dir] | entered <pack> [dir] | meter"
            );
            ExitCode::FAILURE
        }
    }
}
