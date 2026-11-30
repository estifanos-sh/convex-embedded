//! `held`: what the device's meter predicts a record's replay spends once the record wrote one
//! field held as chunks of each of `n` and `10n` rows it did not insert, each `ROW` bytes long
//! (docs/spec/runtime/limits/transactions.yaml, Predicted, Replay), against what a cloud
//! deployment counted for one: a record that writes held fields is replayed with the call's stale
//! row read and check before its handler, and the call's `chunks/log` and `chunks/hold` after it.

use std::process::ExitCode;

const ROW: usize = 200;

/// The index ranges a cloud deployment's push of `ceilings:ends` spent past its handler's own
/// reads for one held field and no field log (2026-11-30, `w-cloud`'s functions log): the admit,
/// `_settle:rows` and `_settle:checking` before the handler (75), the handler's own module load
/// (12), `chunks/log` (14) and `chunks/hold` (21). Its nested calls' loads and lookups, which the
/// meter predicts apart, are not in it.
const COUNTED: u64 = 75 + 12 + 14 + 21;

fn shown(spent: &[u64; 4]) -> String {
    let [ranges, documents, bytes, written] = spent;
    format!("[{ranges}, {documents}, {bytes}, {written}]")
}

pub(crate) fn run() -> ExitCode {
    let n = 4;
    let predicted = [1, n, 10 * n].map(|rows| kernel::meter_fielded(rows, ROW, true));
    let [Ok(one), Ok(small), Ok(large)] = &predicted else {
        for (rows, told) in [1, n, 10 * n].iter().zip(&predicted) {
            if let Err(refused) = told {
                println!("held: a record naming {rows} held rows is refused: {refused}");
            }
        }
        println!(
            "{}",
            super::gate(
                "D28",
                "replay index ranges over the held rows a record writes",
                "ranges a record",
                (n as u64, 10 * n as u64),
                (0, 0),
                "lands, <= 20x",
                false,
            )
        );
        return ExitCode::FAILURE;
    };
    println!(
        "held: [index ranges, documents read, bytes read, documents written] a record naming 1 held row {}, {n} rows {}, {} rows {}; counted for 1: {COUNTED} ranges",
        shown(one),
        shown(small),
        10 * n,
        shown(large)
    );
    let covers = one[0] >= COUNTED;
    println!(
        "{}",
        super::gate(
            "D28",
            "replay index ranges of a record writing one held field, predicted against counted",
            "ranges a record",
            (1, 1),
            (one[0], COUNTED),
            ">= counted",
            covers,
        )
    );
    let mut pass = covers;
    for (at, name, unit) in [
        (
            0,
            "replay index ranges over the held rows a record writes",
            "ranges a record",
        ),
        (
            2,
            "replay bytes read over the held rows a record writes",
            "bytes a record",
        ),
    ] {
        pass &= super::linear("D28", name, unit, n as u64, small[at], large[at]);
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
