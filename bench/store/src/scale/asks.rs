//! `scale asks`: the questions of a row's fields the log is still asked once the deployment deleted
//! the row, held to none, beside another row's, all kept (docs/spec/fields/log.yaml, Spent,
//! Collected), at `n` and `10n` asks a row.

use std::process::ExitCode;

const ROUNDS: u64 = 10;

pub fn run() -> ExitCode {
    let (small, large) = match (
        storage::asks_forgotten(ROUNDS),
        storage::asks_forgotten(10 * ROUNDS),
    ) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("asks: {error}");
            return ExitCode::FAILURE;
        }
    };
    let gone = super::none(
        "A1",
        "asks a deleted row's fields keep",
        "asks",
        ROUNDS,
        small.0,
        large.0,
    );
    let kept = small.1 == ROUNDS && large.1 == 10 * ROUNDS;
    println!(
        "{}",
        super::gate(
            "A2",
            "asks another row's fields keep",
            "asks",
            (ROUNDS, 10 * ROUNDS),
            (small.1, large.1),
            "all",
            kept,
        )
    );
    if gone && kept {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
