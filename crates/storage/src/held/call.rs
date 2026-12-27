//! docs/spec/fields/held.yaml, Sized

use crate::error::StorageError;

/// docs/spec/fields/log.yaml, Bounded
const ROW_DOCUMENT: usize = 512;

/// docs/spec/fields/held.yaml, Sized
const RECORD_FRAME: usize = 33;

/// docs/spec/fields/held.yaml, Sized
const ROW_BOUND: usize = (1 << 20) - ROW_DOCUMENT;

/// docs/spec/fields/held.yaml, Sized
pub fn sized(row: &[u8]) -> Result<(), StorageError> {
    let bytes = row.len() + RECORD_FRAME;
    if bytes > ROW_BOUND {
        return Err(oversized(bytes));
    }
    Ok(())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn oversized(bytes: usize) -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        format!(
            "a collaborative record's row of {bytes} bytes is past the {ROW_BOUND}-byte document bound"
        ),
    )
}
