//! `memory`: what a device holds resident for its followed fields and what opening one costs it, on
//! the counting allocator (`fixture/field.rs`).

use std::path::Path;
use std::process::ExitCode;

use storage::StorageError;

use crate::fixture::fresh;
use crate::HEAP;

/// `bytes` in MiB, for a report.
#[expect(clippy::cast_precision_loss, reason = "a reading in MiB")]
pub(crate) fn mib(bytes: impl TryInto<i64>) -> f64 {
    bytes.try_into().unwrap_or(i64::MAX) as f64 / 1_048_576.0
}

/// The process's live heap bytes.
fn live() -> i64 {
    HEAP.process().live
}

/// What dropping `store` frees: everything the store, its field store and caches hold. The
/// harness's own bookkeeping (what it showed, its handlers' intents) is not the device's.
pub(crate) fn held<T>(store: T) -> i64 {
    let before = live();
    drop(store);
    before - live()
}

fn rows(_dir: &Path) -> Result<(), StorageError> {
    Ok(())
}

pub(crate) fn run(dir: &Path) -> ExitCode {
    match rows(dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
