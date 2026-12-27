//! docs/spec/storage/layout.md, Json; docs/engineering/size.yaml, Serialization

mod decode;
mod encode;
mod stream;
mod tagged;
mod write;

use std::collections::BTreeMap;

use serde::de;
pub use serde_json::Value as Json;
pub use serde_json::value::RawValue as Raw;

use crate::StorageError;

pub use decode::{Decoder, Seed, value};
pub use encode::{encode, encode_into, shared};
pub use stream::{fields, items};
pub use write::{node_size, numeral, size, text, text_size, write, write_text};

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid(what: &str) -> StorageError {
    StorageError::Decode {
        expected: "Convex JSON",
        index: 0,
        got: what.to_owned(),
    }
}

/// docs/spec/runtime/engine.yaml, Encoded
pub const NESTED: &str = "a value nests past the depth limit";

fn nested<E: de::Error>(depth: usize) -> Result<usize, E> {
    if depth >= ::value::Limits::VALUE_NESTING {
        return Err(E::custom(NESTED));
    }
    Ok(depth + 1)
}

pub fn read(text: &str) -> Result<Json, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not JSON"))
}

pub fn object(text: &str) -> Result<BTreeMap<String, &Raw>, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not a JSON object"))
}

pub fn array(text: &str) -> Result<Vec<&Raw>, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not a JSON array"))
}
