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
//! - `stale`: `n` and `10n` applied calls an older outbox file still holds live: an open queues
//!   none again (`Stale`); a copy emptied first queues each, showing the damage left them live.
//! - `full disk`: writes on a full disk until `n` and `10n` appends answered failure, each at the
//!   compaction it made due or at its own write: a reopen reads none of their calls live
//!   (`Withdrawn`).
//! - F6 to F13, `n` and `10n` calls each: `Order`, `Stale`, storage/migration.md Policy,
//!   sync/auth/partitions.yaml Clear (pushes the clear keeps queued land once; with none queued
//!   the carry queues the unsent calls, Unpushed), `Validator`, `Incompatible`, `Stale` across a
//!   clear, and a store whose disk fills ending and reopening (`Withdrawn`).
//! - F14: `n` and `10n` local rows, `rejected` revisions and files awaiting upload, each held
//!   again after an emptying (`Kept`, `Restored`); the carry's cost held linear, its peak flat;
//!   a name before its write is durable, a failed keep's or a refused row's restore, none.
//! - F15: the bytes an open and a restore read with `n` and `10n` items kept in another
//!   partition: none of them (`Shelved`).
//! - F16: a file of 1 MiB and one of 10 MiB kept and restored whole, the larger's peak within a
//!   chunk of the smaller's, its allocations flat, and the bytes and writes of each file class.
//! - F17 to F24: `Kept`, `Restored`, `Renames`, `Compact`, `Withdrawn`, `Order`, `Append`, `Damaged`.
//! - F25-F30: a failed lay and a withdrawal (`Compact`), rewrites over damage and a scan of a run's
//!   rest (`Damaged`), `latest` after a rewrite and a failing disk (`Restored`), an uncarried name (`Stale`).
//! - F31: `n` and `10n` calls and kept rows sealed (`Key`, `Frame`): no plaintext in the four
//!   files, every call and row read back, none under another key, a flipped base's call and every
//!   one after it torn, a flipped header copy's tag no file; the bytes a record spans and the
//!   AEAD calls a write and a replay make, printed. F32: a format 7 outbox of `n` and `10n` calls
//!   and kept rows, its plaintext found before the open and none after its sync, every call and
//!   row read back, then by a reopen (`Key`); two such outboxes' ids apart, neither zeros; once a
//!   power cut kept its format 7 files beside the new ones, no plaintext after the next open's
//!   sync. F33: `n` and `10n` answered calls whose settlements a power cut tore under format 7:
//!   an open queues none again (`Stale`). F34: a move of `n` and `10n` kept rows failing at a
//!   read loses none (`Compact`). F35: a format 7 run whose second row rotted, its checksum or
//!   its length: every other row reads after the upgrade, no plaintext (`Damaged`). F36: an
//!   upgrade failing at each of its writes in turn refuses the open `EMBEDDED_STORAGE`, and the
//!   retry opens with nothing lost (`Key`). F37: two lays of one epoch a power cut mixed: no
//!   settled call read live (`Current`). F38-F44: review-wsealoutbox2's N1-N3, L1-L3 and I1;
//!   F39 a format 7 kept row whose read fails through the upgrade: no open refused, its partition
//!   left unsealed until a compaction reads it (`Shelved`). F45-F50, review-wsealoutbox3: a rewrite
//!   and a keep beside a damaged run join nothing to it (`Damaged`), a failed read of the current
//!   file of calls refuses no open and revives no settled call (`Current`, `Tail`), a fence empties
//!   a retired kept file (`Compact`), one bad byte costs one failing read, and nothing compacts
//!   before the upgrade (`Key`). All alone as `sealed`; F26's 256 round trips of a failing kept
//!   read alone as `unread` (`Renames`).
//! - `corrupt`: a store found corrupt serves again after one emptied open (`corrupt.rs`).
use std::process::ExitCode;

use super::store::{
    Carry, Damage, argued as probe_argued, carry_failing, cleared as probe_cleared,
    cut as probe_cut, cut_held as probe_cut_held, cut_sent as probe_cut_sent,
    doubled as probe_doubled, doubled_full as probe_doubled_full, elsewhere as probe_elsewhere,
    emptied as probe_emptied, filed as probe_filed, foreign as probe_foreign,
    retyping as probe_retyping, revived as probe_revived, rotted as probe_rotted,
    settled_torn as probe_settled_torn, stale as probe, stranded as probe_stranded,
    uncarried as probe_uncarried, unkept as probe_unkept, unplaced as probe_unplaced,
    unsettled as probe_unsettled, wiped as probe_wiped,
};

fn grown(n: usize) -> Result<bool, String> {
    let (small, large) = (
        storage::grown(n).map_err(|error| error.to_string())?,
        storage::grown(10 * n).map_err(|error| error.to_string())?,
    );
    let rounds = (n as u64, 10 * n as u64);
    let law =
        |grown: &storage::Grown| grown.appended / storage::RESERVE as u64 + grown.compactions + 1;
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
    println!(
        "{}",
        super::gate(
            "F2",
            "outbox truncates",
            "truncates",
            rounds,
            (small.truncates, large.truncates),
            "printed",
            true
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
    printed_cuts(
        n,
        &[
            ("cuts and failed operations tried", small.cuts, large.cuts),
            ("bytes compactions laid", small.compacted, large.compacted),
            ("bytes moves laid", small.moved, large.moved),
            ("cuts in a second life", small.second, large.second),
            (
                "cuts under one bad copy of a header",
                small.copy,
                large.copy,
            ),
            (
                "cuts under both copies of a header bad",
                small.damaged,
                large.damaged,
            ),
            (
                "items both bad copies' fallback no longer reaches",
                small.damaged_lost,
                large.damaged_lost,
            ),
            (
                "items both bad copies' fallback names that do not read",
                small.damaged_items,
                large.damaged_items,
            ),
        ],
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
                "bytes the kept files hold with nothing kept",
                small.left,
                large.left,
            ),
        ],
    ))
}

fn printed_cuts(n: usize, rows: &[(&str, u64, u64)]) {
    for (name, one, ten) in rows {
        println!(
            "{}",
            super::gate(
                "F17",
                &format!("outbox cuts: {name}"),
                "counts",
                (n as u64, 10 * n as u64),
                (*one, *ten),
                "printed",
                true
            )
        );
    }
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
    ) & super::none(
        "F18",
        "outbox kept twice, a full disk between the copies: rows left at the older copy",
        "rows",
        n as u64,
        probe_doubled_full(&dir, n).map_err(fail)?,
        probe_doubled_full(&dir, 10 * n).map_err(fail)?,
    ))
}

/// docs/spec/storage/outbox.md, Compact, Kept, Renames
fn moves(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    Ok(super::none(
        "F22",
        "outbox two moves with no fence: items the durable index names unread",
        "items",
        n as u64,
        storage::moved(n).map_err(fail)?,
        storage::moved(10 * n).map_err(fail)?,
    ) & super::none(
        "F22",
        "outbox a failed keep over its compaction's move: items its index names unread",
        "items",
        n as u64,
        storage::unkept_moved(n).map_err(fail)?,
        storage::unkept_moved(10 * n).map_err(fail)?,
    ) & super::none(
        "F22",
        "outbox a rename's compaction: writes reading another base",
        "calls",
        n as u64,
        storage::rebased(n).map_err(fail)?,
        storage::rebased(10 * n).map_err(fail)?,
    ))
}

fn pins(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::unlaid(n).map_err(fail)?,
        storage::unlaid(10 * n).map_err(fail)?,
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
        storage::withdrawn_pinned(n).map_err(fail)?,
        storage::withdrawn_pinned(10 * n).map_err(fail)?,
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
        storage::extents(n).map_err(fail)?,
        storage::extents(10 * n).map_err(fail)?,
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
        storage::rewritten(n).map_err(fail)?,
        storage::rewritten(10 * n).map_err(fail)?,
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

fn resynced(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::resynced(n).map_err(fail)?,
        storage::resynced(10 * n).map_err(fail)?,
    );
    let rounds = (n as u64, 10 * n as u64);
    println!(
        "{}",
        super::gate(
            "F28",
            "outbox length rot: items reached as it ships",
            "items",
            rounds,
            (small.0, large.0),
            "printed",
            true
        )
    );
    println!(
        "{}",
        super::gate(
            "F28",
            "outbox length rot: bytes a resync would scan",
            "bytes",
            rounds,
            (small.2, large.2),
            "printed",
            true
        )
    );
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
        storage::unread_page(n).map_err(fail)?,
        storage::unread_page(10 * n).map_err(fail)?,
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
    let rounds = (n as u64, 10 * n as u64);
    for (name, one, ten) in [
        ("operations failed at", small.runs, large.runs),
        ("carries the disk failed", small.failed, large.failed),
    ] {
        println!(
            "{}",
            super::gate(
                "F30",
                &format!("outbox a failing disk: {name}"),
                "runs",
                rounds,
                (one, ten),
                "printed",
                true
            )
        );
    }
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
    println!(
        "{}",
        super::gate(
            "F23",
            &format!("store a kept item's {name} gone bad: of 3n items, written"),
            "items",
            (3 * n as u64, 30 * n as u64),
            (small.written, large.written),
            "printed",
            true
        )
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
            storage::rotted(n, length).map_err(fail)?,
            storage::rotted(10 * n, length).map_err(fail)?,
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
        for (shown, one, ten) in [
            ("items read at a reopen", small.read, large.read),
            (
                "items read through the rename",
                small.renamed,
                large.renamed,
            ),
            ("items a reopen reads as bad", small.damaged, large.damaged),
        ] {
            println!(
                "{}",
                super::gate(
                    "F23",
                    &format!("outbox a kept item's {name} gone bad: {shown}"),
                    "items",
                    (n as u64, 10 * n as u64),
                    (one, ten),
                    "printed",
                    true
                )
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

/// docs/spec/storage/outbox.md, Append
fn appends() -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let calls = 64;
    for size in [64, 1 << 10, (64 << 10) - 64, 64 << 10, 1 << 20, 10 << 20] {
        let calls = if size > 1 << 16 { 4 } else { calls };
        let (mut blocks, mut peak) = (0, 0);
        let (writes, bytes) = storage::appended(size, calls, &mut |appends| {
            let (usage, done) = crate::HEAP.measure(appends);
            blocks = usage.blocks;
            peak = usage.peak;
            done
        })
        .map_err(fail)?;
        let per = calls as u64;
        println!(
            "{}",
            super::gate(
                "F24",
                &format!("outbox append of {size} bytes: writes/bytes/allocations/peak a commit"),
                "counts",
                (per, per),
                (
                    format!(
                        "\"{}/{}/{}/{}\"",
                        writes / per,
                        bytes / per,
                        blocks / per,
                        peak
                    ),
                    format!(
                        "\"{}/{}/{}/{}\"",
                        writes / per,
                        bytes / per,
                        blocks / per,
                        peak
                    )
                ),
                "printed",
                true
            )
        );
    }
    for (bound, name) in [(false, "as it lies"), (true, "through a rename")] {
        let mut peaks = Vec::new();
        for size in [1 << 20, 10 << 20] {
            let mut peak = 0;
            storage::compacted(size, bound, &mut |tidy| {
                let (usage, done) = crate::HEAP.measure(tidy);
                peak = usage.peak;
                done
            })
            .map_err(fail)?;
            peaks.push(peak);
        }
        println!(
            "{}",
            super::gate(
                "F24",
                &format!("outbox compaction of a long frame {name}: peak"),
                "bytes",
                (1 << 20, 10 << 20),
                (peaks[0], peaks[1]),
                "printed",
                true
            )
        );
    }
    Ok(true)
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

fn printed(item: &str, name: &str, unit: &str, n: u64, (small, large): (u64, u64)) {
    println!(
        "{}",
        super::gate(
            item,
            name,
            unit,
            (n, 10 * n),
            (small, large),
            "printed",
            true
        )
    );
}

#[expect(clippy::too_many_lines, reason = "the gate's rows, one after another")]
fn sealed(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::sealed(n).map_err(fail)?,
        storage::sealed(10 * n).map_err(fail)?,
    );
    let size = n as u64;
    let both = |at: &dyn Fn(&storage::Sealed) -> u64| (at(&small), at(&large));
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
    let torn = both(&|at| at.torn);
    let held = torn == (size / 2, 5 * size);
    println!(
        "{}",
        super::gate(
            "F31",
            "sealed: calls a reopen reads with call n/2's base flipped",
            "calls",
            (size, 10 * size),
            torn,
            "= n/2",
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
    let per = |total: u64, count: u64| total / count.max(1);
    printed(
        "F31",
        "sealed: bytes a call and its base span, sealed",
        "bytes",
        size,
        (per(small.bytes, size), per(large.bytes, 10 * size)),
    );
    printed(
        "F31",
        "sealed: bytes a call and its base span, as format 7",
        "bytes",
        size,
        (
            per(small.bytes - 24 * small.frames, size),
            per(large.bytes - 24 * large.frames, 10 * size),
        ),
    );
    printed(
        "F31",
        "sealed: bytes a kept row spans, sealed",
        "bytes",
        size,
        (per(small.kept, size), per(large.kept, 10 * size)),
    );
    printed(
        "F31",
        "sealed: AEAD messages the n appends sealed",
        "seals",
        size,
        both(&|at| at.seals),
    );
    printed(
        "F31",
        "sealed: AEAD messages a reopen and a read of every call opened",
        "opens",
        size,
        both(&|at| at.opens),
    );
    for gate in [
        upgraded(n)?,
        settled_torn(n)?,
        unmoved(n)?,
        rotted7(n)?,
        reupgraded()?,
        mixed()?,
        relaid(n)?,
        unread7(n)?,
        misread(n)?,
        misbound(n)?,
        misjoined(n)?,
        guessed(n)?,
        early(n)?,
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

fn upgraded(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let size = n as u64;
    let (small, large) = (
        storage::upgraded(n).map_err(fail)?,
        storage::upgraded(10 * n).map_err(fail)?,
    );
    let both = |at: &dyn Fn(&storage::Upgraded) -> u64| (at(&small), at(&large));
    let found = both(&|at| at.before);
    let red = found == (3 * size, 30 * size);
    println!(
        "{}",
        super::gate(
            "F32",
            "upgraded: plaintext found in a format 7 outbox before its open",
            "marks",
            (size, 10 * size),
            found,
            "= 3n",
            red
        )
    );
    let mut pass = red;
    pass &= super::none(
        "F32",
        "upgraded: plaintext found in the four files after the open's sync",
        "marks",
        size,
        small.after,
        large.after,
    );
    pass &= whole(
        "F32",
        "upgraded: calls the open read back whole",
        "calls",
        size,
        both(&|at| at.calls),
    );
    pass &= whole(
        "F32",
        "upgraded: kept rows the open read back",
        "rows",
        size,
        both(&|at| at.rows),
    );
    let reopened = both(&|at| at.reopened);
    let held = reopened == (2 * size, 20 * size);
    println!(
        "{}",
        super::gate(
            "F32",
            "upgraded: calls and kept rows a reopen read back",
            "items",
            (size, 10 * size),
            reopened,
            "= 2n",
            held
        )
    );
    pass &= held;
    pass &= super::none(
        "F32",
        "upgraded: two outboxes written again from one format 7 image sharing an id",
        "outboxes",
        size,
        small.shared,
        large.shared,
    );
    pass &= super::none(
        "F32",
        "upgraded: ids of zeros",
        "ids",
        size,
        small.unnamed,
        large.unnamed,
    );
    pass &= super::none(
        "F32",
        "upgraded: plaintext after a reopen finds the format 7 files a power cut kept, synced",
        "marks",
        size,
        small.lingered,
        large.lingered,
    );
    printed(
        "F32",
        "upgraded: bytes of the file of calls, format 7",
        "bytes",
        size,
        both(&|at| at.summed),
    );
    printed(
        "F32",
        "upgraded: bytes of the file of calls' frames, sealed",
        "bytes",
        size,
        both(&|at| at.sealed),
    );
    Ok(pass)
}

fn settled_torn(n: usize) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        probe_settled_torn(&dir, n).map_err(fail)?,
        probe_settled_torn(&dir, 10 * n).map_err(fail)?,
    );
    let size = n as u64;
    printed(
        "F33",
        "settled torn: settlements a power cut tore under format 7",
        "frames",
        size,
        (small.0, large.0),
    );
    Ok(small.0 > 0
        && large.0 > 0
        && super::none(
            "F33",
            "settled torn: answered calls an open of the format 7 file queues again",
            "calls",
            size,
            small.1,
            large.1,
        ))
}

fn unmoved(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::unmoved(n).map_err(fail)?,
        storage::unmoved(10 * n).map_err(fail)?,
    );
    let ran = small.1 && large.1;
    println!(
        "{}",
        super::gate(
            "F34",
            "unmoved: moves that reached their failing read",
            "moves",
            (1, 1),
            (u64::from(small.1), u64::from(large.1)),
            "= 1",
            ran
        )
    );
    Ok(ran
        && super::none(
            "F34",
            "unmoved: kept rows a move failing at a read loses",
            "rows",
            n as u64,
            small.0,
            large.0,
        ))
}

fn rotted7(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let size = n as u64;
    let mut pass = true;
    for (length, name) in [(false, "checksum"), (true, "length")] {
        let (small, large) = (
            storage::rotted7(n, length).map_err(fail)?,
            storage::rotted7(10 * n, length).map_err(fail)?,
        );
        let both = |at: &dyn Fn(&storage::Rotted7) -> u64| (at(&small), at(&large));
        let expected = if length {
            (1, 1)
        } else {
            (size - 1, 10 * size - 1)
        };
        let bound = if length { "= 1" } else { "= n - 1" };
        for (row, counted) in [
            ("rows the upgrade reads", both(&|at| at.read)),
            ("rows a reopen reads", both(&|at| at.reopened)),
        ] {
            let held = counted == expected;
            println!(
                "{}",
                super::gate(
                    "F35",
                    &format!("rotted7 {name}: {row}"),
                    "rows",
                    (size, 10 * size),
                    counted,
                    bound,
                    held
                )
            );
            pass &= held;
        }
        printed(
            "F35",
            &format!("rotted7 {name}: damaged items passed"),
            "items",
            size,
            both(&|at| at.damaged),
        );
        pass &= super::none(
            "F35",
            &format!("rotted7 {name}: plaintext after the upgrade"),
            "marks",
            size,
            small.plain,
            large.plain,
        );
    }
    Ok(pass)
}

fn reupgraded() -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::reupgraded(10).map_err(fail)?,
        storage::reupgraded(100).map_err(fail)?,
    );
    let size = 10;
    printed(
        "F36",
        &format!(
            "reupgraded: opens refused, one per write of the upgrade ({} and {}; {} and {} \
             absorbed)",
            small.codes.join(" "),
            large.codes.join(" "),
            small.absorbed,
            large.absorbed
        ),
        "opens",
        size,
        (small.points, large.points),
    );
    let typed = |report: &storage::Reupgraded| {
        report
            .codes
            .iter()
            .filter(|code| **code != "EMBEDDED_STORAGE")
            .count() as u64
    };
    let mut pass = super::none(
        "F36",
        "reupgraded: refusals answered with another code than EMBEDDED_STORAGE",
        "codes",
        size,
        typed(&small),
        typed(&large),
    );
    let opened = small.opened == small.points && large.opened == large.points && small.points > 0;
    println!(
        "{}",
        super::gate(
            "F36",
            "reupgraded: retries that opened",
            "opens",
            (small.points, large.points),
            (small.opened, large.opened),
            "= refused",
            opened
        )
    );
    pass &= opened;
    pass &= super::none(
        "F36",
        "reupgraded: calls and kept rows the retries lost",
        "items",
        size,
        small.lost,
        large.lost,
    );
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

/// docs/spec/storage/outbox.md, Key: N1 of review-wsealoutbox2.
fn relaid(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::relaid(n).map_err(fail)?,
        storage::relaid(10 * n).map_err(fail)?,
    );
    let size = n as u64;
    let mut pass = super::none(
        "F38",
        "relaid: plaintext once the reopen's first fence ordered the outbox",
        "marks",
        size,
        small.fenced,
        large.fenced,
    );
    pass &= super::none(
        "F38",
        "relaid: of 2n live calls, those a reopen lacks after a compaction into the format 7 file",
        "calls",
        size,
        small.lost,
        large.lost,
    );
    pass &= super::none(
        "F38",
        "relaid: appends refused",
        "appends",
        size,
        small.refused,
        large.refused,
    );
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Key and Shelved: N2 of review-wsealoutbox2 under the no-split
/// rule: a kept row the upgrade cannot read leaves its partition unsealed where it lies.
fn unread7(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let size = n as u64;
    let (small, large) = (
        storage::unread7(n).map_err(fail)?,
        storage::unread7(10 * n).map_err(fail)?,
    );
    let both = |at: &dyn Fn(&storage::Unread7) -> u64| (at(&small), at(&large));
    let mut pass = super::none(
        "F39",
        &format!("unread7: opens refused ({} and {})", small.code, large.code),
        "opens",
        size,
        small.refused,
        large.refused,
    );
    pass &= whole(
        "F39",
        "unread7: calls the open read back",
        "calls",
        size,
        both(&|at| at.calls),
    );
    pass &= super::none(
        "F39",
        "unread7: kept rows read while the partition is left",
        "rows",
        size,
        small.rows,
        large.rows,
    );
    printed(
        "F39",
        "unread7: plaintext marks after the open's sync, the left kept file whole",
        "marks",
        size,
        both(&|at| at.plain),
    );
    pass &= super::none(
        "F39",
        "unread7: appends refused before the compaction that moves it",
        "appends",
        size,
        small.appends,
        large.appends,
    );
    pass &= whole(
        "F39",
        "unread7: kept rows a reopen reads once a compaction moved the partition",
        "rows",
        size,
        both(&|at| at.moved),
    );
    pass &= super::none(
        "F39",
        "unread7: plaintext marks once that move is synced",
        "marks",
        size,
        small.sealed,
        large.sealed,
    );
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Renames and Damaged: M1 of review-wsealoutbox3.
fn rejoined(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::rejoined(n).map_err(fail)?,
        storage::rejoined(10 * n).map_err(fail)?,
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
            storage::rekept(n).map_err(fail)?,
            storage::rekept(10 * n).map_err(fail)?,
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
            storage::unopened(n, place).map_err(fail)?,
            storage::unopened(10 * n, place).map_err(fail)?,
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

/// docs/spec/storage/outbox.md, Left and Stale: a read of a file of calls failing at two opens,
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
            storage::unjoined(n, place).map_err(fail)?,
            storage::unjoined(10 * n, place).map_err(fail)?,
        );
        let rows: [Row<storage::Unjoined>; 6] = [
            (gate, "opens refused, of four", "opens", |at| at.refused),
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
                "answered calls live again: appended again, or settled behind the store's position",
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

/// docs/spec/storage/outbox.md, Compact: L5, L7 and I2 of review-wsealoutbox3.
fn retired(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let size = n as u64;
    let mut pass = super::none(
        "F48",
        "unretired: bytes the kept files hold after the fence that follows an index naming none",
        "bytes",
        size,
        storage::unretired(n).map_err(fail)?,
        storage::unretired(10 * n).map_err(fail)?,
    );
    pass &= equal(
        "F49",
        "missed: reads failing for one bad byte through an upgrade",
        "reads",
        size,
        (
            storage::missed(n).map_err(fail)?,
            storage::missed(10 * n).map_err(fail)?,
        ),
        (1, 1),
    );
    let (small, large) = (
        storage::unguarded(n).map_err(fail)?,
        storage::unguarded(10 * n).map_err(fail)?,
    );
    pass &= super::none(
        "F50",
        "unguarded: a tidy, a keep and a compaction a format 7 outbox took before its upgrade",
        "calls",
        size,
        small.0,
        large.0,
    );
    Ok(whole(
        "F50",
        "unguarded: calls and kept rows a reopen after the upgrade reads",
        "items",
        2 * size,
        (small.1, large.1),
    ) && pass)
}

/// docs/spec/storage/outbox.md, Key: L2 of review-wsealoutbox2.
fn misread(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::misread(n).map_err(fail)?,
        storage::misread(10 * n).map_err(fail)?,
    );
    let size = n as u64;
    let other = |code: &str| u64::from(code != "EMBEDDED_STORAGE");
    let mut pass = super::none(
        "F40",
        &format!(
            "misread: upgrades refused with another code than EMBEDDED_STORAGE ({} and {})",
            small.0, large.0
        ),
        "codes",
        size,
        other(small.0),
        other(large.0),
    );
    pass &= whole(
        "F40",
        "misread: calls the retry read back",
        "calls",
        size,
        (small.1, large.1),
    );
    Ok(pass)
}

/// docs/spec/storage/outbox.md, Renames and Damaged: L3 of review-wsealoutbox2.
fn misbound(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::misbound(n).map_err(fail)?,
        storage::misbound(10 * n).map_err(fail)?,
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
        storage::misjoined(n).map_err(fail)?,
        storage::misjoined(10 * n).map_err(fail)?,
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
        storage::guessed(n).map_err(fail)?,
        storage::guessed(10 * n).map_err(fail)?,
    ))
}

/// docs/spec/storage/outbox.md, Key: I1 of review-wsealoutbox2.
fn early(n: usize) -> Result<bool, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (small, large) = (
        storage::early(n).map_err(fail)?,
        storage::early(10 * n).map_err(fail)?,
    );
    let size = n as u64;
    let pass = super::none(
        "F44",
        "early: appends a format 7 outbox took before its upgrade",
        "appends",
        size,
        small.0,
        large.0,
    );
    Ok(whole(
        "F44",
        "early: calls the upgrade then read back",
        "calls",
        size,
        (small.1, large.1),
    ) && pass)
}

fn mixed() -> Result<bool, String> {
    let (revived, lost) = storage::mixed().map_err(|error| error.to_string())?;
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

pub(crate) fn run(args: &[String]) -> ExitCode {
    let n = 1;
    let alone = match args.first().map(String::as_str) {
        Some("sealed") => Some(sealed(100)),
        Some("grown") => Some(grown(1_000)),
        Some("unread") => Some(unread_page(10)),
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
    if args.first().map(String::as_str) == Some("held") {
        return match cut_held(&std::env::temp_dir().join("device-harness"), n) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(error) => {
                eprintln!("outbox: {error}");
                ExitCode::FAILURE
            }
        };
    }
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
        pins(10),
        extents(10),
        rewritten(10),
        resynced(10),
        unread_page(10),
        uncarried(n),
        failing(4),
        full(n),
        withdrawn(n),
        filled(n),
        store(n),
        carry(10),
        elsewhere(10),
        filed(),
        cuts(10),
        doubled(1),
        moves(10),
        damaged(10),
        appends(),
        rebound(1_000),
        unemptied(8),
        argued(),
        grown(1_000),
        fenced(),
        stale(n),
        resumes(1_000),
        sealed(100),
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
