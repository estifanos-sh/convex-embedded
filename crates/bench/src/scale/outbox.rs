//! `outbox`: the outbox's crash discipline and growth (docs/spec/storage/outbox.md).
//!
//! - `torn tail`: `n` and `10n` unsynced calls a power cut kept after a lost one, then a call
//!   written over the lost one's place: a reopen reads none of them live (`Cut`).
//! - `grown`: `n` and `10n` round trips of a replicated write (its call, then its `settled`), a
//!   host's step after each: the writes that grow a file stay under one in a hundred round trips,
//!   the appends landing in the zeros a step wrote ahead of them and compaction waiting for a
//!   reserve's worth of dead bytes (`Reserve`, `Compact`). Its truncates are printed beside them,
//!   and the times a file was asked its size, which no write makes: the count of a write that
//!   grows a file keeps the size its writes left.
//! - `fence`: one fence after a commit that wrote a row and a call, and one after an arena's
//!   order: one sync (on Apple, one flush of the device's cache) whatever files it orders
//!   (docs/spec/storage/durability.md, Fence).
//! - `stale`: `n` and `10n` applied calls an older outbox file still holds live: an open queues
//!   none again (`Stale`); a copy emptied first queues each, showing the damage left them live.
//! - `full disk`: writes on a full disk until `n` and `10n` appends answered failure, each at the
//!   compaction it made due or at its own write: a reopen reads none of their calls live
//!   (`Withdrawn`).
//! - F6 to F13, `n` and `10n` calls each: `Order`, `Stale`, storage/migration.md Policy,
//!   sync/auth/partitions.yaml Partition, `Validator`, `Incompatible`, `Stale` across a clear,
//!   and a store whose disk fills ending and reopening (`Withdrawn`).
//! - F14: `n` and `10n` local rows, `rejected` revisions and files awaiting upload, each held
//!   again after an emptying (`Kept`, `Restored`); the carry's cost held linear, its peak flat;
//!   a name before its write is durable, a failed keep's or a refused row's restore, none.
//! - F15: the bytes an open and a restore read with `n` and `10n` items kept in another
//!   partition: none of them (`Shelved`).
//! - F16: a file of 1 MiB and one of 10 MiB kept and restored whole, the larger's peak within a
//!   chunk of the smaller's, its allocations flat, and the bytes and writes of each file class.
//! - F17 to F21: `Kept`, `Restored`, `Renames`, `Compact`, `Withdrawn`, `Order`, `Append`.
//! - `corrupt`: a store found corrupt serves again after one emptied open (`corrupt.rs`).
use std::process::ExitCode;

use super::store::{
    argued as probe_argued, cleared as probe_cleared, cut as probe_cut, doubled as probe_doubled,
    elsewhere as probe_elsewhere, emptied as probe_emptied, filed as probe_filed,
    foreign as probe_foreign, retyping as probe_retyping, stale as probe, unkept as probe_unkept,
    unplaced as probe_unplaced, unsettled as probe_unsettled, wiped as probe_wiped, Carry, Damage,
};

fn grown(n: usize) -> Result<bool, String> {
    let (small, large) = (
        storage::grown(n).map_err(|error| error.to_string())?,
        storage::grown(10 * n).map_err(|error| error.to_string())?,
    );
    let rounds = (n as u64, 10 * n as u64);
    let pass = 100 * small.0 < rounds.0 && 100 * large.0 < rounds.1;
    println!(
        "{}",
        super::gate(
            "F2",
            "outbox extends",
            "writes past the end",
            rounds,
            (small.0, large.0),
            "< 1 per 100 round trips",
            pass
        )
    );
    println!(
        "{}",
        super::gate(
            "F2",
            "outbox truncates",
            "truncates",
            rounds,
            (small.1, large.1),
            "printed",
            true
        )
    );
    Ok(super::flat(
        "F2",
        "outbox file size asks",
        "asks",
        rounds.0,
        small.2,
        large.2,
    ) && pass)
}

fn fenced() -> Result<bool, String> {
    let mut pass = true;
    for (ordered, name) in [(false, "fence"), (true, "fence after an arena's order")] {
        let (syncs, orders) = storage::fenced(ordered).map_err(|error| error.to_string())?;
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
    Ok(pass)
}

fn stale(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let mut pass = true;
    for (damage, name) in [(Damage::Header, "header"), (Damage::Frame, "frame")] {
        let (small, large) = (
            probe(&dir, n, damage).map_err(|error| error.to_string())?,
            probe(&dir, 10 * n, damage).map_err(|error| error.to_string())?,
        );
        pass &= super::none(
            "F4",
            &format!("outbox stale {name}: applied calls queued again"),
            "calls",
            n as u64,
            small.0,
            large.0,
        );
        let held = (n as u64, 10 * n as u64);
        let emptied = (small.1, large.1) == held;
        println!(
            "{}",
            super::gate(
                "F4",
                &format!("outbox stale {name}, store emptied: applied calls queued again"),
                "calls",
                held,
                (small.1, large.1),
                "= n",
                emptied
            )
        );
        pass &= emptied;
    }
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
        let small = storage::refused(n, grow).map_err(|error| error.to_string())?;
        let large = storage::refused(10 * n, grow).map_err(|error| error.to_string())?;
        println!(
            "{}",
            super::gate(
                "F5",
                &format!("outbox full disk, {name}: appends landed before the first failed"),
                "calls",
                (n as u64, 10 * n as u64),
                (small.0 as u64, large.0 as u64),
                "printed",
                true
            )
        );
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

fn withdrawn(n: usize) -> Result<bool, String> {
    let small = storage::withdrawn(n).map_err(|error| error.to_string())?;
    let large = storage::withdrawn(10 * n).map_err(|error| error.to_string())?;
    let kept = whole(
        "F6",
        "outbox withdrawn settlement: its calls live at reopen",
        "calls",
        n as u64,
        (small.0 as u64, large.0 as u64),
    );
    Ok(kept
        && each(
            "F6",
            "outbox withdrawn settlement: instance ended",
            (small.1, large.1),
        ))
}

fn filled(n: usize) -> Result<bool, String> {
    let small = storage::filled(n).map_err(|error| error.to_string())?;
    let large = storage::filled(10 * n).map_err(|error| error.to_string())?;
    let item = "F13";
    for (name, of) in [
        ("answered success", 0),
        ("answered failure", 1),
        ("answered indeterminate", 2),
    ] {
        let count = |filled: &storage::Filled| {
            [filled.answered.0, filled.answered.1, filled.answered.2][of] as u64
        };
        println!(
            "{}",
            super::gate(
                item,
                &format!("store on a full disk: commits {name}"),
                "commits",
                (n as u64, 10 * n as u64),
                (count(&small), count(&large)),
                "printed",
                true
            )
        );
    }
    println!(
        "{}",
        super::gate(
            item,
            "store on a full disk: the reopen while full served",
            "runs",
            (n as u64, 10 * n as u64),
            (u64::from(small.served), u64::from(large.served)),
            "printed",
            true
        )
    );
    let mut pass = each(
        item,
        "store on a full disk: instance ended",
        (small.ended, large.ended),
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
    Ok(pass)
}

fn store(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let twice = (
        probe_unsettled(&dir, n).map_err(fail)?,
        probe_unsettled(&dir, 10 * n).map_err(fail)?,
    );
    let mut pass = super::none(
        "F7",
        "outbox settled frame lost, settlement kept: applied calls queued again",
        "calls",
        n as u64,
        twice.0,
        twice.1,
    );
    let (small, large) = (
        probe_cut(&dir, n).map_err(fail)?,
        probe_cut(&dir, 10 * n).map_err(fail)?,
    );
    pass &= whole(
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
    pass &= whole(
        "F9",
        "outbox partition cleared: unsent calls queued again",
        "calls",
        n as u64,
        (
            probe_cleared(&dir, n).map_err(fail)?,
            probe_cleared(&dir, 10 * n).map_err(fail)?,
        ),
    );
    pass &= whole(
        "F12",
        "outbox settled frame lost, clear kept before its carry: unsent calls queued again",
        "calls",
        n as u64,
        (
            probe_wiped(&dir, n).map_err(fail)?,
            probe_wiped(&dir, 10 * n).map_err(fail)?,
        ),
    );
    pass &= super::none(
        "F10",
        "outbox replay into a table no longer replicated: replays refused",
        "calls",
        n as u64,
        probe_unplaced(&dir, n).map_err(fail)?,
        probe_unplaced(&dir, 10 * n).map_err(fail)?,
    );
    let (small, large) = (
        probe_foreign(&dir, n).map_err(fail)?,
        probe_foreign(&dir, 10 * n).map_err(fail)?,
    );
    pass &= each(
        "F11",
        "outbox of a later version: open refused",
        (small.0, large.0),
    );
    pass &= super::none(
        "F11",
        "outbox of a later version: calls the refused open emptied from the store",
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
    for (class, name) in lsm::counted::Class::ALL
        .iter()
        .zip(["log", "manifest", "segment", "arena", "outbox"])
    {
        let (one, ten) = (at.written[*class as usize], at_m.written[*class as usize]);
        println!(
            "{}",
            super::gate(
                "F14",
                &format!("outbox {step}: {name} bytes, writes and syncs"),
                "bytes/writes/syncs",
                (held, 10 * held),
                (
                    format!("\"{}/{}/{}\"", one.bytes, one.writes, one.syncs),
                    format!("\"{}/{}/{}\"", ten.bytes, ten.writes, ten.syncs)
                ),
                "printed",
                true
            )
        );
    }
    pass
}

fn carry(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        probe_emptied(&dir, n).map_err(fail)?,
        probe_emptied(&dir, 10 * n).map_err(fail)?,
    );
    let held = n as u64;
    let mut pass = true;
    for (name, counts) in [
        ("local rows held again", (small.rows, large.rows)),
        (
            "rejected revisions held again",
            (small.revisions, large.revisions),
        ),
        (
            "files awaiting upload held again",
            (small.files, large.files),
        ),
        (
            "files held again with their bytes whole",
            (small.bytes, large.bytes),
        ),
        ("rows and files kept", (small.kept / 3, large.kept / 3)),
        (
            "rows and files restored",
            (small.restored / 3, large.restored / 3),
        ),
    ] {
        pass &= whole(
            "F14",
            &format!("outbox emptied: {name}"),
            "items",
            held,
            counts,
        );
    }
    pass &= super::none(
        "F14",
        "outbox restored twice: rows and files the second restores",
        "items",
        held,
        small.again,
        large.again,
    );
    pass &= super::none(
        "F14",
        "outbox restored: items named before a sync made their writes durable",
        "items",
        held,
        small.ahead,
        large.ahead,
    );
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

/// docs/spec/storage/outbox.md, Shelved: what an open and a restore read with `n` and `10n` items
/// kept in another partition.
fn elsewhere(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        probe_elsewhere(&dir, n).map_err(fail)?,
        probe_elsewhere(&dir, 10 * n).map_err(fail)?,
    );
    let apart = large <= small;
    println!(
        "{}",
        super::gate(
            "F15",
            "outbox open and restore in another partition: bytes read",
            "bytes",
            (n as u64, 10 * n as u64),
            (small, large),
            "<= at n",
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
        for (class, name) in lsm::counted::Class::ALL
            .iter()
            .zip(["log", "manifest", "segment", "arena", "outbox"])
        {
            let (one, ten) = (at.written[*class as usize], at_m.written[*class as usize]);
            println!(
                "{}",
                super::gate(
                    "F16",
                    &format!("outbox file {step}: {name} bytes and writes"),
                    "bytes/writes",
                    sizes,
                    (
                        format!("\"{}/{}\"", one.bytes, one.writes),
                        format!("\"{}/{}\"", ten.bytes, ten.writes)
                    ),
                    "printed",
                    true
                )
            );
        }
    }
    Ok(pass)
}

fn cuts(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::cuts(n).map_err(fail)?,
        storage::cuts(10 * n).map_err(fail)?,
    );
    println!(
        "{}",
        super::gate(
            "F17",
            "outbox cuts and failed operations tried",
            "cuts",
            (n as u64, 10 * n as u64),
            (small.cuts, large.cuts),
            "printed",
            true
        )
    );
    for (name, one, ten) in [
        ("bytes compactions laid", small.compacted, large.compacted),
        ("bytes moves laid", small.moved, large.moved),
    ] {
        println!(
            "{}",
            super::gate(
                "F17",
                &format!("outbox cuts: {name}"),
                "bytes",
                (n as u64, 10 * n as u64),
                (one, ten),
                "printed",
                true
            )
        );
    }
    let mut pass = true;
    for (name, one, ten) in [
        ("items a returned keep kept lost", small.lost, large.lost),
        (
            "items a returned restore took out named again",
            small.twice,
            large.twice,
        ),
        (
            "opens or reads refused: an index naming bytes gone",
            small.unreadable,
            large.unreadable,
        ),
        (
            "rows reading an id a durable rename replaced",
            small.stale,
            large.stale,
        ),
        (
            "bytes the kept files hold with nothing kept",
            small.left,
            large.left,
        ),
    ] {
        pass &= super::none(
            "F17",
            &format!("outbox cut: {name}"),
            "items",
            n as u64,
            one,
            ten,
        );
    }
    Ok(pass)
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
    ))
}

fn rebound(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::rebound(n).map_err(fail)?,
        storage::rebound(10 * n).map_err(fail)?,
    );
    let flat = super::flat(
        "F19",
        "outbox rewrites: bytes the kept files hold",
        "bytes",
        n as u64,
        small.0,
        large.0,
    );
    let per = |bytes: u64, rounds: usize| bytes / rounds as u64;
    Ok(super::flat(
        "F19",
        "outbox rewrites: bytes written a round trip",
        "bytes",
        n as u64,
        per(small.1, n),
        per(large.1, 10 * n),
    ) && flat)
}

fn unemptied(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    Ok(super::none(
        "F20",
        "outbox reopened: bytes the kept file left holds after a sync",
        "bytes",
        n as u64,
        storage::unemptied(n).map_err(fail)?,
        storage::unemptied(10 * n).map_err(fail)?,
    ))
}

fn alone(size: usize, calls: usize) -> Result<u64, storage::StorageError> {
    let mut peak = 0;
    storage::reopened(size, calls, &mut |open| {
        let (usage, done) = crate::HEAP.measure(open);
        peak = usage.peak;
        done
    })?;
    Ok(peak)
}

fn argued() -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    for (size, row, receipt, shape) in [
        (1 << 20, false, false, "argument"),
        (1 << 20, false, true, "argument and receipt"),
        (100 << 10, true, false, "argument and row"),
    ] {
        let (small, large) = (
            probe_argued(&dir, size, 2, row, receipt).map_err(fail)?,
            probe_argued(&dir, 10 * size - 4096, 2, row, receipt).map_err(fail)?,
        );
        for (name, one, ten) in [
            ("commit peak", small.commit, large.commit),
            ("open peak", small.open, large.open),
            (
                "open resident",
                small.resident.cast_unsigned(),
                large.resident.cast_unsigned(),
            ),
        ] {
            println!(
                "{}",
                super::gate(
                    "F21",
                    &format!("outbox {shape}: {name}"),
                    "bytes",
                    (size as u64, 10 * size as u64),
                    (one, ten),
                    "printed",
                    true
                )
            );
        }
    }
    let (few, many) = (
        probe_argued(&dir, 1 << 20, 2, false, false).map_err(fail)?,
        probe_argued(&dir, 1 << 20, 20, false, false).map_err(fail)?,
    );
    println!(
        "{}",
        super::gate(
            "F21",
            "outbox argument of 1 MiB: open peak by live calls",
            "bytes",
            (2, 20),
            (few.open, many.open),
            "printed",
            true
        )
    );
    for (name, one, ten) in [
        (
            "outbox alone, 2 calls of 1 and 10 MiB: open peak",
            alone(1 << 20, 2).map_err(fail)?,
            alone(10 << 20, 2).map_err(fail)?,
        ),
        (
            "outbox alone, 2 and 20 calls of 1 MiB: open peak",
            alone(1 << 20, 2).map_err(fail)?,
            alone(1 << 20, 20).map_err(fail)?,
        ),
    ] {
        println!(
            "{}",
            super::gate("F21", name, "bytes", (1, 10), (one, ten), "printed", true)
        );
    }
    Ok(true)
}

pub(crate) fn run() -> ExitCode {
    let n = 1;
    let revived = match (storage::torn(n), storage::torn(10 * n)) {
        (Ok(small), Ok(large)) => (small as u64, large as u64),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("outbox: {error}");
            return ExitCode::FAILURE;
        }
    };
    let torn = super::none(
        "F1",
        "outbox torn tail revived",
        "calls",
        n as u64,
        revived.0,
        revived.1,
    );
    let corrupt = super::corrupt::run(&std::env::temp_dir().join("device-harness"));
    let gates = [
        full(n),
        withdrawn(n),
        filled(n),
        store(n),
        carry(10),
        elsewhere(10),
        filed(),
        cuts(10),
        doubled(1),
        rebound(1_000),
        unemptied(8),
        argued(),
        grown(1_000),
        fenced(),
        stale(n),
        corrupt,
    ];
    let mut pass = torn;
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
