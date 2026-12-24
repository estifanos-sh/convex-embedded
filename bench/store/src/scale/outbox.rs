//! `outbox`: the outbox's crash discipline and growth (docs/spec/storage/outbox.md).
//!
//! - `torn tail`: `n` and `10n` unsynced calls a power cut kept after a lost one, then a call
//!   written over the lost one's place: a reopen reads none of them live (`Cut`).
//! - `grown`: `n` and `10n` round trips of a replicated write (its call, then its `settled`), a
//!   host's step after each: the writes that grow a file stay within one per reserve's worth of
//!   frame bytes appended and one per compaction, the appends landing in the zeros a step wrote
//!   ahead of them and compaction waiting for a reserve's worth of dead bytes (`Reserve`,
//!   `Compact`). Its truncates are printed beside them,
//!   and the times a file was asked its size, which no write makes: the count of a write that
//!   grows a file keeps the size its writes left.
//! - `fence`: one fence after a commit that wrote a row and a call, and one after an arena's
//!   order: one sync (on Apple, one flush of the device's cache) whatever files it orders
//!   (docs/spec/storage/durability.md, Fence).
//! - `durable` (F52): `n` and `10n` commits on a store in files: none syncs, the fence after them
//!   syncs once, and FULL commits sync once each; alone, the two interleaved, timed a commit
//!   (docs/spec/storage/durability.md, Commit).
//! - `full disk`: writes on a full disk until `n` and `10n` appends answered failure, each at the
//!   compaction it made due or at its own write: a reopen reads none of their calls live
//!   (`Withdrawn`).
//! - F6 to F13, `n` and `10n` calls each (F6 the instance a withdrawn settlement ends, the
//!   calls it leaves live the outbox trace's): `Order`, storage/migration.md Policy,
//!   sync/auth/partitions.yaml Clear (pushes the clear keeps queued land once; with none queued
//!   the carry queues the unsent calls, Unpushed), `Frozen` (an outbox of a later format empties
//!   with the store, nothing of it replayed), `Stale` across a clear, and a store whose disk fills answering its commits failure, serving on
//!   and reopening (`Withdrawn`: a commit's batch rides its outbox frame, so it is withdrawn whole).
//! - F63: 8 KiB rows committed `n` and `10n` a turn on a disk whose segment writes fail, each
//!   turn's maintenance stepped and owed as the core owes it: the failed payment surfaces as the
//!   turn's step failing `EMBEDDED_STORAGE`, and the same step failing again ends the store the
//!   next turn, so the commits it accepts are bounded; with space back after the first failure,
//!   the store serves on (`docs/spec/storage/maintenance.md`, Backpressure;
//!   `docs/spec/storage/end.md`, Failed). Alone as `unpaid`.
//! - F53: a close whose unit a full disk fails after `n` and `10n` rows: the handle stays fenced,
//!   a commit refused `EMBEDDED_CLOSED`; space back, it closes and a second close answers alike
//!   (`docs/spec/storage/close.md`, Target, Settled). Alone as `unclosed`.
//! - F54: `3n` and `30n` rows a page landed, a third naming a row whose push settled before its
//!   page answered, a third a row whose push is still queued and a third left as they landed,
//!   migrated: an index read by the id each names finds each
//!   (`docs/spec/storage/ids.md`, Settled, Reached). Alone as `named`.
//! - F55: `n` and `10n` kept rows whose partition `n` and `10n` replayed calls bound renames in,
//!   restored while the restore's own commits make a compaction due: every row written by that
//!   restore, none lost or left named (`Restored`). Alone as `relocated`.
//! - F80: `n` and `10n` local rows and `rejected` revisions, moved to the kept file, not yet moved or
//!   both, whose partition is cleared: a schema change and an emptying each bring back none, another
//!   partition's rows stand, and a power cut that tears the clear's commit loses none (`Kept`;
//!   `docs/spec/sync/auth/partitions.yaml`, Clear). Alone as `forgotten`.
//! - F81: `n` and `10n` files waiting to upload, and as many id pairs, in a store emptied while a
//!   compaction is due, with local rows for it to move and no kept run named: the restore writes
//!   every file back whole and every pair (`Kept`, `Compact`). Alone as `amid`.
//! - F56: a restore of `n` kept rows over several batches, `n` revisions and `n` kept files, each of its
//!   transactions failed once, a fresh store each, every failed step read again once as the
//!   carry owes it: the store stands, holds every row and file, and the restore reports each
//!   one written, so the carry owes replication for what landed (`Reconcile`, `Restored`).
//!   Alone as `faulted`.
//! - F77: a cleaning of the file arenas over `n` files and an open stage, each of its transactions
//!   and file operations failed once, a fresh store each: every file reads back whole, and the
//!   arenas hold what a cleaning no failure touched leaves (`storage/arenas.md`, Bounded, Untimed).
//!   Alone as `cleaned`.
//! - F57: `n` and `10n` live calls beside one settled 64 MiB call, the rows not held: the bytes
//!   appended while the region a reread begins runs stay within the live bytes it found or a
//!   reserve (`Compact`). Alone as `paced`.
//! - F58: `n` and `10n` commits of twice the log's backlog while a handed fence is out: no order
//!   of the log until it returns, and the freeze after it (`storage/maintenance.md`, Fenced).
//!   Runs with F3.
//! - F59: `n` and `10n` typing pairs appended while a handed fence of the outbox's file is out:
//!   no truncate of the outbox's files until it returns, and a region begins after it
//!   (`storage/maintenance.md`, Fenced). Runs with F3.
//! - F60: `2n` and `16n` rows deleted, then rows committed while a handed fence is out: no clear
//!   begins until it returns, whose merge would run without the live tombstones
//!   (`storage/maintenance.md`, Fenced). Runs with F3.
//! - F64: `n` and `10n` kept rows, half restored, the rest copied to the other kept file by a
//!   compaction and fenced, then the new file of calls' region rotted: the open reads the file the
//!   compaction left behind and every row it keeps, and still does after the next fence
//!   (`Current`, `Compact`).
//! - F62: `n` and `10n` calls, then a clean close or an end with none: the open after a clean
//!   close writes and syncs none of the outbox, and one after an end with none writes its current
//!   file once and syncs it (`storage/lifecycle.yaml`, Shut). Alone as `reopened`, timing both
//!   at 10k and 100k calls.
//! - F61: `n` and `10n` calls, one header copy torn, then a power cut at each write of the open's
//!   rewrite on a disk whose write in flight fails every sector it touches: none leaves the
//!   current file without a header copy that holds (`Rewritten`). Runs with F27.
//! - F14: `n` and `10n` local rows, `rejected` revisions and files awaiting upload, each held
//!   again after an emptying (`Kept`, `Restored`), each refused place shown by one notice
//!   (`docs/spec/mutations/revisions.yaml`, Refused); the carry's cost held linear, its peak flat;
//!   a name before its write is durable, a failed keep's or a refused row's restore, none.
//! - F15: the bytes of the kept files an open and a restore read with `n` and `10n` items kept
//!   in another partition: none (`Shelved`). Alone as `elsewhere`; F18 alone as `doubled`.
//! - F16: a file of 1 MiB and one of 10 MiB kept and restored whole, the larger's peak within a
//!   chunk of the smaller's, its allocations flat, and the bytes and writes of each file class.
//! - F17 to F24: `Kept`, `Restored`, `Renames`, `Compact`, `Withdrawn`, `Order`, `Append`, `Damaged`.
//! - F25-F30: a failed lay and a withdrawal (`Compact`), rewrites over damage and a scan of a run's
//!   rest (`Damaged`), `latest` after a rewrite and a failing disk (`Restored`), an uncarried name (`Stale`).
//! - F31: `n` and `10n` calls and kept rows sealed (`Key`, `Frame`): no plaintext in the four
//!   files, every call and row read back, none under another key, a flipped frame passed as rot
//!   (`Rot`) and every call after it read, a flipped header copy's tag no file; the bytes a
//!   record spans and the AEAD calls a write and a replay make, printed. F34: a move of `n` and
//!   `10n` kept rows failing at a read loses none (`Compact`). F37: two lays of one epoch a power
//!   cut mixed: no settled call read live (`Current`). F41-F43: review-wsealoutbox2's L3, N3 and L1.
//!   F45-F48, review-wsealoutbox3: a rewrite and a keep beside a damaged run join nothing to it
//!   (`Damaged`), a failed read of the current file of calls refuses no open and revives no
//!   settled call (`Current`, `Tail`), and a fence empties a retired kept file (`Compact`). All
//!   alone as `sealed`; F26's 256 round trips of a failing kept
//!   read alone as `unread` (`Renames`).
//! - F66: a parked call's run committed past a released and a resident index, then emptied: its
//!   images carried and no call left waiting (`Parked`). Alone as `parked`.
//! - F69: `n` and `10n` calls each scheduling a job its device then canceled or ran, then emptied:
//!   no job replayed in another state than it ended in (`Replay`). Alone as `scheduled`.
//! - F70: `n` and `10n` queued calls, then a call waiting at its barrier behind them, then a
//!   rotation, then emptied; and a parked call, then `n` and `10n` calls, then its run, then
//!   emptied: no queued call replayed behind the waiting or parked one; and a waiting call laid
//!   again still waiting: it keeps its place (`Named`, `Parked`). Alone as `placed`.
//! - F76: `n` and `10n` calls keeping the keyring entries and secret their runs signed, the
//!   process ended right after their commits, then emptied, replayed and settled: each queued
//!   push holds what its commit kept, and no settled call's item comes back (`Seals`). In `placed`.
//! - F74: `n` and `10n` calls made with the clock ahead, kept or rotated to a fresh writer, then
//!   emptied and replayed with the clock back: each replay at the time its commit's run read
//!   (`Claim`). In `placed`.
//! - F75: the same calls: a row inserted after their replay is created after every row they showed
//!   (`timestamps.yaml`, Creation). In `placed`.
//! - F78: a push that inserts a row of 10,000 and of 100,000 characters, and one that patches it in:
//!   the store files each character of an inserted row twice, in the row and in its push's image
//!   (`principles.yaml`, Cost), and of a patched one three times, its field in the set beside them
//!   (`sync/peers.yaml`, Effects). Alone as `once`.
//! - F79: `n` and `10n` rows inserted, patched and every other one deleted, each by an unsent push
//!   of its own, in a store of another layout: its open empties it, and its outbox gives back every
//!   call in order, its rows' images with it (`storage/layout.md`, Emptied). Alone as `relaid`.
//! - `corrupt`: a store found corrupt serves again after one emptied open, and one whose outbox
//!   is of another format opens emptied with nothing replayed (`Frozen`; `corrupt.rs`).
//! - `packed` (F51): `n` and `10n` batches of growing size, from empty to past a block's bound,
//!   packed behind themselves in one buffer as the outbox packs a batch (`Packer::pack_behind`)
//!   and by `Packer::pack` into a buffer of its own, each by one packer kept across the batches as
//!   the outbox keeps it: none packs to other bytes or unpacks to other entries (`Batch`).
use std::process::ExitCode;

use super::store::{
    Carry, Ended, Unpaid, Wrote, carry_failing, cleaned as probe_cleaned, cleared as probe_cleared,
    cut as probe_cut, cut_held as probe_cut_held, cut_sent as probe_cut_sent,
    doubled as probe_doubled, doubled_full as probe_doubled_full, elsewhere as probe_elsewhere,
    emptied as probe_emptied, expired as probe_expired, expired_rot as probe_expired_rot,
    faulted as probe_faulted, filed as probe_filed, filed_once as probe_filed_once,
    foreign as probe_foreign, overtaken as probe_overtaken, parked as probe_parked,
    reforwarded as probe_reforwarded, regated as probe_regated, relocated as probe_relocated,
    replicas as probe_replicas, retimed as probe_retimed, retyping as probe_retyping,
    revived as probe_revived, rotated as probe_rotated, rotted as probe_rotted,
    runtimes as probe_runtimes, scheduled as probe_scheduled, sealed as probe_sealed,
    stranded as probe_stranded, uncarried as probe_uncarried, unheaded as probe_unheaded,
    unkept as probe_unkept, unpaid as probe_unpaid, unwritten as probe_unwritten,
    wiped as probe_wiped,
};

/// docs/spec/storage/layout.md, Emptied; docs/spec/sync/upgrade.yaml, Carried
fn relaid(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        super::store::relaid(&dir, n).map_err(fail)?,
        super::store::relaid(&dir, 10 * n).map_err(fail)?,
    );
    let mut pass = each(
        "F79",
        "outbox beside a store of another layout: the open serves, the store emptied",
        (small.emptied, large.emptied),
    );
    pass &= super::none(
        "F79",
        "outbox beside a store of another layout, emptied: unsent calls lost, extra or out of order",
        "calls",
        n as u64,
        small.calls,
        large.calls,
    );
    pass &= super::none(
        "F79",
        "outbox beside a store of another layout, emptied and replayed: pushes queued again otherwise than their commits queued them",
        "calls",
        n as u64,
        small.writes,
        large.writes,
    );
    Ok(pass)
}

/// docs/spec/principles.yaml, Cost; docs/spec/sync/peers.yaml, Effects
fn once() -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let (n, m) = (10_000_u64, 100_000_u64);
    let count = |count: u64| f64::from(u32::try_from(count).unwrap_or(u32::MAX));
    let mut pass = true;
    for (wrote, copies) in [(Wrote::Inserted, 2), (Wrote::Patched, 3)] {
        let filed = |chars: u64| {
            let length = usize::try_from(chars).map_err(|error| error.to_string())?;
            let bytes = probe_filed_once(&dir, length, wrote).map_err(|error| error.to_string())?;
            println!(
                "F78 {} of {chars} characters: {bytes} bytes filed",
                wrote.name()
            );
            Ok::<_, String>(bytes)
        };
        filed(100)?;
        let (small, large) = (filed(n)?, filed(m)?);
        let grown = count(large - small) / count(m - n);
        let held = grown.round() <= f64::from(copies);
        println!(
            "{}",
            super::gate(
                "F78",
                &format!(
                    "a push's {}: copies of each character the store files",
                    wrote.name()
                ),
                "bytes a character",
                (n, m),
                (
                    format!("{:.2}", count(small) / count(n)),
                    format!("{grown:.2}")
                ),
                &format!("<= {copies}"),
                held,
            )
        );
        pass &= held;
    }
    Ok(pass)
}

/// docs/spec/sync/pages.yaml, Rejected
fn unheaded(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    Ok(whole(
        "F65",
        "a refused delete of a row whose applied insert no answer named: rows shown as inserted",
        "rows",
        n as u64,
        (
            probe_unheaded(&dir, n).map_err(fail)?,
            probe_unheaded(&dir, 10 * n).map_err(fail)?,
        ),
    ))
}

fn grown(n: usize) -> Result<bool, String> {
    let (small, large) = (
        crate::probe::grown(n).map_err(|error| error.to_string())?,
        crate::probe::grown(10 * n).map_err(|error| error.to_string())?,
    );
    let rounds = (n as u64, 10 * n as u64);
    let law = |grown: &crate::probe::Grown| {
        grown.appended / storage::outbox::RESERVE as u64 + grown.compactions + 1
    };
    let pass = small.extends <= law(&small) && large.extends <= law(&large);
    println!(
        "{}",
        super::gate(
            "F2",
            &format!(
                "outbox extends ({} and {} KiB appended, {} and {} compactions)",
                small.appended / 1024,
                large.appended / 1024,
                small.compactions,
                large.compactions
            ),
            "writes past the end",
            rounds,
            (small.extends, large.extends),
            &format!(
                "<= 1 per 64 KiB appended + 1 per compaction + 1 ({} and {})",
                law(&small),
                law(&large)
            ),
            pass
        )
    );
    Ok(super::flat(
        "F2",
        "outbox file size asks",
        "asks",
        rounds.0,
        small.sizes,
        large.sizes,
    ) && pass)
}

/// docs/spec/storage/outbox.md, Compact: F57, a region begun after a reread over a count that read
/// far above the live bytes paces over the live bytes the reread found.
fn paced(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let large = 64 * 1024 * 1024;
    let (small, big) = (
        crate::probe::paced(n, large).map_err(fail)?,
        crate::probe::paced(10 * n, large).map_err(fail)?,
    );
    let room = |live: u64| live.max(storage::outbox::RESERVE as u64);
    let pass = small.0 <= room(small.1) && big.0 <= room(big.1);
    println!(
        "{}",
        super::gate(
            "F57",
            &format!(
                "outbox bytes appended while a region runs over a count read 64 MiB high ({} and {} live)",
                small.1, big.1
            ),
            "bytes",
            (n as u64, 10 * n as u64),
            (small.0, big.0),
            "<= the live bytes or a reserve",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/storage/maintenance.md, Fenced: F59, typing pairs appended while a handed fence of the
/// outbox's file is out begin no compaction region, whose emptying of the other file would wait
/// behind that sync, and one begins once it returned.
fn emptied(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::emptied(n).map_err(fail)?,
        crate::probe::emptied(10 * n).map_err(fail)?,
    );
    let pass = small.0 == 0 && large.0 == 0 && small.1 > 0 && large.1 > 0;
    println!(
        "{}",
        super::gate(
            "F59",
            &format!(
                "outbox truncates while a handed fence is out ({} and {} once it returned)",
                small.1, large.1
            ),
            "truncates",
            (n as u64, 10 * n as u64),
            (small.0, large.0),
            "= 0, and > 0 once it returned",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/storage/maintenance.md, Fenced: F58, commits that put the log past its backlog while a
/// handed fence is out take no order of the log, and the freeze runs once it returned.
fn drained(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::drained(n).map_err(fail)?,
        crate::probe::drained(10 * n).map_err(fail)?,
    );
    let pass = small.0 == 0 && large.0 == 0 && small.1 > 0 && large.1 > 0;
    println!(
        "{}",
        super::gate(
            "F58",
            &format!(
                "outbox orders of the log while a handed fence is out ({} and {} once it returned)",
                small.1, large.1
            ),
            "orders",
            (n as u64, 10 * n as u64),
            (small.0, large.0),
            "= 0, and > 0 once it returned",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/storage/maintenance.md, Fenced: F60, deletions owed a clear while a handed fence is out
/// begin none, which would be called without the live tombstones frozen and merge segments that
/// reclaim nothing of them.
fn uncleared(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::cleared(n).map_err(fail)?,
        crate::probe::cleared(8 * n).map_err(fail)?,
    );
    let pass = small.0 == 0 && large.0 == 0;
    println!(
        "{}",
        super::gate(
            "F60",
            &format!(
                "clears begun while a handed fence is out ({} and {} merges planned)",
                small.1, large.1
            ),
            "clears",
            (n as u64, 8 * n as u64),
            (small.0, large.0),
            "= 0",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/storage/maintenance.md, Unit: a fence whose completion made the outbox's
/// compaction due says the store owes another turn as its take returns, so a turn that had answered
/// idle before it takes the fence asks for the next instead.
fn exposed() -> Result<bool, String> {
    let (due, owes) = crate::probe::exposed().map_err(|error| error.to_string())?;
    let pass = due && owes;
    println!(
        "{}",
        super::gate(
            "Unit",
            &format!("a fence's take that left the compaction due (due {due}) owes a turn"),
            "takes",
            (1, 1),
            (u64::from(!owes), u64::from(!owes)),
            "= 0",
            pass
        )
    );
    Ok(pass)
}

fn fenced() -> Result<bool, String> {
    let mut pass = true;
    for (ordered, name) in [(false, "fence"), (true, "fence after an arena's order")] {
        let (syncs, orders) = crate::probe::fenced(ordered).map_err(|error| error.to_string())?;
        let held = syncs == 1;
        println!(
            "{}",
            super::gate(
                "F3",
                &format!("{name}: syncs ({orders} orders)"),
                "syncs",
                (1, 1),
                (syncs, syncs),
                "= 1",
                held
            )
        );
        pass &= held;
    }
    Ok(emptied(1_000)? && drained(8)? && uncleared(16)? && exposed()? && pass)
}

/// F52: `n` and `10n` commits on a store in files, each a row and a call with a host's step
/// after it, then one fence (docs/spec/storage/durability.md, Commit): the commits sync none,
/// whatever the host's sync is (`flush()` on OPFS, `F_FULLFSYNC` on Apple, `fdatasync`
/// elsewhere), the fence syncs once; every commit FULL syncs once each. Then `rounds` of the two
/// interleaved at `n` commits, their wall a commit printed beside them.
fn durable(n: usize, rounds: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness").join("durable");
    let run = |commits: usize, full: bool| -> Result<(crate::probe::Committed, u128), String> {
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let path = dir.join("store").to_string_lossy().into_owned();
        let began = std::time::Instant::now();
        let counted =
            crate::probe::committed(&path, commits, full).map_err(|error| error.to_string())?;
        Ok((counted, began.elapsed().as_nanos()))
    };
    let (normal, normal_large) = (run(n, false)?.0, run(10 * n, false)?.0);
    let (full, full_large) = (run(n, true)?.0, run(10 * n, true)?.0);
    let mut pass = super::none(
        "F52",
        &format!(
            "commits, then a host step each: syncs ({} and {} orders; steps {} and {} syncs, {} and {} orders)",
            normal.commits.orders,
            normal_large.commits.orders,
            normal.steps.syncs,
            normal_large.steps.syncs,
            normal.steps.orders,
            normal_large.steps.orders
        ),
        "syncs",
        n as u64,
        normal.commits.syncs,
        normal_large.commits.syncs,
    );
    pass &= super::one(
        "F52",
        &format!(
            "fence after the commits: syncs ({} and {} orders)",
            normal.fence.orders, normal_large.fence.orders
        ),
        "syncs",
        n as u64,
        normal.fence.syncs,
        normal_large.fence.syncs,
    );
    pass &= whole(
        "F52",
        &format!(
            "commits FULL: syncs ({} and {} orders)",
            full.commits.orders, full_large.commits.orders
        ),
        "syncs",
        n as u64,
        (full.commits.syncs, full_large.commits.syncs),
    );
    if rounds == 0 {
        return Ok(pass);
    }
    let (mut normal_nanos, mut full_nanos) = (Vec::new(), Vec::new());
    for _ in 0..rounds {
        normal_nanos.push(run(n, false)?.1);
        full_nanos.push(run(n, true)?.1);
    }
    let median = |nanos: &mut Vec<u128>| {
        nanos.sort_unstable();
        nanos.get(nanos.len() / 2).copied().unwrap_or_default() / n as u128
    };
    let (spread_normal, spread_full) = (
        format!(
            "{:?}",
            normal_nanos
                .iter()
                .map(|at| at / n as u128)
                .collect::<Vec<_>>()
        ),
        format!(
            "{:?}",
            full_nanos
                .iter()
                .map(|at| at / n as u128)
                .collect::<Vec<_>>()
        ),
    );
    let (normal_median, full_median) = (median(&mut normal_nanos), median(&mut full_nanos));
    let tenths = full_median * 10 / normal_median.max(1);
    println!(
        "durable: {rounds} rounds of {n} commits interleaved, ns a commit with its step and the closing fence: NORMAL median {normal_median} {spread_normal}, FULL median {full_median} {spread_full}, ratio {}.{}",
        tenths / 10,
        tenths % 10
    );
    std::fs::remove_dir_all(&dir).ok();
    Ok(pass)
}

fn whole(item: &str, name: &str, unit: &str, n: u64, (small, large): (u64, u64)) -> bool {
    let pass = (small, large) == (n, 10 * n);
    println!(
        "{}",
        super::gate(item, name, unit, (n, 10 * n), (small, large), "= n", pass)
    );
    pass
}

fn each(item: &str, name: &str, (small, large): (bool, bool)) -> bool {
    let pass = small && large;
    println!(
        "{}",
        super::gate(item, name, "runs", (1, 10), (small, large), "= true", pass)
    );
    pass
}

fn full(n: usize) -> Result<bool, String> {
    let mut pass = true;
    for (grow, name) in [(false, "at its compaction"), (true, "at its write")] {
        let small = crate::probe::refused(n, grow).map_err(|error| error.to_string())?;
        let large = crate::probe::refused(10 * n, grow).map_err(|error| error.to_string())?;
        pass &= super::none(
            "F5",
            &format!("outbox full disk, {name}: failed calls live at reopen"),
            "calls",
            n as u64,
            small.1 as u64,
            large.1 as u64,
        );
    }
    Ok(pass)
}

/// Whether its calls stay live is this gate's (an answer
/// refused on a disk refusing every write leaves its call in the next open's queue).
/// docs/spec/storage/end.md, Sync: F67, a failed sync whose calls the disk rotted one of in the
/// middle, past a maintenance piece's writeback start, is answered mixed by the reopened store's
/// scan, which reads the frames before and after it whole.
fn gapped(n: usize) -> Result<bool, String> {
    let read = |calls: usize| {
        crate::probe::gapped(calls)
            .map(|read| read == storage::Survived::Mixed)
            .map_err(|error| error.to_string())
    };
    Ok(each(
        "F67",
        "a failed sync's rotted middle call is read mixed",
        (read(n)?, read(10 * n)?),
    ))
}

/// docs/spec/storage/end.md, Sync; docs/spec/storage/durability.md, Asked: F68, a failed sync's
/// calls are read whole past a rot in a call an asked fence synced before them, and mixed past a
/// rot in one laid after that fence was handed.
fn handed(n: usize) -> Result<bool, String> {
    let read = |calls: usize, fenced: bool| {
        crate::probe::handed(calls, fenced).map_err(|error| error.to_string())
    };
    let held = |calls: usize| -> Result<bool, String> {
        Ok(read(calls, true)? == storage::Survived::Whole
            && read(calls, false)? == storage::Survived::Mixed)
    };
    Ok(each(
        "F68",
        "a failed sync reads past a fenced call's rot whole, an unfenced one's mixed",
        (held(n)?, held(10 * n)?),
    ))
}

/// docs/spec/storage/end.md, Sync: F71, a failed sync whose calls follow a compaction into a new
/// epoch, the new file's region rotted so the reopened store reads the file before it, which still
/// holds the calls compacted: the scan proves no loss across epochs, so it answers mixed.
fn crossed(n: usize) -> Result<bool, String> {
    let read = |calls: usize| {
        crate::probe::crossed(calls)
            .map(|(read, first)| read == storage::Survived::Mixed && first == calls)
            .map_err(|error| error.to_string())
    };
    Ok(each(
        "F71",
        "a failed sync past a compaction whose region rotted is read mixed",
        (read(n)?, read(10 * n)?),
    ))
}

/// docs/spec/storage/outbox.md, Rot: F72, a reread of a file whose every other frame rotted
/// looks up each rotted frame the open passed at a cost logarithmic in their number.
fn alternating(r: usize) -> Result<bool, String> {
    let read = |rotted: usize| crate::probe::alternating(rotted).map_err(|error| error.to_string());
    Ok(super::linear(
        "F72",
        "outbox reread over alternating rotted frames: lookups",
        "lookups",
        r as u64,
        read(r)?,
        read(10 * r)?,
    ))
}

/// docs/spec/storage/end.md, Sync, and docs/spec/storage/outbox.md, Rot: F67, F68, F71 and F72.
fn unsure(n: usize) -> Result<bool, String> {
    Ok(gapped(n)? & handed(n)? & crossed(n)? & alternating(100)?)
}

fn withdrawn(n: usize) -> Result<bool, String> {
    let small = crate::probe::withdrawn(n).map_err(|error| error.to_string())?;
    let large = crate::probe::withdrawn(10 * n).map_err(|error| error.to_string())?;
    Ok(each(
        "F6",
        "outbox withdrawn settlement: instance ended",
        (small.1, large.1),
    ))
}

/// docs/spec/storage/close.md, Target, Settled: a close unit a full disk fails leaves the handle
/// fenced, every commit refused `EMBEDDED_CLOSED`, not closed nor ended; space back, the close
/// goes on to its end and a second close answers as the first.
fn unclosed(n: usize) -> Result<bool, String> {
    let held = |rows: usize| -> Result<bool, String> {
        let unclosed = crate::probe::unclosed(rows).map_err(|error| error.to_string())?;
        println!(
            "F53 close cut short at {rows} rows: unit {}, commit {}, fenced {}, closed {}, again {}",
            unclosed.failed.unwrap_or("none"),
            unclosed.refused.unwrap_or("none"),
            unclosed.fenced,
            unclosed.closed,
            unclosed.again
        );
        Ok(unclosed.failed.is_some()
            && unclosed.refused == Some("EMBEDDED_CLOSED")
            && unclosed.fenced
            && unclosed.closed
            && unclosed.again)
    };
    Ok(each(
        "F53",
        "close cut short by a full disk: fenced, then closed",
        (held(n)?, held(10 * n)?),
    ))
}

/// docs/spec/storage/lifecycle.yaml, Shut: the open after a clean close writes and syncs none
/// of the outbox; the open after an end with no close writes its current file once and syncs it.
/// `rounds` > 0 times both, interleaved, at `n` and `10n` calls of a KiB.
fn reopened(n: usize, rounds: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness").join("reopened");
    let run = |calls: usize, closed: bool| -> Result<(crate::probe::Reopened, u128), String> {
        let fail = |error: storage::StorageError| error.to_string();
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let path = dir.join("store").to_string_lossy().into_owned();
        crate::probe::shut(&path, calls, closed).map_err(fail)?;
        let began = std::time::Instant::now();
        let reopened = crate::probe::reopened(&path).map_err(fail)?;
        Ok((reopened, began.elapsed().as_nanos()))
    };
    let (closed, closed_large) = (run(n, true)?.0, run(10 * n, true)?.0);
    let (ended, ended_large) = (run(n, false)?.0, run(10 * n, false)?.0);
    let mut pass = super::none(
        "F62",
        "reopen after a clean close: outbox bytes written",
        "bytes",
        n as u64,
        closed.written,
        closed_large.written,
    );
    pass &= super::none(
        "F62",
        "reopen after a clean close: outbox syncs",
        "syncs",
        n as u64,
        closed.syncs,
        closed_large.syncs,
    );
    pass &= each(
        "F62",
        "reopen after an end with no close: the current file written once and synced",
        (
            ended.written > ended.size / 2 && ended.syncs == 1,
            ended_large.written > ended_large.size / 2 && ended_large.syncs == 1,
        ),
    );
    for _ in 0..rounds {
        for calls in [n, 10 * n] {
            let ((closed, closed_nanos), (ended, ended_nanos)) =
                (run(calls, true)?, run(calls, false)?);
            println!(
                "reopened: {calls} calls, file {} bytes: closed open {closed_nanos} ns, {} bytes written, {} syncs; unclosed open {ended_nanos} ns, {} bytes written, {} syncs",
                closed.size, closed.written, closed.syncs, ended.written, ended.syncs
            );
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    Ok(pass)
}

fn filled(n: usize) -> Result<bool, String> {
    let small = crate::probe::filled(n).map_err(|error| error.to_string())?;
    let large = crate::probe::filled(10 * n).map_err(|error| error.to_string())?;
    let item = "F13";
    let serving = |filled: &crate::probe::Filled| filled.answered.1 > 0 && !filled.ended;
    let mut pass = each(
        item,
        "store on a full disk: commits answered failure, the instance serving on",
        (serving(&small), serving(&large)),
    );
    for (name, small, large) in [
        ("succeeded writes lost", small.lost, large.lost),
        ("failed writes kept", small.doubled, large.doubled),
        ("indeterminate writes split", small.split, large.split),
    ] {
        pass &= super::none(
            item,
            &format!("store on a full disk, space back: {name}"),
            "calls",
            n as u64,
            small as u64,
            large as u64,
        );
    }
    let dir = std::env::temp_dir().join("device-harness");
    let (small, large) = (
        probe_unwritten(&dir, n).map_err(|error| error.to_string())?,
        probe_unwritten(&dir, 10 * n).map_err(|error| error.to_string())?,
    );
    for unwritten in [&small, &large] {
        println!(
            "F13 a mutation a full disk refused: answered {} {}, ended {}, later call {}",
            unwritten.code.unwrap_or("none"),
            unwritten.refusal.unwrap_or("none"),
            unwritten.ended,
            unwritten.later
        );
    }
    let answered = |unwritten: &super::store::Unwritten| {
        unwritten.code == Some("EMBEDDED_STORAGE")
            && unwritten.refusal == Some("full")
            && !unwritten.ended
            && unwritten.later
    };
    pass &= each(
        item,
        "a mutation a full disk refused: answered EMBEDDED_STORAGE full at its call, the instance serving on",
        (answered(&small), answered(&large)),
    );
    pass &= super::none(
        item,
        "a mutation a full disk refused: rows and queued calls it left",
        "items",
        n as u64,
        small.rows + small.queued,
        large.rows + large.queued,
    );
    Ok(pass)
}

fn unpaid(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let run = |per: usize, mended: bool| -> Result<Unpaid, String> {
        let unpaid =
            probe_unpaid(&dir, per, 8 * 1024 / per, mended).map_err(|error| error.to_string())?;
        println!(
            "F63 unpaid at {per} a turn{}: first failed step turn {} after {} commits, owner's end turn {}, {} commits accepted, memtable {} bytes, log {} bytes, step {}, store ended {}",
            if mended { ", mended" } else { "" },
            unpaid
                .failed
                .map_or_else(|| "none".to_owned(), |failed| failed.0.to_string()),
            unpaid.failed.map_or(0, |failed| failed.1),
            unpaid
                .ended
                .map_or_else(|| "none".to_owned(), |ended| ended.to_string()),
            unpaid.accepted,
            unpaid.memtable,
            unpaid.log,
            unpaid.code.unwrap_or("none"),
            unpaid.store_ended
        );
        Ok(unpaid)
    };
    let ends = |per: usize| -> Result<bool, String> {
        let unpaid = run(per, false)?;
        Ok(matches!(
            (unpaid.failed, unpaid.ended),
            (Some((failed, _)), Some(ended)) if ended <= failed + 1
        ) && unpaid.code == Some("EMBEDDED_STORAGE"))
    };
    let serves = |per: usize| -> Result<bool, String> {
        let unpaid = run(per, true)?;
        Ok(unpaid.failed.is_some() && unpaid.ended.is_none() && !unpaid.store_ended)
    };
    Ok(each(
        "F63",
        "failed maintenance payment on a full disk: the store ends within a turn",
        (ends(n)?, ends(10 * n)?),
    ) & each(
        "F63",
        "failed maintenance payment, space back: the store serves on",
        (serves(n)?, serves(10 * n)?),
    ))
}

fn cut_held(dir: &std::path::Path, n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        probe_cut_held(dir, n, false).map_err(fail)?,
        probe_cut_held(dir, 10 * n, false).map_err(fail)?,
    );
    let placed = (
        probe_cut_held(dir, n, true).map_err(fail)?,
        probe_cut_held(dir, 10 * n, true).map_err(fail)?,
    );
    Ok(whole(
        "F8",
        "outbox migration cut over, placed on the device: held records the cut calls wrote",
        "records",
        n as u64,
        (placed.0.0, placed.1.0),
    ) & whole(
        "F8",
        "outbox migration cut over: held records the cut calls wrote",
        "records",
        n as u64,
        (small.0, large.0),
    ) & super::none(
        "F8",
        "outbox migration cut over: held records of cut calls left in their fields",
        "records",
        n as u64,
        small.1,
        large.1,
    ) & cut_sent(dir, n)?)
}

/// storage/migration.md, Policy: the cut calls had sent their held records, and the target holds
/// their field no more as replicated text.
fn cut_sent(dir: &std::path::Path, n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let mut pass = true;
    for (placed, how) in [
        (false, "field dropped"),
        (true, "table placed on the device"),
    ] {
        pass &= super::none(
            "F8",
            &format!("outbox migration cut sent records over, {how}, reopened: held records left"),
            "records",
            n as u64,
            probe_cut_sent(dir, n, placed).map_err(fail)?,
            probe_cut_sent(dir, 10 * n, placed).map_err(fail)?,
        );
    }
    Ok(pass)
}

/// docs/spec/sync/auth/partitions.yaml, Clear: a clear with pushes queued keeps them, so they go
/// under the kept replica and land once; a clear of a partition with nothing queued leaves its
/// unsent calls to the carry (Unpushed).
fn cleared(dir: &std::path::Path, n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        probe_cleared(dir, n).map_err(fail)?,
        probe_cleared(dir, 10 * n).map_err(fail)?,
    );
    let mut pass = whole(
        "F9",
        "outbox partition cleared, pushes queued: pushes kept queued",
        "calls",
        n as u64,
        (small.queued, large.queued),
    );
    pass &= super::none(
        "F9",
        "outbox partition cleared, pushes queued: calls queued again besides",
        "calls",
        n as u64,
        small.requeued,
        large.requeued,
    );
    pass &= super::none(
        "F9",
        "outbox partition cleared, pushes queued, answered, reopened: calls owed again",
        "calls",
        n as u64,
        small.left,
        large.left,
    );
    pass &= whole(
        "F9",
        "outbox partition cleared, its queue emptied: unsent calls queued again",
        "calls",
        n as u64,
        (small.unpushed, large.unpushed),
    );
    let (small, large) = (
        probe_wiped(dir, n).map_err(fail)?,
        probe_wiped(dir, 10 * n).map_err(fail)?,
    );
    pass &= whole(
        "F12",
        "outbox settled frame lost, clear kept before its carry: pushes kept queued",
        "calls",
        n as u64,
        (small.1, large.1),
    );
    pass &= super::none(
        "F12",
        "outbox settled frame lost, clear kept before its carry: calls queued again besides",
        "calls",
        n as u64,
        small.0,
        large.0,
    );
    pass &= super::none(
        "F12",
        "outbox settled frame lost, clear kept before its carry, answered, reopened: calls owed again",
        "calls",
        n as u64,
        small.2,
        large.2,
    );
    Ok(pass)
}

fn store(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        probe_cut(&dir, n).map_err(fail)?,
        probe_cut(&dir, 10 * n).map_err(fail)?,
    );
    let mut pass = whole(
        "F8",
        "outbox migration failed past its policy, store emptied: cut calls queued again",
        "calls",
        n as u64,
        (small.0, large.0),
    );
    pass &= super::none(
        "F8",
        "outbox migration cut over: cut calls queued again",
        "calls",
        n as u64,
        small.1,
        large.1,
    );
    pass &= super::none(
        "F8",
        "outbox migration cut over, store emptied: cut calls queued again",
        "calls",
        n as u64,
        small.2,
        large.2,
    );
    pass &= cut_held(&dir, n)?;
    pass &= cleared(&dir, n)?;
    pass &= whole(
        "F12",
        "outbox settled frame lost, another partition waiting past an emptying: unsent calls queued again",
        "calls",
        n as u64,
        (
            probe_stranded(&dir, n).map_err(fail)?,
            probe_stranded(&dir, 10 * n).map_err(fail)?,
        ),
    );
    let (small, large) = (
        probe_foreign(&dir, n).map_err(fail)?,
        probe_foreign(&dir, 10 * n).map_err(fail)?,
    );
    pass &= each(
        "F11",
        "outbox of a later format: the open serves, the store emptied",
        (small.0, large.0),
    );
    pass &= super::none(
        "F11",
        "outbox of a later format: calls the emptied store replayed",
        "calls",
        n as u64,
        small.1,
        large.1,
    );
    Ok(pass)
}

fn written(carry: &Carry) -> (u64, u64) {
    carry.written.iter().fold((0, 0), |(bytes, writes), class| {
        (bytes + class.bytes, writes + class.writes)
    })
}

fn cost(step: &str, held: u64, at: &Carry, at_m: &Carry) -> bool {
    let mut pass = true;
    let (small_written, large_written) = (written(at), written(at_m));
    pass &= super::linear(
        "F14",
        &format!("outbox {step}: bytes written"),
        "bytes",
        held,
        small_written.0,
        large_written.0,
    );
    pass &= super::linear(
        "F14",
        &format!("outbox {step}: writes"),
        "writes",
        held,
        small_written.1,
        large_written.1,
    );
    pass &= super::linear(
        "F14",
        &format!("outbox {step}: allocations"),
        "allocations",
        held,
        at.blocks,
        at_m.blocks,
    );
    pass &= super::flat(
        "F14",
        &format!("outbox {step}: peak"),
        "bytes",
        held,
        at.peak,
        at_m.peak,
    );
    pass
}

/// A gate of an emptied store, by its name and the count it reads.
type Read = (&'static str, fn(&super::store::Emptied) -> u64);

fn carry(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        probe_emptied(&dir, n).map_err(fail)?,
        probe_emptied(&dir, 10 * n).map_err(fail)?,
    );
    let held = n as u64;
    let mut pass = true;
    let gates: [Read; 6] = [
        ("local rows held again", |at| at.rows),
        ("rejected revisions held again", |at| at.refusals.held),
        ("files awaiting upload held again", |at| at.files),
        ("files held again with their bytes whole", |at| at.bytes),
        ("files kept", |at| at.kept),
        ("rows and files restored", |at| at.restored / 3),
    ];
    for (name, count) in gates {
        let counts = (count(&small), count(&large));
        let name = format!("outbox emptied: {name}");
        pass &= whole("F14", &name, "items", held, counts);
    }
    let gates: [Read; 3] = [
        (
            "emptied: places of a rejected revision not shown by one notice of the newest",
            |at| at.refusals.misshown,
        ),
        ("restored twice: rows and files the second restores", |at| {
            at.again
        }),
        (
            "restored: items named before a sync made their writes durable",
            |at| at.ahead,
        ),
    ];
    for (name, count) in gates {
        let (at, at_m) = (count(&small), count(&large));
        let name = format!("outbox {name}");
        pass &= super::none("F14", &name, "items", held, at, at_m);
    }
    let file = super::store::KEPT_FILE;
    let read = small.opened < file && large.opened < file;
    println!(
        "{}",
        super::gate(
            "F14",
            "outbox open after a restore: bytes read",
            "bytes",
            (held, 10 * held),
            (small.opened, large.opened),
            "< the kept file",
            read
        )
    );
    pass &= read;
    pass &= cost("keep", held, &small.keep, &large.keep);
    pass &= cost("restore", held, &small.restore, &large.restore);
    let (small, large) = (
        probe_unkept(&dir, n).map_err(fail)?,
        probe_unkept(&dir, 10 * n).map_err(fail)?,
    );
    pass &= each(
        "F14",
        "outbox keep on a full disk: refused",
        (small.0, large.0),
    );
    pass &= super::none(
        "F14",
        "outbox keep on a full disk: rows deleted after it held again",
        "rows",
        held,
        small.1,
        large.1,
    );
    pass &= super::none(
        "F14",
        "outbox restore after a retyping deploy: rows the schema refuses written",
        "rows",
        held,
        probe_retyping(&dir, n).map_err(fail)?,
        probe_retyping(&dir, 10 * n).map_err(fail)?,
    );
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Shelved: the kept bytes an open and a restore read with `n` and
/// `10n` items kept in another partition.
fn elsewhere(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        probe_elsewhere(&dir, n).map_err(fail)?,
        probe_elsewhere(&dir, 10 * n).map_err(fail)?,
    );
    let apart = small == 0 && large == 0;
    println!(
        "{}",
        super::gate(
            "F15",
            "outbox open and restore in another partition: kept bytes read",
            "bytes",
            (n as u64, 10 * n as u64),
            (small, large),
            "none",
            apart
        )
    );
    Ok(apart)
}

/// docs/spec/storage/outbox.md, Kept, Restored: a file of 1 MiB and one of 10 MiB kept and
/// restored, each holding no more than a chunk more at the larger.
fn filed() -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let chunk = 1 << 20;
    let (small, large) = (
        probe_filed(&dir, chunk).map_err(fail)?,
        probe_filed(&dir, 10 * chunk).map_err(fail)?,
    );
    let sizes = (chunk as u64, 10 * chunk as u64);
    let mut pass = each(
        "F16",
        "outbox file kept and restored whole",
        (small.2, large.2),
    );
    for (step, at, at_m) in [
        ("keep", &small.0, &large.0),
        ("restore", &small.1, &large.1),
    ] {
        let held = at_m.peak <= at.peak + chunk as u64;
        println!(
            "{}",
            super::gate(
                "F16",
                &format!("outbox file {step}: peak"),
                "bytes",
                sizes,
                (at.peak, at_m.peak),
                "< 1 MiB more",
                held
            )
        );
        pass &= held;
        pass &= super::flat(
            "F16",
            &format!("outbox file {step}: allocations"),
            "allocations",
            sizes.0,
            at.blocks,
            at_m.blocks,
        );
    }
    Ok(pass)
}

fn cuts(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::cuts(n).map_err(fail)?,
        crate::probe::cuts(10 * n).map_err(fail)?,
    );
    Ok(held_cuts(
        n,
        &[
            ("items a returned keep kept lost", small.lost, large.lost),
            (
                "items a returned restore took out named again",
                small.twice,
                large.twice,
            ),
            (
                "opens refused or items not reading, no header damaged",
                small.unreadable,
                large.unreadable,
            ),
            (
                "rows reading an id a durable rename replaced",
                small.stale,
                large.stale,
            ),
            ("calls a returned fence held lost", small.calls, large.calls),
            (
                "calls answered a failure live",
                small.refused,
                large.refused,
            ),
            (
                "opens refused under both copies of a header bad",
                small.damaged_refused,
                large.damaged_refused,
            ),
            (
                "opens refused under one bad copy",
                small.copy_refused,
                large.copy_refused,
            ),
            (
                "items one bad copy leaves unreached",
                small.copy_lost,
                large.copy_lost,
            ),
            (
                "items one bad copy names that do not read",
                small.copy_items,
                large.copy_items,
            ),
            (
                "items one bad copy names again after a restore",
                small.copy_twice,
                large.copy_twice,
            ),
            (
                "bytes the kept files hold with nothing kept, after the compaction that follows",
                small.left,
                large.left,
            ),
        ],
    ))
}

/// docs/spec/storage/outbox.md, Restored: F55, a restore whose own commits make a compaction due
/// over its renamed partition.
fn relocated(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        probe_relocated(&dir, n).map_err(fail)?,
        probe_relocated(&dir, 10 * n).map_err(fail)?,
    );
    let mut pass = whole(
        "F55",
        "outbox a restore its compaction would relocate: rows the restore wrote",
        "rows",
        n as u64,
        (small.restored, large.restored),
    );
    pass &= super::none(
        "F55",
        "outbox a restore its compaction would relocate: kept rows lost",
        "rows",
        n as u64,
        small.lost,
        large.lost,
    );
    pass &= super::none(
        "F55",
        "outbox a restore its compaction would relocate: rows named again",
        "rows",
        n as u64,
        small.twice,
        large.twice,
    );
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Kept; docs/spec/sync/auth/partitions.yaml, Clear: F80, a partition
/// cleared, then each restore that could write its rows back.
fn forgotten(n: usize) -> Result<bool, String> {
    use super::store::Laid;
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let mut pass = true;
    for (laid, lie) in [
        (Laid::Records, "not yet moved to the kept file"),
        (Laid::Runs, "moved to the kept file"),
        (Laid::Both, "moved to the kept file and written again since"),
    ] {
        let small = super::store::forgotten(&dir, n, laid).map_err(fail)?;
        let large = super::store::forgotten(&dir, 10 * n, laid).map_err(fail)?;
        for (what, small, large) in [
            (
                "rows and refused writes a schema change brings back",
                small.upgraded,
                large.upgraded,
            ),
            (
                "rows and refused writes an emptying brings back",
                small.emptied,
                large.emptied,
            ),
            (
                "another account's rows lost with them",
                small.others,
                large.others,
            ),
            (
                "rows lost by a power cut that tears the clear's commit",
                small.torn,
                large.torn,
            ),
        ] {
            pass &= super::none(
                "F80",
                &format!("outbox a cleared account's kept items, {lie}: {what}"),
                "rows",
                n as u64,
                small,
                large,
            );
        }
    }
    Ok(super::none(
        "F80",
        "outbox refused writes a schema change that owes no restore loses",
        "revisions",
        n as u64,
        super::store::changed(&dir, n).map_err(fail)?,
        super::store::changed(&dir, 10 * n).map_err(fail)?,
    ) && pass)
}

/// docs/spec/storage/outbox.md, Kept, Compact: F81, a keep before an emptying that begins while a
/// compaction is due.
fn amid(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let small = super::store::amid(&dir, n).map_err(fail)?;
    let large = super::store::amid(&dir, 10 * n).map_err(fail)?;
    Ok(super::none(
        "F81",
        "outbox a store emptied while a compaction is due: files waiting to upload lost",
        "files",
        n as u64,
        small.files,
        large.files,
    ) & super::none(
        "F81",
        "outbox a store emptied while a compaction is due: id pairs lost",
        "pairs",
        n as u64,
        small.pairs,
        large.pairs,
    ))
}

/// docs/spec/storage/outbox.md, Reconcile, Restored: F56, a restore failed once mid-way, at
/// each of its reads (`restore_row`'s among them) and each of its file writes (`stage_append`'s
/// among them).
fn faulted(n: usize) -> Result<bool, String> {
    use super::store::Fault;
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let ((reads, writes), clean) = probe_faulted(&dir, n, Fault::None).map_err(fail)?;
    let expected = 3 * n as u64;
    if !clean.stood || (clean.restored, clean.reported, clean.misshown) != (expected, expected, 0) {
        return Err(format!(
            "the restore no failure touched restored {}, reported {} of {expected}, misshowed {}",
            clean.restored, clean.reported, clean.misshown
        ));
    }
    let mut pass = true;
    for (kind, count, fault) in [
        ("read", reads, Fault::Read as fn(u64) -> Fault),
        ("file write", writes, Fault::Write),
    ] {
        let (mut ended, mut lost, mut unreported, mut untaken) = (0, 0, 0, 0);
        let mut misshown = 0;
        for skip in 0..count {
            let (_, one) = probe_faulted(&dir, n, fault(skip)).map_err(fail)?;
            println!(
                "F56: {kind} {skip} of {count} failed once: taken {}, stood {}, restored {}, reported {}, error {}",
                one.taken,
                one.stood,
                one.restored,
                one.reported,
                one.error.as_deref().unwrap_or("none")
            );
            ended += u64::from(!one.stood);
            lost += u64::from(one.stood && one.restored != expected);
            unreported += u64::from(one.stood && one.reported != one.restored);
            misshown += u64::from(one.stood && one.misshown > 0);
            untaken += u64::from(!one.taken);
        }
        println!("F56: of {count} {kind}s failed once, a store each, {ended} ended the store");
        let mut gates = vec![
            ("restores that stood and lost a row or file", lost),
            (
                "restores that stood and reported other than they restored",
                unreported,
            ),
            (
                "restores that stood and left a refused place not shown by one notice of the newest",
                misshown,
            ),
        ];
        // A failed read is no damage and ends nothing (docs/spec/storage/end.md, Failed); a
        // failed log write may (Sync).
        if kind == "read" {
            gates.push(("restores that did not stand", ended));
            gates.push(("failures not taken", untaken));
        }
        for (name, devices) in gates {
            pass &= super::none(
                "F56",
                &format!("outbox a restore, one {kind} failed once: {name}"),
                "devices",
                count,
                devices,
                devices,
            );
        }
    }
    Ok(pass)
}

/// docs/spec/storage/arenas.md, Bounded, Untimed: F77, a cleaning failed once at each of its
/// transactions and file operations.
fn cleaned(n: usize) -> Result<bool, String> {
    use super::store::Fault;
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let ((reads, writes), clean) = probe_cleaned(&dir, n, Fault::None).map_err(fail)?;
    let live = ((n + 1) * (storage::CHUNK_BYTES + 1)) as u64;
    if clean.lost > 0 || clean.ended || clean.held > live + live / 2 {
        return Err(format!(
            "the cleaning no failure touched lost {} files and left {} bytes",
            clean.lost, clean.held
        ));
    }
    let mut pass = true;
    for (kind, count, fault) in [
        ("read", reads, Fault::Read as fn(u64) -> Fault),
        ("file operation", writes, Fault::Once),
    ] {
        let (mut ended, mut lost, mut over, mut untaken) = (0, 0, 0, 0);
        for skip in 0..count {
            let (_, one) = probe_cleaned(&dir, n, fault(skip)).map_err(fail)?;
            ended += u64::from(one.ended);
            untaken += u64::from(!one.taken);
            lost += u64::from(one.lost > 0);
            let unclean = !one.ended && one.held > clean.held;
            over += u64::from(unclean);
            if unclean {
                println!(
                    "F77: {kind} {skip} of {count} failed once: arenas hold {} bytes, {} with no failure",
                    one.held, clean.held
                );
            }
        }
        println!("F77: of {count} {kind}s failed once, a store each, {ended} ended the store");
        let mut gates = vec![
            ("cleanings that lost a file", lost),
            ("cleanings that left more than a clean one", over),
        ];
        // docs/spec/storage/end.md, Failed, Sync: a failed read ends nothing; a failed sync does.
        if kind == "read" {
            gates.push(("cleanings that ended the store", ended));
            gates.push(("failures not taken", untaken));
        }
        for (name, stores) in gates {
            pass &= super::none(
                "F77",
                &format!("arenas, one {kind} failed once: {name}"),
                "stores",
                count,
                stores,
                stores,
            );
        }
    }
    Ok(pass)
}

fn held_cuts(n: usize, rows: &[(&str, u64, u64)]) -> bool {
    let mut pass = true;
    for (name, one, ten) in rows {
        pass &= super::none(
            "F17",
            &format!("outbox cut: {name}"),
            "items",
            n as u64,
            *one,
            *ten,
        );
    }
    pass
}

fn doubled(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    Ok(super::none(
        "F18",
        "outbox kept twice: rows a restore left at the older copy",
        "rows",
        n as u64,
        probe_doubled(&dir, n).map_err(fail)?,
        probe_doubled(&dir, 10 * n).map_err(fail)?,
    ) & full_between(&dir, n))
}

/// F18's full disk between the copies: a probe whose fault never fails the restore measures
/// nothing, so it prints a red gate naming why rather than ending the harness.
fn full_between(dir: &std::path::Path, n: usize) -> bool {
    const NAME: &str =
        "outbox kept twice, a full disk between the copies: rows left at the older copy";
    match probe_doubled_full(dir, n).and_then(|small| Ok((small, probe_doubled_full(dir, 10 * n)?)))
    {
        Ok((small, large)) => super::none("F18", NAME, "rows", n as u64, small, large),
        Err(error) => {
            eprintln!("outbox: {error}");
            println!(
                "{}",
                super::gate(
                    "F18",
                    NAME,
                    "rows",
                    (n as u64, 10 * n as u64),
                    ("\"unmeasured\"", "\"unmeasured\""),
                    "= 0",
                    false
                )
            );
            false
        }
    }
}

/// docs/spec/storage/outbox.md, Compact, Kept, Renames
fn moves(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    Ok(super::none(
        "F22",
        "outbox two moves with no fence: items the durable index names unread",
        "items",
        n as u64,
        crate::probe::moved(n).map_err(fail)?,
        crate::probe::moved(10 * n).map_err(fail)?,
    ) & super::none(
        "F22",
        "outbox a failed keep over its compaction's move: items its index names unread",
        "items",
        n as u64,
        crate::probe::unkept_moved(n).map_err(fail)?,
        crate::probe::unkept_moved(10 * n).map_err(fail)?,
    ) & super::none(
        "F22",
        "outbox a rename's compaction: writes reading another base",
        "calls",
        n as u64,
        crate::probe::rebased(n).map_err(fail)?,
        crate::probe::rebased(10 * n).map_err(fail)?,
    ) & renamed(n)?
        & reforwarded()?)
}

/// docs/spec/storage/outbox.md, Base, Named, Compact
fn renamed(n: usize) -> Result<bool, String> {
    use crate::probe::Beside;
    let fail = |error: storage::StorageError| error.to_string();
    let mut pass = true;
    for (beside, name) in [
        (
            Beside::After,
            "outbox a renamed call's compaction: calls reading their row's older base",
        ),
        (
            Beside::Amid(2),
            "outbox a renamed call laid while a compaction copies calls: calls reading their row's older base",
        ),
        (
            Beside::Tail,
            "outbox a renamed call laid while a compaction runs: calls reading their row's older base",
        ),
    ] {
        let wrong = crate::probe::renamed_base(beside).map_err(fail)?;
        pass &= super::none("F22", name, "calls", n as u64, wrong, wrong);
    }
    for (beside, name) in [
        (
            Beside::Amid(2),
            "outbox calls settled while a compaction copies calls: calls reading no base",
        ),
        (
            Beside::Tail,
            "outbox calls settled while a compaction runs: calls reading no base",
        ),
    ] {
        let wrong = crate::probe::unbased(beside).map_err(fail)?;
        pass &= super::none("F22", name, "calls", n as u64, wrong, wrong);
    }
    let (late, wrong) = crate::probe::reclaimed_twice().map_err(fail)?;
    let name = "outbox a call laid again twice before a compaction copies its place";
    pass &= super::none(
        "F22",
        &format!("{name}: calls laid after the compaction began that its copy laid"),
        "calls",
        n as u64,
        late,
        late,
    ) & super::none(
        "F22",
        &format!("{name}: calls reading their row's older base"),
        "calls",
        n as u64,
        wrong,
        wrong,
    );
    let (bases, bases_m) = (100 * n, 1_000 * n);
    let ((laid, opened), (laid_m, opened_m)) = (
        crate::probe::named(bases).map_err(fail)?,
        crate::probe::named(bases_m).map_err(fail)?,
    );
    let name = "outbox a frame of bases before the one call they stand under";
    pass &= super::flat(
        "F22",
        &format!("{name}: records looked at a base to name it as it is laid"),
        "records",
        bases as u64,
        laid / bases as u64,
        laid_m / bases_m as u64,
    ) & super::flat(
        "F22",
        &format!("{name}: records looked at a base to name it as the outbox opens"),
        "records",
        bases as u64,
        opened / bases as u64,
        opened_m / bases_m as u64,
    );
    let (live, read) = crate::probe::backlogged(100 * n).map_err(fail)?;
    let (live_m, read_m) = crate::probe::backlogged(1_000 * n).map_err(fail)?;
    let name = "outbox a compaction's start over a backlog of dead bases";
    pass &= super::none(
        "F22",
        &format!("{name}: bases the backlog keeps live"),
        "bases",
        100 * n as u64,
        live,
        live_m,
    ) & super::flat(
        "F22",
        &format!("{name}: bases it reads"),
        "bases",
        100 * n as u64,
        read,
        read_m,
    );
    Ok(pass
        & super::one(
            "F22",
            "outbox calls settled in one frame: places held for a call of their id",
            "places",
            n as u64,
            crate::probe::vacated(n).map_err(fail)?,
            crate::probe::vacated(10 * n).map_err(fail)?,
        ))
}

fn pins(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::unlaid(n).map_err(fail)?,
        crate::probe::unlaid(10 * n).map_err(fail)?,
    );
    let mut pass = each(
        "F25",
        "outbox a compaction's move ran before its lay failed",
        (small.moved == 1, large.moved == 1),
    );
    pass &= super::none(
        "F25",
        "outbox a failed lay: bytes its move's target holds after the next fence",
        "bytes",
        n as u64,
        small.left,
        large.left,
    );
    pass &= super::none(
        "F25",
        "outbox a failed lay, power cut: items the durable index names unread",
        "items",
        n as u64,
        small.cut,
        large.cut,
    );
    pass &= super::none(
        "F25",
        "outbox a failed lay, retried: items its index names unread",
        "items",
        n as u64,
        small.retried,
        large.retried,
    );
    let (small, large) = (
        crate::probe::withdrawn_pinned(n).map_err(fail)?,
        crate::probe::withdrawn_pinned(10 * n).map_err(fail)?,
    );
    pass &= super::none(
        "F25",
        "outbox a withdrawn append, power cut: items the durable index names unread",
        "items",
        n as u64,
        small.0,
        large.0,
    );
    pass &= super::none(
        "F25",
        "outbox a landing after a withdrawal, no fence, power cut: items unread",
        "items",
        n as u64,
        small.1,
        large.1,
    );
    Ok(pass)
}

fn extents(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::extents(n).map_err(fail)?,
        crate::probe::extents(10 * n).map_err(fail)?,
    );
    let mut pass = true;
    for (name, one, ten) in [
        ("runs overlapping", small.overlap, large.overlap),
        (
            "damaged bytes no longer named",
            small.unnamed,
            large.unnamed,
        ),
        (
            "items that read before no longer reading",
            small.unread,
            large.unread,
        ),
        (
            "abandoned files no longer named",
            small.abandoned,
            large.abandoned,
        ),
    ] {
        pass &= super::none(
            "F26",
            &format!("outbox a rewrite over damage: {name}"),
            "items",
            n as u64,
            one,
            ten,
        );
    }
    Ok(pass)
}

fn rewritten(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::rewritten(n).map_err(fail)?,
        crate::probe::rewritten(10 * n).map_err(fail)?,
    );
    Ok(super::none(
        "F27",
        "outbox rows rewritten to the end: rows whose latest copy is not the newest",
        "rows",
        n as u64,
        small.0,
        large.0,
    ) & super::none(
        "F27",
        "outbox a move after: rows whose latest copy is not the newest",
        "rows",
        n as u64,
        small.1,
        large.1,
    ) & super::none(
        "F27",
        "outbox rows rewritten to the end: copies no longer read",
        "rows",
        n as u64,
        small.2,
        large.2,
    ))
}

/// docs/spec/storage/outbox.md, Rewritten: F61, a power cut at each write of an open's rewrite,
/// one header copy torn, on a disk whose write in flight fails every sector it touches.
fn rewritten_torn(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::rewritten_torn(n).map_err(fail)?,
        crate::probe::rewritten_torn(10 * n).map_err(fail)?,
    );
    let mut pass = true;
    for (name, at) in [
        ("first", (small.1, large.1)),
        ("second", (small.2, large.2)),
    ] {
        pass &= super::none(
            "F61",
            &format!(
                "outbox open rewrite, the {name} header copy torn: cuts of {} and {} leaving no copy",
                small.0, large.0
            ),
            "cuts",
            n as u64,
            at.0,
            at.1,
        );
    }
    Ok(pass)
}

fn resynced(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::resynced(n).map_err(fail)?,
        crate::probe::resynced(10 * n).map_err(fail)?,
    );
    let rounds = (n as u64, 10 * n as u64);
    let pass = small.0 + small.1 == rounds.0 - 1 && large.0 + large.1 == rounds.1 - 1;
    println!(
        "{}",
        super::gate(
            "F28",
            "outbox length rot: items a resync of the format as it is would reach too",
            "items",
            rounds,
            (small.1, large.1),
            "with those reached, n - 1",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Renames and Damaged: M4 of review-wsealoutbox3, a read that fails
/// leaves the partition where it lies and refuses no append, however many compactions it spans.
fn unread_page(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::unread_page(n).map_err(fail)?,
        crate::probe::unread_page(10 * n).map_err(fail)?,
    );
    let mut pass = super::none(
        "F26",
        "outbox a kept page answering a failed read through 256 round trips: appends refused",
        "appends",
        n as u64,
        small.0,
        large.0,
    );
    pass &= super::none(
        "F26",
        "outbox a kept page answering a failed read, then reading: items unread",
        "items",
        n as u64,
        small.1,
        large.1,
    );
    pass &= super::none(
        "F26",
        "outbox a kept page answering a failed read, then reading: rows a reopen misses through the rename",
        "rows",
        n as u64,
        small.2,
        large.2,
    );
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Named, Twice
fn reforwarded() -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let mut pass = true;
    for (preceded, order) in [(false, "alone"), (true, "before a call it ran")] {
        let kept = probe_reforwarded(&dir, preceded).map_err(fail)?;
        pass &= super::none(
            "F22",
            &format!(
                "outbox a forward {order}, emptied before it was answered: forwards sent under another name than they ran under"
            ),
            "forwards",
            1,
            u64::from(!kept),
            u64::from(!kept),
        );
    }
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Parked
fn parked(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let mut pass = true;
    for (resident, index) in [(false, "a released index"), (true, "a resident index")] {
        let (small, large) = (
            probe_parked(&dir, n, resident).map_err(fail)?,
            probe_parked(&dir, 10 * n, resident).map_err(fail)?,
        );
        pass &= whole(
            "F66",
            &format!("outbox a parked call's run past {index}, then emptied: images carried"),
            "images",
            n as u64,
            (small.0, large.0),
        );
        pass &= super::none(
            "F66",
            &format!("outbox a parked call's run past {index}, then emptied: calls still waiting"),
            "calls",
            n as u64,
            small.1,
            large.1,
        );
    }
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Replay; docs/spec/mutations/scheduler.yaml, Cancel
fn scheduled(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let mut pass = true;
    for (ended, name) in [
        (Ended::Canceled, "canceled"),
        (Ended::Ran, "ran"),
        (Ended::Withdrawn, "canceled by the run that scheduled them"),
    ] {
        pass &= super::none(
            "F69",
            &format!("outbox jobs {name} before an emptying, replayed in another state"),
            "jobs",
            n as u64,
            probe_scheduled(&dir, n, ended).map_err(fail)?,
            probe_scheduled(&dir, 10 * n, ended).map_err(fail)?,
        );
    }
    for (applied, name) in [
        (Some(true), "applied"),
        (Some(false), "refused"),
        (None, "waiting"),
    ] {
        pass &= super::none(
            "F69",
            &format!("outbox jobs ended, expired, their calls {name}: settles failed or jobs back"),
            "jobs",
            n as u64,
            probe_expired(&dir, n, applied).map_err(fail)?,
            probe_expired(&dir, 10 * n, applied).map_err(fail)?,
        );
    }
    pass &= super::none(
        "F69",
        "outbox jobs expired, then rot took their calls from a whole store: ordinals not replayed",
        "calls",
        n as u64,
        probe_expired_rot(&dir, n).map_err(fail)?,
        probe_expired_rot(&dir, 10 * n).map_err(fail)?,
    );
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Named, Parked
fn placed(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    Ok(super::none(
        "F70",
        "outbox calls rotated to a fresh writer, then emptied: replays out of push order, lost or extra",
        "calls",
        n as u64,
        probe_rotated(&dir, n).map_err(fail)?,
        probe_rotated(&dir, 10 * n).map_err(fail)?,
    ) & super::none(
        "F70",
        "outbox a parked call run after calls made since, then emptied: replays out of push order, lost or extra",
        "calls",
        n as u64,
        probe_overtaken(&dir, n).map_err(fail)?,
        probe_overtaken(&dir, 10 * n).map_err(fail)?,
    ) & super::none(
        "F70",
        "outbox a waiting call laid again still waiting, then reopened: calls out of the order made",
        "calls",
        n as u64,
        probe_regated(&dir, n).map_err(fail)?,
        probe_regated(&dir, 10 * n).map_err(fail)?,
    ) & super::none(
        "F71",
        "outbox pushes queued under a runtime, rotated to another, drained, then queued again: pushes under a runtime other than their commit's",
        "pushes",
        n as u64,
        probe_runtimes(&dir, n).map_err(fail)?,
        probe_runtimes(&dir, 10 * n).map_err(fail)?,
    ) & super::none(
        "F73",
        "outbox the field replica read after its own job's write and another job's: reads answering an earlier write",
        "reads",
        n as u64,
        probe_replicas(&dir, n).map_err(fail)?,
        probe_replicas(&dir, 10 * n).map_err(fail)?,
    ) & super::none(
        "F76",
        "outbox calls keeping what their runs signed, the process ended after their commits, then emptied and settled: items other than their commits kept, or a settled call's item back",
        "calls",
        n as u64,
        probe_sealed(&dir, n).map_err(fail)?,
        probe_sealed(&dir, 10 * n).map_err(fail)?,
    ) & retimed(n)?)
}

/// docs/spec/storage/outbox.md, Claim; docs/spec/mutations/commit/timestamps.yaml, Creation
fn retimed(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let mut pass = true;
    for (rotated, how) in [(false, ""), (true, ", rotated to a fresh writer")] {
        let (small, large) = (
            probe_retimed(&dir, n, rotated).map_err(fail)?,
            probe_retimed(&dir, 10 * n, rotated).map_err(fail)?,
        );
        pass &= super::none(
            "F74",
            &format!(
                "outbox calls made ahead of the clock{how}, then emptied: replays at another time than their commit's run read"
            ),
            "calls",
            n as u64,
            small.0,
            large.0,
        ) & super::none(
            "F75",
            &format!(
                "outbox calls made ahead of the clock{how}, then emptied and replayed: a row inserted after them created no later than a row they showed"
            ),
            "rows",
            n as u64,
            small.1,
            large.1,
        );
    }
    Ok(pass)
}

fn uncarried(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    Ok(whole(
        "F29",
        "outbox a position past the outbox, the partition named and not carried: calls queued",
        "calls",
        n as u64,
        (
            probe_uncarried(&dir, n).map_err(fail)?,
            probe_uncarried(&dir, 10 * n).map_err(fail)?,
        ),
    ))
}

fn failing(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        carry_failing(&dir, n).map_err(fail)?,
        carry_failing(&dir, 10 * n).map_err(fail)?,
    );
    let mut pass = true;
    for (name, one, ten) in [
        (
            "failures of a code no store failure answers",
            small.codes,
            large.codes,
        ),
        (
            "calls the next open's carry leaves unqueued",
            small.calls,
            large.calls,
        ),
        (
            "rows the next open's restore does not hold",
            small.rows,
            large.rows,
        ),
        ("rows held twice", small.twice, large.twice),
    ] {
        pass &= super::none(
            "F30",
            &format!("outbox a failing disk: {name}"),
            "items",
            n as u64,
            one,
            ten,
        );
    }
    Ok(pass)
}

fn damaged_store(
    dir: &std::path::Path,
    n: usize,
    length: bool,
    name: &str,
) -> Result<bool, storage::StorageError> {
    let (small, large) = (
        probe_rotted(dir, n, length)?,
        probe_rotted(dir, 10 * n, length)?,
    );
    let mut pass = super::none(
        "F23",
        &format!("store a kept item's {name} gone bad: restores refused"),
        "restores",
        n as u64,
        small.refused + small.refused_later,
        large.refused + large.refused_later,
    );
    if !length {
        pass &= super::none(
            "F23",
            "store a kept item's payload gone bad: other items not written",
            "items",
            n as u64,
            (3 * n as u64 - 1).saturating_sub(small.written),
            (30 * n as u64 - 1).saturating_sub(large.written),
        );
    }
    pass &= whole(
        "F23",
        &format!("store a kept item's {name} gone bad: reported on a restore"),
        "reports",
        1,
        (small.damaged.min(1), 10 * large.damaged.min(1)),
    );
    pass &= whole(
        "F23",
        &format!("store a kept item's {name} gone bad: later writes that land"),
        "writes",
        1,
        (small.later, 10 * large.later),
    );
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Damaged
fn damaged(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let mut pass = true;
    for (length, name) in [(false, "payload"), (true, "length")] {
        let (small, large) = (
            crate::probe::rotted(n, length).map_err(fail)?,
            crate::probe::rotted(10 * n, length).map_err(fail)?,
        );
        pass &= super::none(
            "F23",
            &format!("outbox a kept item's {name} gone bad: appends refused"),
            "appends",
            n as u64,
            small.refused,
            large.refused,
        );
        if !length {
            pass &= super::none(
                "F23",
                "outbox a kept item's payload gone bad: other items not read through the rename",
                "items",
                n as u64,
                (n as u64 - 1).saturating_sub(small.renamed),
                (10 * n as u64 - 1).saturating_sub(large.renamed),
            );
        }
        pass &= damaged_store(&dir, n, length, name).map_err(fail)?;
    }
    pass &= super::none(
        "F23",
        "store rows deleted after a restore met a bad item, back after the next",
        "rows",
        n as u64,
        probe_revived(&dir, n).map_err(fail)?,
        probe_revived(&dir, 10 * n).map_err(fail)?,
    );
    Ok(pass)
}

fn rebound(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::rebound(n).map_err(fail)?,
        crate::probe::rebound(10 * n).map_err(fail)?,
    );
    let flat = super::flat(
        "F19",
        "outbox rewrites: bytes the kept files hold",
        "bytes",
        n as u64,
        small.held,
        large.held,
    );
    let per = |bytes: u64, rounds: usize| bytes / rounds as u64;
    Ok(super::flat(
        "F19",
        "outbox rewrites: bytes written a round trip",
        "bytes",
        n as u64,
        per(small.calls + small.kept, n),
        per(large.calls + large.kept, 10 * n),
    ) && flat)
}

/// docs/spec/storage/outbox.md, Current, Compact
fn fallen(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::fallen(n).map_err(fail)?,
        crate::probe::fallen(10 * n).map_err(fail)?,
    );
    Ok(super::none(
        "F64",
        "outbox a copied kept file's region rotted: kept rows the open misses",
        "rows",
        n as u64,
        small.0,
        large.0,
    ) & super::none(
        "F64",
        "outbox a copied kept file's region rotted: kept rows the next fence loses",
        "rows",
        n as u64,
        small.1,
        large.1,
    ))
}

fn unemptied(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    Ok(super::none(
        "F20",
        "outbox reopened: bytes the kept file left holds after a sync",
        "bytes",
        n as u64,
        crate::probe::unemptied(n).map_err(fail)?,
        crate::probe::unemptied(10 * n).map_err(fail)?,
    ))
}

/// Every outbox gate, or with `held` the held records a migration's cut leaves (F8) alone.
/// M1 and M2 (docs/spec/storage/migration.md, Units): a migration of `held` and `10 * held` queued
/// pushes, ended after each materialization unit and resumed, holds the rows the whole one does;
/// and what the whole one's check wrote, its cursor committed with each page.
fn resumes(held: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let small = super::store::resumed(&dir, held).map_err(fail)?;
    let large = super::store::resumed(&dir, 10 * held).map_err(fail)?;
    println!(
        "M1 materialization units: {} and {}; M2 check: {} and {} pages wrote {} and {} log bytes \
         in {} and {} writes",
        small.1,
        large.1,
        small.2.pages,
        large.2.pages,
        small.2.bytes,
        large.2.bytes,
        small.2.writes,
        large.2.writes
    );
    let pass = super::none(
        "M1",
        "migration resumed after each materialization unit: stores whose rows differ from the whole",
        "stores",
        held as u64,
        small.0,
        large.0,
    );
    Ok(pass && small.1 > 1)
}

/// docs/spec/storage/migration.md, Units: what `n` and `10 n` calls lose that the store took on its
/// own schema between an upgrade that ended and the one that finishes; the rows an upgrade changes
/// whose first unsent write settled and second did not (docs/spec/storage/outbox.md, Hidden); and
/// the stores that go on under a crashed instance's writer, an edge or a close amid their upgrade
/// (docs/spec/storage/durability.md, Marker, Edges).
fn downgraded(n: usize) -> Result<bool, String> {
    use super::store::{Crashed, First, Upgrade, downgraded, edged, partly};
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let mut pass = true;
    for (at, end) in [
        ("its copy", Upgrade::Copied),
        ("its binding", Upgrade::Bound),
        ("a materialization unit", Upgrade::Materialized),
    ] {
        let small = downgraded(&dir, n, end).map_err(fail)?;
        let large = downgraded(&dir, 10 * n, end).map_err(fail)?;
        for (what, small, large) in [("rows", small.0, large.0), ("calls", small.1, large.1)] {
            pass &= super::none(
                "P5",
                &format!(
                    "upgrade ended after {at}, the old schema written again, then upgraded: {what} lost"
                ),
                what,
                n as u64,
                small,
                large,
            );
        }
    }
    for (what, first) in [
        ("applied, its answer naming the row alone", First::Named),
        ("applied, its answer carrying the row", First::Landed),
        ("refused", First::Refused),
    ] {
        pass &= super::none(
            "P5",
            &format!("upgrade over rows whose first of two unsent writes was {what}: rows changed"),
            "rows",
            n as u64,
            partly(&dir, n, first).map_err(fail)?,
            partly(&dir, 10 * n, first).map_err(fail)?,
        );
    }
    for (what, crashed) in [
        ("an upgrade", Crashed::Upgraded),
        ("an upgrade then refused", Crashed::Refused),
        (
            "an upgrade resumed from the crashed instance's copy",
            Crashed::Resumed,
        ),
    ] {
        pass &= super::none(
            "P5",
            &format!(
                "a store that crashed while sending, an edge or a close amid {what}: stores that keep the crashed writer"
            ),
            "stores",
            n as u64,
            edged(&dir, n, crashed).map_err(fail)?,
            edged(&dir, 10 * n, crashed).map_err(fail)?,
        );
    }
    Ok(pass)
}

fn sealed(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::sealed(n).map_err(fail)?,
        crate::probe::sealed(10 * n).map_err(fail)?,
    );
    let size = n as u64;
    let both = |at: &dyn Fn(&crate::probe::Sealed) -> u64| (at(&small), at(&large));
    let mut pass = super::none(
        "F31",
        "sealed: plaintext found in the four files",
        "marks",
        size,
        small.plain,
        large.plain,
    );
    pass &= whole(
        "F31",
        "sealed: calls a reopen read back whole",
        "calls",
        size,
        both(&|at| at.calls),
    );
    pass &= whole(
        "F31",
        "sealed: kept rows a reopen read back",
        "rows",
        size,
        both(&|at| at.rows),
    );
    pass &= super::none(
        "F31",
        "sealed: calls and rows an open under another key read",
        "items",
        size,
        small.foreign,
        large.foreign,
    );
    pass &= whole(
        "F31",
        "sealed: calls the store's own key reads after it",
        "calls",
        size,
        both(&|at| at.owned),
    );
    let rotted = both(&|at| at.rotted);
    let held = rotted == (size - 1, 10 * size - 1);
    println!(
        "{}",
        super::gate(
            "F31",
            "sealed: calls a reopen reads with call n/2's frame flipped",
            "calls",
            (size, 10 * size),
            rotted,
            "= n - 1",
            held
        )
    );
    pass &= held;
    pass &= super::none(
        "F31",
        "sealed: calls a reopen reads with both header copies' tags flipped",
        "calls",
        size,
        small.headless,
        large.headless,
    );
    for gate in [
        mixed()?,
        misbound(n)?,
        misjoined(n)?,
        guessed(n)?,
        rejoined(n)?,
        rekept(n)?,
        unopened(n)?,
        unjoined(n)?,
        retired(n)?,
    ] {
        pass &= gate;
    }
    Ok(pass)
}

fn equal(item: &str, name: &str, unit: &str, n: u64, at: (u64, u64), want: (u64, u64)) -> bool {
    let pass = at == want;
    println!(
        "{}",
        super::gate(
            item,
            name,
            unit,
            (n, 10 * n),
            at,
            &format!("= {} and {}", want.0, want.1),
            pass
        )
    );
    pass
}

/// docs/spec/storage/outbox.md, Renames and Damaged: M1 of review-wsealoutbox3.
fn rejoined(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::rejoined(n).map_err(fail)?,
        crate::probe::rejoined(10 * n).map_err(fail)?,
    );
    let size = n as u64;
    let pass = super::none(
        "F45",
        "rejoined: appends refused",
        "appends",
        size,
        small.0,
        large.0,
    );
    Ok(equal(
        "F45",
        "rejoined: of n kept rows, row n/2's length gone bad, those a reopen reads through the rename",
        "rows",
        size,
        (small.1, large.1),
        (size / 2, 5 * size),
    ) && pass)
}

/// docs/spec/storage/outbox.md, Kept and Damaged: M2 of review-wsealoutbox3.
fn rekept(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    Ok(whole(
        "F46",
        "rekept: rows of a keep after a damaged run's restore that a reopen reads",
        "rows",
        n as u64,
        (
            crate::probe::rekept(n).map_err(fail)?,
            crate::probe::rekept(10 * n).map_err(fail)?,
        ),
    ))
}

/// docs/spec/storage/outbox.md, Current and Tail: M3 of review-wsealoutbox3.
fn unopened(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let size = n as u64;
    let mut pass = true;
    for (place, name) in [(0, "region"), (2, "header copy")] {
        let (small, large) = (
            crate::probe::unopened(n, place).map_err(fail)?,
            crate::probe::unopened(10 * n, place).map_err(fail)?,
        );
        pass &= super::none(
            "F47",
            &format!("unopened {name}: opens refused"),
            "opens",
            size,
            small.refused,
            large.refused,
        );
        pass &= super::none(
            "F47",
            &format!("unopened {name}: calls the other file or the frames before it hold, lost"),
            "calls",
            size,
            small.lost,
            large.lost,
        );
        pass &= super::none(
            "F47",
            &format!("unopened {name}: a call settled since, live again once it reads"),
            "calls",
            size,
            small.revived,
            large.revived,
        );
    }
    Ok(pass)
}

/// A gate row: its item, its words, its unit and the counter it reads.
type Row<T> = (&'static str, &'static str, &'static str, fn(&T) -> u64);

/// docs/spec/storage/outbox.md, Left: a read of a file of calls failing at two opens,
/// then reading; F47 in the current file's tail, F51 in a newer file's region or both its header
/// copies, F52 each call it holds sent once.
fn unjoined(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let size = n as u64;
    let mut pass = true;
    for (place, gate, name) in [
        (0, "F47", "tail"),
        (1, "F51", "newer region"),
        (2, "F51", "newer headers"),
    ] {
        let (small, large) = (
            crate::probe::unjoined(n, place).map_err(fail)?,
            crate::probe::unjoined(10 * n, place).map_err(fail)?,
        );
        let rows: [Row<crate::probe::Unjoined>; 7] = [
            (gate, "opens refused, of four", "opens", |at| at.refused),
            (
                gate,
                "a whole compaction asked for while it fails, not refused EMBEDDED_STORAGE",
                "compactions",
                |at| at.compacted,
            ),
            (
                gate,
                "calls the frames read before it hold, missing while it fails",
                "calls",
                |at| at.missing,
            ),
            (gate, "unanswered calls lost once it reads", "calls", |at| {
                at.lost
            }),
            (
                gate,
                "a call settled while it failed, live again",
                "calls",
                |at| at.revived,
            ),
            (
                gate,
                "answered calls live again: appended again",
                "calls",
                |at| at.twice,
            ),
            (
                "F52",
                "calls sent again by an open after every call was answered",
                "calls",
                |at| at.again,
            ),
        ];
        for (gate, row, unit, at) in rows {
            pass &= super::none(
                gate,
                &format!("unjoined {name}: {row}"),
                unit,
                size,
                at(&small),
                at(&large),
            );
        }
    }
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Compact: L5 of review-wsealoutbox3.
fn retired(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    Ok(super::none(
        "F48",
        "unretired: bytes the kept files hold after the fence that follows an index naming none",
        "bytes",
        n as u64,
        crate::probe::unretired(n).map_err(fail)?,
        crate::probe::unretired(10 * n).map_err(fail)?,
    ))
}

/// docs/spec/storage/outbox.md, Renames and Damaged: L3 of review-wsealoutbox2.
fn misbound(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::misbound(n).map_err(fail)?,
        crate::probe::misbound(10 * n).map_err(fail)?,
    );
    let size = n as u64;
    let refused = super::none(
        "F41",
        "misbound: appends refused by the compaction whose read failed once",
        "appends",
        size,
        small.0,
        large.0,
    );
    Ok(whole(
        "F41",
        "misbound: kept rows a reopen reads through the rename",
        "rows",
        size,
        (small.1, large.1),
    ) && refused)
}

/// docs/spec/storage/outbox.md, Damaged: N3 of review-wsealoutbox2.
fn misjoined(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        crate::probe::misjoined(n).map_err(fail)?,
        crate::probe::misjoined(10 * n).map_err(fail)?,
    );
    let size = n as u64;
    let want = (size / 2 + size, 5 * size + 10 * size);
    let pass = equal(
        "F42",
        "misjoined: of 2n kept rows, those read before the move",
        "rows",
        size,
        (small.0, large.0),
        want,
    );
    Ok(equal(
        "F42",
        "misjoined: of 2n kept rows, those read after the move",
        "rows",
        size,
        (small.1, large.1),
        want,
    ) && pass)
}

/// docs/spec/storage/outbox.md, Version: L1 of review-wsealoutbox2.
fn guessed(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    Ok(super::none(
        "F43",
        "guessed: region checksums a guess of the payloads confirms",
        "regions",
        n as u64,
        crate::probe::guessed(n).map_err(fail)?,
        crate::probe::guessed(10 * n).map_err(fail)?,
    ))
}

fn mixed() -> Result<bool, String> {
    let (revived, lost) = crate::probe::mixed().map_err(|error| error.to_string())?;
    let pass = super::none(
        "F37",
        "mixed: settled calls read live from two lays of one epoch a power cut mixed",
        "calls",
        1,
        revived,
        revived,
    );
    Ok(super::none(
        "F37",
        "mixed: live calls the mixed lays lack",
        "calls",
        1,
        lost,
        lost,
    ) && pass)
}

/// docs/spec/storage/outbox.md, Cut: F1, a torn tail of unsynced calls revived by a reopen.
fn torn(n: usize) -> Result<bool, String> {
    Ok(super::none(
        "F1",
        "outbox torn tail revived",
        "calls",
        n as u64,
        crate::probe::torn(n).map_err(|error| error.to_string())? as u64,
        crate::probe::torn(10 * n).map_err(|error| error.to_string())? as u64,
    ))
}

pub fn run(args: &[String]) -> ExitCode {
    let n = 1;
    let dir = std::env::temp_dir().join("device-harness");
    let alone = match args.first().map(String::as_str) {
        Some("sealed") => Some(sealed(100)),
        Some("grown") => Some(grown(1_000)),
        Some("paced") => Some(paced(400)),
        Some("unread") => Some(unread_page(10)),
        Some("packed") => Some(packed(64)),
        Some("durable") => Some(durable(100, 5)),
        Some("elsewhere") => Some(elsewhere(10)),
        Some("parked") => Some(parked(10)),
        Some("scheduled") => Some(scheduled(10)),
        Some("placed") => Some(placed(10)),
        Some("doubled") => Some(doubled(1)),
        Some("downgraded") => Some(downgraded(10)),
        Some("relocated") => Some(relocated(10)),
        Some("forgotten") => Some(forgotten(10)),
        Some("amid") => Some(amid(10)),
        Some("faulted") => Some(faulted(3)),
        Some("cleaned") => Some(cleaned(2)),
        Some("unclosed") => Some(unclosed(10)),
        Some("unpaid") => Some(unpaid(1)),
        Some("once") => Some(once()),
        Some("relaid") => Some(relaid(10)),
        Some("unheaded") => Some(unheaded(10)),
        Some("unjoined") => Some(unjoined(10)),
        Some("filled") => Some(filled(n)),
        Some("reopened") => Some(reopened(10_000, 7)),
        Some("held") => Some(cut_held(&dir, n)),
        Some("corrupt") => Some(super::corrupt::run(&dir)),
        _ => None,
    };
    if let Some(alone) = alone {
        return match alone {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(error) => {
                eprintln!("outbox: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let gates = [
        torn(n),
        pins(10),
        extents(10),
        rewritten(10).and_then(|pass| Ok(rewritten_torn(10)? & pass)),
        resynced(10),
        unread_page(10),
        uncarried(n),
        parked(10),
        scheduled(10),
        placed(10),
        failing(4),
        full(n),
        withdrawn(n).and_then(|pass| Ok(unsure(n.max(3))? & pass)),
        filled(n),
        unpaid(1),
        unheaded(10),
        once(),
        relaid(10),
        unclosed(n),
        reopened(100, 0),
        store(n),
        carry(10),
        elsewhere(10),
        filed(),
        cuts(10),
        doubled(1),
        relocated(10),
        forgotten(10).and_then(|pass| Ok(amid(10)? & pass)),
        faulted(3),
        cleaned(2),
        moves(10),
        damaged(10),
        rebound(10_000),
        unemptied(8),
        fallen(10),
        grown(1_000),
        paced(400),
        fenced(),
        durable(100, 0),
        resumes(1_000),
        sealed(100),
    ];
    let mut pass = true;
    for gate in gates {
        match gate {
            Ok(held) => pass &= held,
            Err(error) => {
                eprintln!("outbox: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// F51: batches packed behind themselves differ in no byte from `Packer::pack`'s, and unpack to
/// their entries.
fn packed(n: usize) -> Result<bool, String> {
    let unlike = |count: usize| -> Result<u64, String> {
        let (mut behind, mut apart) = (lsm::Packer::default(), lsm::Packer::default());
        let mut differ = 0;
        let mut out = Vec::new();
        for at in 0..count {
            let size = (at * at * 131) % 300_000;
            let mut entries = Vec::with_capacity(lsm::Packer::room(size));
            while entries.len() < size {
                let row = format!(
                    "\u{1}notes\u{0}{at:08}{}:{}",
                    entries.len() % 7,
                    entries.len()
                );
                entries.extend_from_slice(row.as_bytes());
            }
            entries.truncate(size);
            apart
                .pack(&entries, &mut out)
                .map_err(|error| error.to_string())?;
            let kept = entries.clone();
            behind
                .pack_behind(&mut entries)
                .map_err(|error| error.to_string())?;
            let unpacked = lsm::unpack(&entries, size).map_err(|error| error.to_string())?;
            differ += u64::from(entries != out || unpacked != kept);
        }
        Ok(differ)
    };
    Ok(super::none(
        "F51",
        "batches packed behind themselves unlike a pack apart",
        "batches",
        n as u64,
        unlike(n)?,
        unlike(10 * n)?,
    ))
}
