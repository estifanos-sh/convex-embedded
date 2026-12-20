//! `scale misheld`: the reads where memory's copy of a key read through `Keys::kept` answered other
//! than the engine (`storage::misheld`), by the path that ended a transaction, a savepoint or a
//! snapshot's read beside it, and a vector chunk held over a rolled-back savepoint
//! (`docs/spec/storage/layout.md`, Unstaged). Held to none at `n` and `10n` rounds.

use std::process::ExitCode;

const ROUNDS: usize = 10;

pub fn run() -> ExitCode {
    let (small, large) = match (storage::misheld(ROUNDS), storage::misheld(10 * ROUNDS)) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("misheld: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut pass = true;
    for (name, small, large) in [
        (
            "after a failed transaction of its own",
            small.failed,
            large.failed,
        ),
        (
            "over nested, released and rolled-back savepoints",
            small.savepoints,
            large.savepoints,
        ),
        (
            "in a snapshot pinned before a commit",
            small.pinned,
            large.pinned,
        ),
        (
            "after a snapshot's refused write",
            small.snapshot,
            large.snapshot,
        ),
        (
            "in and after a snapshot's read of its own refused write",
            small.own,
            large.own,
        ),
        (
            "as a vector chunk held over a rolled-back savepoint",
            small.chunks,
            large.chunks,
        ),
    ] {
        pass &= super::none(
            "K1",
            &format!("held key misread {name}"),
            "reads",
            ROUNDS as u64,
            small,
            large,
        );
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
