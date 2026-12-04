//! The binary codec and the Convex `Value` every boundary crosses.
//!
//! The codec runtime every generated call is written with, and the Convex [`Value`] every document,
//! row, argument and result crosses a boundary as, kept in one representation inside the system.
//!
//! Architecture: `docs/content/architecture/crates/value.md`.

#![feature(ascii_char, ascii_char_variants)]
// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

mod codes;
mod digest;
mod domain;
mod encoded;
mod entries;
mod entropy;
mod hosted;
mod json;
mod large;
mod lax;
mod limits;
mod message;
mod minted;
mod object;
mod parts;
mod reader;
pub mod region;
mod row;
mod shape;
mod shared;
mod sip;
mod tag;
mod time;
mod validate;
mod value;
mod writer;

use std::fmt;

pub use codes::{Codes, Stated};
pub use digest::{Digest, Domain, Hasher, Hex, Keyed};
pub use encoded::Encoded;
pub use entries::Entries;
pub use entropy::Entropy;
pub use hosted::{Hosted, Undecoded};
pub use large::Large;
pub use lax::Lax;
pub use limits::{Clocks, Limits};
pub use message::Message;
pub use minted::Minted;
pub use object::Object;
pub use parts::Parts;
pub use reader::Reader;
pub use row::RowId;
pub use shape::{Fields, Shape};
pub use shared::Shared;
pub use sip::Sip;
pub use tag::Tag;
pub use time::Time;
pub use validate::Validator;
pub use value::{Names, Value};
pub use writer::Writer;

/// Bytes that are not the canonical encoding of what they were read as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub at: usize,
    pub expected: &'static str,
    pub fault: Fault,
}

/// What kind of wrong a refused byte string is, which a codec with its own refusal vocabulary
/// (a merge frame's) names in its own words. TypeScript's `Reader` classifies alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The bytes end before what they declare.
    Truncated,
    /// A second spelling of a value that has one: a trailing zero group, a leading zero, keys out
    /// of order.
    NonCanonical,
    /// Canonically spelled, but past the width the field holds.
    Overflow,
    /// Bytes after the end of the message.
    Trailing,
    /// Anything else: a tag, a boolean or text out of range.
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
