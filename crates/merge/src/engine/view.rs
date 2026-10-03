//! An author's frozen view: a mark's boundaries anchor to the scalars its author could see, asked
//! of the text's own order one scalar at a time.

use super::OpRef;

/// Whose view a mark's boundaries are frozen against: an operation's author.
#[derive(Clone, Copy)]
pub(super) struct Author<'a> {
    op: &'a OpRef,
}

impl<'a> Author<'a> {
    pub(super) const fn new(op: &'a OpRef) -> Self {
        Self { op }
    }

    /// Whether the author had merged `other`.
    pub(super) fn saw(self, other: &OpRef) -> bool {
        self.op.saw(other)
    }

    /// Whether `other` was in the author's document.
    pub(super) fn held(self, other: &OpRef) -> bool {
        self.op.saw(other)
    }
}
