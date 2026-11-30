//! `inserted`: what the device's meter predicts a record's replay writes past its rows once the
//! record inserted `n` and `10n` rows of a table no collaborative value names, each `ROW` bytes
//! long (docs/spec/runtime/limits/transactions.yaml, Predicted, Replay), against plain Convex,
//! whose mutation writes its rows alone: a replicated insert writes beside its row only its share of
//! the `mints` page its counter falls in (docs/spec/fields/lineage.yaml, Filed), so the record
//! writes at most `1 / mintPage` of a page a row past what it writes once. `10n` stays under the
//! index ranges each insert's reading again spends.

use std::process::ExitCode;

use value::Limits;

const ROW: usize = 64;

pub(crate) fn run() -> ExitCode {
    let n = 300;
    let sizes = (n as u64, 10 * n as u64);
    let (small, large) = (
        kernel::meter_inserted(n, ROW),
        kernel::meter_inserted(10 * n, ROW),
    );
    let told = |predicted: &Result<[u64; 4], String>| match predicted {
        Ok([ranges, documents, bytes, written]) => {
            format!("[{ranges}, {documents}, {bytes}, {written}]")
        }
        Err(refused) => refused.clone(),
    };
    println!(
        "inserted: [index ranges, documents read, bytes read, documents written] a record inserting {n} rows {}, {} rows {}",
        told(&small),
        10 * n,
        told(&large)
    );
    let page = Limits::MINT_PAGE as u64;
    let (written, pass) = match (&small, &large) {
        (Ok(small), Ok(large)) => {
            let rows = sizes.1 - sizes.0;
            let grown = large[3].saturating_sub(small[3]);
            let pages = rows.div_ceil(page);
            println!(
                "inserted: {grown} documents written past the rows for {rows} more rows: {pages} pages, the rest {}; index ranges {} more",
                grown.saturating_sub(pages),
                large[0].saturating_sub(small[0]),
            );
            ((small[3], large[3]), grown <= pages)
        }
        _ => ((0, 0), false),
    };
    println!(
        "{}",
        super::gate(
            "D29",
            "replay documents written over the rows a record inserts",
            "documents a record",
            sizes,
            written,
            "<= 1/mintPage of a page a row",
            pass,
        )
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
