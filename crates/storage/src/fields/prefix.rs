use sequence::v2::{Key, Tree};

use super::writes::Writes;

/// Where a field's records live in the store: each key's prefix, which a generation, a page's
/// key, a version or a counter extends.
pub(crate) struct Prefix {
    pub(crate) meta: Vec<u8>,
    pub(crate) order: Vec<u8>,
    pub(crate) view: Vec<u8>,
    pub(crate) gone: Vec<u8>,
    pub(crate) pending: Vec<u8>,
    pub(crate) steps: Vec<u8>,
}

/// The generation bit an overlay's pages sit under: canonical generations stay below it.
const OVERLAY: u32 = 1 << 31;

impl Prefix {
    /// The canonical generation after `generation`.
    pub(crate) const fn next(generation: u32) -> u32 {
        generation.wrapping_add(1) & !OVERLAY
    }

    /// The generation the overlay drawn on canonical generation `generation` writes its pages
    /// under.
    pub(crate) const fn overlay(generation: u32) -> u32 {
        generation | OVERLAY
    }

    fn tree(&self, tree: Tree) -> &[u8] {
        match tree {
            Tree::Order => &self.order,
            Tree::View | Tree::Marks | Tree::Directory => &self.view,
        }
    }

    /// The pages of `tree` in `generation`.
    pub(crate) fn pages(&self, tree: Tree, generation: u32) -> Vec<u8> {
        let mut key = self.tree(tree).to_vec();
        key.extend_from_slice(&generation.to_be_bytes());
        key
    }

    /// The row of page `key` in `generation`.
    pub(crate) fn page(&self, generation: u32, key: &Key) -> Vec<u8> {
        let mut out = value::Writer::new();
        key.write(&mut out);
        let mut row = self.pages(key.position.tree, generation);
        row.extend_from_slice(&out.finish());
        row
    }

    /// `prefix` extended by a seq, a version or a counter.
    pub(crate) fn at(prefix: &[u8], at: u64) -> Vec<u8> {
        let mut key = prefix.to_vec();
        key.extend_from_slice(&at.to_be_bytes());
        key
    }

    /// The key past every key `prefix` starts.
    pub(crate) fn end(prefix: &[u8]) -> Vec<u8> {
        let mut out = prefix.to_vec();
        while let Some(last) = out.pop() {
            if last < 0xFF {
                out.push(last + 1);
                return out;
            }
        }
        vec![0xFF; prefix.len() + 1]
    }

    /// Delete generation `generation`'s pages.
    pub(crate) fn clear(&self, generation: u32, staged: &mut Writes) {
        for tree in [Tree::Order, Tree::View] {
            let pages = self.pages(tree, generation);
            staged.range(pages.clone(), Self::end(&pages));
        }
    }

    /// Every range a field's records sit in but its meta.
    pub(crate) fn ranges(&self) -> [&Vec<u8>; 5] {
        [
            &self.order,
            &self.view,
            &self.gone,
            &self.pending,
            &self.steps,
        ]
    }
}
