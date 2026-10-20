//! `host`: what a native host's loop allocates reading one turn's effects (sans-IO §3.3), counted
//! at `n` and `10n` effects and at `n` and `10n` rows in each answer. A turn's answers go on to the
//! application as the bytes they arrived in, so the loop's reading allocates only for the few
//! effects it performs itself, whatever the answers hold.

use std::process::ExitCode;

use binding::{CoreAnswer, CoreEffect, Reply};
use host::Turn;
use kernel::Outbox;
use value::{Value, Writer};

use crate::HEAP;

const PERFORMED: u32 = 4;

fn turn(effects: u32, rows: usize) -> Vec<u8> {
    let mut outbox = Outbox::default();
    for call in 0..effects {
        outbox.settle(
            call + 1,
            CoreAnswer::Rejected {
                mutation_id: format!("{call:032x}"),
                error: Some("a refusal".to_owned()),
                data: Some(Value::Array(
                    (0..rows)
                        .map(|row| Value::String(row.to_string()))
                        .collect(),
                )),
            },
        );
    }
    for socket in 0..PERFORMED {
        outbox.effect(&CoreEffect::Send {
            socket,
            message: "ping".to_owned(),
        });
    }
    let mut out = Writer::new();
    out.byte(0);
    out.bool(false);
    out.bool(false);
    out.raw(&outbox.release());
    out.finish()
}

fn cost(effects: u32, rows: usize) -> Result<i64, String> {
    let reply = turn(effects, rows);
    let (usage, read) = HEAP.measure(|| Turn::read(reply));
    read.map_err(|failure| Reply::failed(&failure).len().to_string())?;
    Ok(i64::try_from(usage.blocks).unwrap_or(i64::MAX))
}

pub(crate) fn run() -> ExitCode {
    let n = 1_000_u32;
    let counts = (cost(n, 8), cost(10 * n, 8));
    let rows = (cost(100, n as usize), cost(100, 10 * n as usize));
    let (Ok(small), Ok(large), Ok(few), Ok(many)) = (counts.0, counts.1, rows.0, rows.1) else {
        eprintln!("the host loop refused a turn the core could write");
        return ExitCode::FAILURE;
    };
    let by_effects = super::flat(
        "H4",
        "host: allocations by effects",
        "blocks",
        u64::from(n),
        small.unsigned_abs(),
        large.unsigned_abs(),
    );
    let by_rows = super::flat(
        "H4",
        "host: allocations by answer rows",
        "blocks",
        u64::from(n),
        few.unsigned_abs(),
        many.unsigned_abs(),
    );
    if by_effects && by_rows {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
