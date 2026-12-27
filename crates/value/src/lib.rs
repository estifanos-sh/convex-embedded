//! docs/spec/runtime/value.yaml, Encoded; docs/spec/runtime/value.yaml, Unbuilt

#![feature(ascii_char, ascii_char_variants)]
// docs/engineering/shape.yaml, Types
#![deny(clippy::unwrap_used, clippy::expect_used)]

mod backoff;
mod codes;
mod digest;
mod domain;
mod encoded;
mod entries;
mod entropy;
mod hosted;
mod ident;
mod json;
mod large;
mod lax;
mod limits;
mod message;
mod minted;
mod object;
mod parts;
mod reach;
mod reader;
pub mod region;
mod row;
mod shape;
mod shared;
mod shown;
mod sip;
mod tag;
#[cfg(feature = "counters")]
pub mod tally;
mod time;
mod validate;
mod value;
mod writer;

use std::fmt;

/// docs/spec/sync/link.yaml, Decoded
#[cfg(feature = "counters")]
pub static WALKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub use backoff::Backoff;
pub use codes::{Codes, Stated};
pub use digest::{Digest, Domain, Hasher, Hex, Keyed, Spelled};
pub use encoded::Encoded;
pub use entries::Entries;
pub use entropy::Entropy;
pub use hosted::{Hosted, Undecoded};
pub use ident::{DocId, MutationId, QueryKey, RingId, RowKey, Scope, TableId, Version};
pub use large::Large;
pub use lax::Lax;
pub use limits::{Clocks, Limits};
pub use message::Message;
pub use minted::Minted;
pub use object::Object;
pub use parts::Parts;
pub use reach::Reach;
pub use reader::Reader;
pub use row::RowId;
pub use shape::{Fields, Shape};
pub use shared::Shared;
pub use sip::Sip;
pub use tag::Tag;
pub use time::{Mono, Time, Wall};
pub use validate::{Mismatch, Owned, Validator};
pub use value::{Names, Path, Value};
pub use writer::Writer;

/// docs/spec/storage/lsm.yaml, Counted
#[macro_export]
macro_rules! count {
    ($name:ident) => {
        $crate::count!($name, 1)
    };
    ($name:ident, $by:expr) => {{
        #[cfg(feature = "counters")]
        $crate::tally::add($crate::tally::Counter::$name, $by as u64);
    }};
}

/// docs/spec/runtime/value.yaml, Faults
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub at: usize,
    pub expected: &'static str,
    pub fault: Fault,
}

/// docs/spec/runtime/value.yaml, Faults
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// docs/spec/runtime/value.yaml, Faults
    Truncated,
    /// docs/spec/runtime/value.yaml, Faults
    NonCanonical,
    /// docs/spec/runtime/value.yaml, Faults
    Overflow,
    /// docs/spec/runtime/value.yaml, Faults
    Surplus,
    /// docs/spec/runtime/value.yaml, Faults
    Malformed,
}

impl Refusal {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn operation() -> Self {
        Self {
            at: 0,
            expected: "a declared operation",
            fault: Fault::Malformed,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "binding message: expected {} at byte {}",
            self.expected, self.at
        )
    }
}

impl std::error::Error for Refusal {}
