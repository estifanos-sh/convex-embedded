mod kinds;
mod meta;

pub(crate) use kinds::Kinds;
pub use meta::Move;
pub(crate) use meta::{Grant, Kept, Replica};

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn engine(error: sequence::Error) -> crate::error::StorageError {
    use crate::error::StorageError;
    match error {
        sequence::Error::Invalid(what) => StorageError::InvalidArgument(what),
        sequence::Error::Limit(bound) => {
            StorageError::Inadmissible(crate::types::Refusal::LimitExceeded, bound)
        }
        sequence::Error::Decode(refusal) => StorageError::Invariant(refusal.to_string()),
        sequence::Error::Mismatch(what) | sequence::Error::Absent(what) => {
            StorageError::Invariant(what)
        }
    }
}

/// docs/spec/sync/link.yaml, Failed; docs/spec/storage/end.md, Corrupt
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn followed(error: sequence::Error) -> crate::error::StorageError {
    match error {
        sequence::Error::Limit(_) => engine(error),
        other => crate::error::StorageError::undecoded("a followed record", other.to_string()),
    }
}
