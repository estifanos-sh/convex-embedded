//! A field's writer dictionary: every writer whose record the field folded, by the index its keys
//! name. A key spells a writer as its index, one or two bytes, where a chunk or a row once spelled
//! all 17 bytes of every writer it named.
//!
//! The fold gives an index, at the fold of a writer's first record, in fold order from 0, and
//! never takes one back. A push writes none of it: an entry is a document of its own, (field,
//! writer) to index, which the fold writes once a writer and reads by point, and the count given
//! is held in the field's control, which the fold writes already. A chunk reads without it, for
//! keys compare by index; a check reads the writer's own entry, one point read, only until its
//! writer has an index, and a record minted before that names it by name (`key::Who`).

use rustc_hash::FxHashMap;

use crate::id::Writer;

#[derive(Clone, Debug, Default)]
pub struct Writers {
    index: FxHashMap<Writer, u32>,
    given: u32,
}

impl Writers {
    #[must_use]
    pub fn get(&self, writer: &Writer) -> Option<u32> {
        self.index.get(writer).copied()
    }

    /// The writer's index, given now if it has none.
    pub fn admit(&mut self, writer: Writer) -> u32 {
        if let Some(index) = self.index.get(&writer) {
            return *index;
        }
        let index = self.given;
        self.given += 1;
        self.index.insert(writer, index);
        index
    }

    #[must_use]
    pub const fn given(&self) -> u32 {
        self.given
    }
}
