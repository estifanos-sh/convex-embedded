//! A keyed container's fold (`../keyed.rs`): each op in commit order on the entries it names.

use crate::error::Error;

use super::super::keyed::Slots;
use super::super::op::Op;
use super::{unbuilt, Bound, Content, Fold, Inc};

impl Fold<'_> {
    /// One keyed op in commit order.
    pub(super) fn entry_op(&mut self, op: &Op) -> Result<(), Error> {
        let _ = op;
        Err(unbuilt(Content::Keyed))
    }

    /// Every chunk an op changed, one past `bound`'s bytes split in two by name, new numbers
    /// counted from `next`.
    pub(super) fn restock(
        &mut self,
        bound: &Bound,
        next: &mut Inc,
        version: u32,
        splits: &mut usize,
    ) -> Result<Vec<Slots>, Error> {
        let _ = (bound, next, version, splits);
        Ok(Vec::new())
    }
}
