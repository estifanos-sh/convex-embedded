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
use std::process::ExitCode;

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
    match (grown(1_000), fenced()) {
        (Ok(grown), Ok(fenced)) if torn && grown && fenced => ExitCode::SUCCESS,
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("outbox: {error}");
            ExitCode::FAILURE
        }
        _ => ExitCode::FAILURE,
    }
}
