//! docs/spec/fields/log.yaml

mod kinds;
mod meta;
mod names;
mod renames;

pub(crate) use kinds::Kinds;
pub use meta::{Asked, Move, Unshown};
pub use meta::{Cursor, Fed, Follow, Followed, Stand, Tail, TailRow};
pub(crate) use meta::{
    Deferred, Grant, Ground, Kept, Logged, Meta, Owed, Reach, Replica, Retired, Round, Typed,
    Unlanded, Window,
};
pub(crate) use names::Names;
pub(crate) use renames::Renames;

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
