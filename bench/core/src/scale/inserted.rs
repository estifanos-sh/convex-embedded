//! `inserted`: what the device's meter predicts a record's replay writes past its rows once the
//! record inserted `n` and `10n` rows of a table no collaborative value names, each `ROW` bytes
//! long (docs/spec/runtime/limits/transactions.yaml, Predicted, Replay), against plain Convex,
//! whose mutation writes its rows alone: a replicated insert writes beside its row only its share of
//! the `mints` page its counter falls in (docs/spec/fields/lineage.yaml, Filed), so the record
//! writes at most `1 / mintPage` of a page a row past what it writes once, and reads no row it
//! inserted again, so it spends at most `1 / mintPage` of a page's index range a row past what it
//! reads once, as plain Convex's insert reads none.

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
    let pages = (sizes.1 - sizes.0).div_ceil(page);
    let (written, ranges, wrote, read) = match (&small, &large) {
        (Ok(small), Ok(large)) => {
            let rows = sizes.1 - sizes.0;
            let grown = large[3].saturating_sub(small[3]);
            let ranged = large[0].saturating_sub(small[0]);
            println!(
                "inserted: {grown} documents written past the rows for {rows} more rows: {pages} pages, the rest {}; {ranged} index ranges more: {pages} pages, the rest {}",
                grown.saturating_sub(pages),
                ranged.saturating_sub(pages),
            );
            (
                (small[3], large[3]),
                (small[0], large[0]),
                grown <= pages,
                ranged <= pages,
            )
        }
        _ => ((0, 0), (0, 0), false, false),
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
            wrote,
        )
    );
    println!(
        "{}",
        super::gate(
            "D29",
            "replay index ranges over the rows a record inserts",
            "index ranges a record",
            sizes,
            ranges,
            "<= 1/mintPage of a page a row",
            read,
        )
    );
    if wrote && read {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
