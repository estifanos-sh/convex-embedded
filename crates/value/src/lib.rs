//! The product's one binary encoding: the codec runtime every generated call is written with, and
//! the Convex [`Value`] every document, row, argument and result crosses a boundary as.

// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod reader;
mod shape;
#[cfg(all(feature = "testkit", not(target_arch = "wasm32")))]
pub mod testkit;
mod value;
mod writer;

use std::fmt;

pub use reader::Reader;
pub use shape::Shape;
pub use value::{Value, MAX_DEPTH};
pub use writer::Writer;

/// Bytes that are not the canonical encoding of what they were read as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub at: usize,
    pub expected: &'static str,
}

impl Refusal {
    #[cold]
    #[inline(never)]
    #[must_use]
    pub fn operation() -> Self {
        Self {
            at: 0,
            expected: "a declared operation",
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
