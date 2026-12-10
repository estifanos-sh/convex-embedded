//! The device's field log (docs/spec/fields/log.yaml): each collaborative field a device writes
//! keeps the rows it knows in arrival order and folds them on demand; the application's row holds
//! the rendered value.

mod kinds;
mod meta;
mod names;
mod renames;

pub(crate) use kinds::Kinds;
pub use meta::{Asked, Unshown};
pub use meta::{Cursor, Fed, Follow, Followed, Stand, Tail, TailRow};
pub(crate) use meta::{
    Deferred, Grant, Ground, Kept, Logged, Meta, Owed, Reach, Replica, Retired, Round, Typed,
    Unlanded, Window,
};
pub(crate) use names::Names;
pub(crate) use renames::Renames;

/// The engine's failure as the store answers it: a write the API refuses, a bound crossed, or a
/// state that does not hold what the engine expected.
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
