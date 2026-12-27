//! docs/spec/storage/layout.md, Data

mod layout;
mod paths;
mod records;

use value::Refusal;

use crate::StorageError;

pub(crate) use layout::Data;
pub(crate) use paths::{at_path, put_path, put_paths, within};
pub(crate) use records::{Records, Sink};

pub(crate) type Fields = value::Object;

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unread(refusal: Refusal) -> StorageError {
    StorageError::unread("a stored document", &refusal)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unpulled(refusal: Refusal) -> StorageError {
    StorageError::undecoded("a pulled row", refusal.to_string())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unbatched(refusal: Refusal) -> StorageError {
    StorageError::undecoded("a batch's document", refusal.to_string())
}
