//! A tree's ops at the fold (arch/writers/wtree.md): not built yet, so a tree refuses.

use crate::error::Error;

use super::super::items::ItemId;
use super::super::op::Op;
use super::{unbuilt, Fold};

impl Fold<'_> {
    pub(super) fn node(
        &mut self,
        _op: &Op,
        _own: u32,
        _placed: &mut Vec<ItemId>,
    ) -> Result<(), Error> {
        Err(unbuilt(self.content))
    }

    pub(super) fn deepest(&mut self, _placed: &[ItemId]) -> Result<usize, Error> {
        Err(unbuilt(self.content))
    }
}
