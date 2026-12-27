//! docs/spec/storage/end.md, Corrupt

use sequence::chunk::key::{El, Inc};

use crate::error::StorageError;

/// docs/spec/storage/lsm.yaml, Counted
#[cfg(feature = "counters")]
pub static LOOKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn lost(what: &str) -> StorageError {
    StorageError::Invariant(format!("the held view holds no {what}"))
}

pub(super) fn inc_of(run: &[El]) -> Result<Inc, StorageError> {
    run.first()
        .and_then(El::incarnation)
        .ok_or_else(|| lost("incarnation of a key"))
}
