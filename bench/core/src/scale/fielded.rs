//! `fielded`: what the device's meter predicts a record's replay spends once the record wrote one
//! collaborative field of each of `n` and `10n` rows it did not insert, each `ROW` bytes long, as
//! the nested check's `nests:fan` writes the rows it holds (docs/spec/runtime/limits/transactions.yaml,
//! Predicted, Replay). A refusal's settle looks for those rows on the push's stale snapshot alone
//! (docs/spec/fields/log.yaml, Collected), so each row adds its field's own reads and the record
//! of `10n` rows stays under Convex's 16 MiB of reads, as plain Convex runs it.

use std::process::ExitCode;

const ROW: usize = 200;

fn shown(spent: &[u64; 4]) -> String {
    let [ranges, documents, bytes, written] = spent;
    format!("[{ranges}, {documents}, {bytes}, {written}]")
}

pub(crate) fn run() -> ExitCode {
    let n = 4;
    let sizes = (n as u64, 10 * n as u64);
    let (small, large) = (
        kernel::meter_fielded(n, ROW, false),
        kernel::meter_fielded(10 * n, ROW, false),
    );
    let (Ok(small), Ok(large)) = (&small, &large) else {
        let told = |predicted: &Result<[u64; 4], String>| match predicted {
            Ok(spent) => shown(spent),
            Err(refused) => refused.clone(),
        };
        println!(
            "fielded: a record naming {n} rows is predicted {}, {} rows {}",
            told(&small),
            10 * n,
            told(&large)
        );
        println!(
            "{}",
            super::gate(
                "D27",
                "replay bytes read over the rows a record's fields name",
                "bytes a record",
                sizes,
                (0, 0),
                "lands, <= 20x",
                false,
            )
        );
        return ExitCode::FAILURE;
    };
    println!(
        "fielded: [index ranges, documents read, bytes read, documents written] a record naming {n} rows {}, {} rows {}",
        shown(small),
        10 * n,
        shown(large)
    );
    let mut pass = super::linear(
        "D27",
        "replay bytes read over the rows a record's fields name",
        "bytes a record",
        sizes.0,
        small[2],
        large[2],
    );
    pass &= super::linear(
        "D27",
        "replay documents read over the rows a record's fields name",
        "documents a record",
        sizes.0,
        small[1],
        large[1],
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
