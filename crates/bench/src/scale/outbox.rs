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
//!   compaction it made due: a reopen reads none of their calls live (`Invariant`).
//! - `corrupt`: a store found corrupt serves again after one emptied open (`corrupt.rs`).
use std::process::ExitCode;

use super::store::{stale as probe, Damage};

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
    let refused = match (storage::refused(n), storage::refused(10 * n)) {
        (Ok(small), Ok(large)) => {
            println!(
                "{}",
                super::gate(
                    "F5",
                    "outbox full disk: appends landed before the first failed",
                    "calls",
                    (n as u64, 10 * n as u64),
                    (small.0 as u64, large.0 as u64),
                    "printed",
                    true
                )
            );
            super::none(
                "F5",
                "outbox full disk: failed calls live at reopen",
                "calls",
                n as u64,
                small.1 as u64,
                large.1 as u64,
            )
        }
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("outbox: {error}");
            return ExitCode::FAILURE;
        }
    };
    let corrupt = super::corrupt::run(&std::env::temp_dir().join("device-harness"));
    match (grown(1_000), fenced(), stale(n), corrupt) {
        (Ok(grown), Ok(fenced), Ok(stale), Ok(corrupt))
            if torn && refused && grown && fenced && stale && corrupt =>
        {
            ExitCode::SUCCESS
        }
        (Err(error), _, _, _)
        | (_, Err(error), _, _)
        | (_, _, Err(error), _)
        | (_, _, _, Err(error)) => {
            eprintln!("outbox: {error}");
            ExitCode::FAILURE
        }
        _ => ExitCode::FAILURE,
    }
}
