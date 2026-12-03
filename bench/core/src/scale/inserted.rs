//! `inserted`: what the device's meter predicts a record's replay writes past its rows once the
//! record inserted `n` and `10n` rows of a table no collaborative value names, each `ROW` bytes
//! long (docs/spec/runtime/limits/transactions.yaml, Predicted, Replay), against plain Convex,
//! whose mutation writes its rows alone: a replicated insert writes beside its row only its share of
//! the `mints` page its counter falls in (docs/spec/fields/lineage.yaml, Filed), so the record
//! writes at most `1 / mintPage` of a page a row past what it writes once, and reads no row it
//! inserted again and its consecutive counters' pages in one range, so it spends no index range a
//! row past what it reads once, as plain Convex's insert reads none. A record whose arguments name
//! `n` and `10n` ids minted under one prefix binds them in one lookup reading one index range for
//! the run of pages they reach and one document a page (docs/spec/fields/lineage.yaml, Shared).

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
                "inserted: {grown} documents written past the rows for {rows} more rows: {pages} pages, the rest {}; {ranged} index ranges more",
                grown.saturating_sub(pages),
            );
            (
                (small[3], large[3]),
                (small[0], large[0]),
                grown <= pages,
                ranged == 0,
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
            "none a row: one range a run of pages",
            read,
        )
    );
    let bound = binding(n);
    if wrote && read && bound {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The binding of a record naming `n` and `10n` consecutive minted ids: the lookup's index ranges
/// stay its load and one range, and it reads a document for each page the ids reach.
fn binding(n: usize) -> bool {
    let sizes = (n as u64, 10 * n as u64);
    let page = Limits::MINT_PAGE as u64;
    let (small, large) = (kernel::meter_bound(n, 1), kernel::meter_bound(10 * n, 1));
    let told = |predicted: &Result<[u64; 3], String>| match predicted {
        Ok([ranges, documents, bytes]) => format!("[{ranges}, {documents}, {bytes}]"),
        Err(refused) => refused.clone(),
    };
    println!(
        "inserted: [index ranges, documents read, bytes read] a record's binding of {n} minted ids {}, {} ids {}; {} and {} pages",
        told(&small),
        10 * n,
        told(&large),
        sizes.0.div_ceil(page),
        sizes.1.div_ceil(page),
    );
    let (ranges, documents, flat, paged) = match (&small, &large) {
        (Ok(small), Ok(large)) => (
            (small[0], large[0]),
            (small[1], large[1]),
            small[0] == large[0],
            small[1] <= sizes.0.div_ceil(page) && large[1] <= sizes.1.div_ceil(page),
        ),
        _ => ((0, 0), (0, 0), false, false),
    };
    println!(
        "{}",
        super::gate(
            "D29",
            "binding index ranges over the minted ids a record names",
            "index ranges a record",
            sizes,
            ranges,
            "none an id: one range a run of pages",
            flat,
        )
    );
    println!(
        "{}",
        super::gate(
            "D29",
            "binding documents read over the minted ids a record names",
            "documents a record",
            sizes,
            documents,
            "one a page",
            paged,
        )
    );
    flat && paged
}
