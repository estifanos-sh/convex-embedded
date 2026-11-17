//! The device's field log (docs/spec/fields/log.yaml): each collaborative field a device writes
//! keeps the rows it knows in arrival order and folds them on demand; the application's row holds
//! the rendered value.

mod kinds;
mod meta;
mod names;
mod renames;

#[cfg_attr(
    not(feature = "bench"),
    expect(unreachable_pub, reason = "the bench alone reaches it")
)]
pub use kinds::Kinds;
pub use meta::Unshown;
pub use meta::{Cursor, Fed, Follow, Followed, Tail, TailRow};
pub(crate) use meta::{
    Deferred, Grant, Kept, Logged, Meta, Owed, Refused, Replica, Retired, Typed, Unlanded,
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
        sequence::Error::Mismatch(what) | sequence::Error::Missing(what) => {
            StorageError::Invariant(what)
        }
        sequence::Error::Store(source) => match source.downcast::<StorageError>() {
            Ok(error) => *error,
            Err(other) => StorageError::Invariant(other.to_string()),
        },
        unreached @ sequence::Error::Unreached(..) => {
            StorageError::Invariant(unreached.to_string())
        }
    }
}
