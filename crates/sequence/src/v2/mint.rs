//! The one mint walk (architecture v2 D11, §7): a record mints from its clock in one walk, its
//! fields in record order, each field's edits in order, and in each edit its inserted scalars,
//! placed items and move placements in order. The `k`-th minted id is `writer ‖ (clock + k)`.

use crate::id::{Id, Writer};

#[derive(Clone, Copy, Debug)]
pub struct Mint {
    pub writer: Writer,
    pub clock: u64,
}

impl Mint {
    #[must_use]
    pub const fn new(writer: Writer, clock: u64) -> Self {
        Self { writer, clock }
    }

    /// The first of `count` ids, the walk moved past them.
    pub fn take(&mut self, count: u32) -> Id {
        let first = Id {
            writer: self.writer,
            clock: self.clock,
        };
        self.clock += u64::from(count);
        first
    }
}
