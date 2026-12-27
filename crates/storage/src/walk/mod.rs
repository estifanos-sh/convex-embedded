//! docs/spec/fields/lineage.yaml, Row
//! docs/spec/storage/layout.md, Walk

mod measure;
mod trie;

use crate::error::StorageError;

pub(crate) use measure::{Measure, Named};
pub use trie::Walk;

pub type Bind<'a> = dyn FnMut(&[String], &str) -> Result<Option<String>, StorageError> + 'a;
