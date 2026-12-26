//! docs/spec/fields/log.yaml

use crate::error::StorageError;

/// docs/spec/storage/outbox.md, Claim
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unclaimed() -> StorageError {
    StorageError::Invariant("a call's claim lays a clock below zero".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(in crate::store) fn pending(table: &str, row: &str, field: &str) -> StorageError {
    StorageError::Unheld(format!("{table}.{field} of {row}"))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn corrupt(what: &'static str) -> StorageError {
    StorageError::corrupt(what, "none".to_owned())
}

/// docs/spec/storage/end.md, Failed
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn fed(refusal: &impl std::fmt::Display) -> StorageError {
    StorageError::undecoded("a feed's row", refusal.to_string())
}

/// docs/spec/fields/merge.yaml, Unheld
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn refused_settled() -> StorageError {
    StorageError::Invariant("the log refused a row the device holds settled".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unfolded() -> StorageError {
    StorageError::Invariant(
        "a job's write of a field whose log this device, not replicating, does not hold".to_owned(),
    )
}

/// docs/spec/fields/log.yaml, Bounded
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn too_large(refusal: String) -> StorageError {
    StorageError::Inadmissible(crate::types::Refusal::LimitExceeded, refusal)
}

/// docs/spec/runtime/limits/fields.yaml, Counter
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn exhausted() -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        "a record whose counter or clock passes 2^53 - 1".to_owned(),
    )
}
