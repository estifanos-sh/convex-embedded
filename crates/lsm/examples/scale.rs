//! `scale`: the quadratics audit's eleventh item, held. A memtable keeps its range deletions in a
//! persistent tree, so one more deletion copies the path it changes and a read past them visits a
//! logarithm of them, where a list copied whole by each deletion cost every deletion before it.
//! Each is counted on the allocator at `n` and `10n` deletions held in one memtable, and is flat
//! when its allocations at `10n` are at most twice those at `n`.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]

use std::ops::Bound;
use std::process::ExitCode;
use std::sync::Arc;

use lsm::{Engine, Error, MemoryIo, Order};

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

fn key(at: u32) -> Vec<u8> {
    format!("k{at:08}").into_bytes()
}

/// The allocations of one more range deletion committed, and of one scan across every range,
/// with `n` held.
fn deletions(n: u32) -> Result<(u64, u64), Error> {
    let engine = Arc::new(Engine::open(Arc::new(MemoryIo::new()), "scale")?);
    for at in 0..n {
        let mut txn = engine.transaction();
        txn.write(key(2 * at), vec![1]);
        txn.delete_range(key(2 * at + 1), key(2 * at + 2));
        txn.commit(false)?;
    }
    let (deleted, committed) = HEAP.measure(|| {
        let mut txn = engine.transaction();
        txn.delete_range(key(2 * n + 1), key(2 * n + 2));
        txn.commit(false)
    });
    committed?;
    let txn = engine.transaction();
    let (read, scanned) = HEAP.measure(|| {
        txn.visit(
            Bound::Included(&key(n)),
            Bound::Unbounded,
            Order::Asc,
            1,
            &mut |_, _| {},
        )
    });
    scanned?;
    Ok((deleted.blocks, read.blocks))
}

fn main() -> ExitCode {
    let (small, large) = match (deletions(1_000), deletions(10_000)) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("scale: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut flat = true;
    for (name, small, large) in [("delete", small.0, large.0), ("read", small.1, large.1)] {
        let held = large <= 2 * small.max(1);
        flat &= held;
        println!(
            "gate {{\"item\":\"11\",\"gate\":\"ranges {name}\",\"unit\":\"allocations\",\"n\":1000,\"m\":10000,\"at\":{small},\"atM\":{large},\"bound\":\"<= 2x\",\"pass\":{held}}}"
        );
    }
    if flat {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
