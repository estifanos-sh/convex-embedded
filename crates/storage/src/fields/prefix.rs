use sequence::v2::{Key, Position, Tree};
use value::Refusal;

use super::writes::Writes;

/// Where a field's records live in the store: each key's prefix, which a generation, a page's
/// key, a version or a counter extends.
pub(crate) struct Prefix {
    pub(crate) meta: Vec<u8>,
    pub(crate) order: Vec<u8>,
    pub(crate) view: Vec<u8>,
    pub(crate) gone: Vec<u8>,
    pub(crate) runs: Vec<u8>,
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
            Tree::View | Tree::Marks | Tree::Directory | Tree::Starts => &self.view,
        }
    }

    /// The pages of `tree` in `generation`.
    pub(crate) fn pages(&self, tree: Tree, generation: u32) -> Vec<u8> {
        let mut key = self.tree(tree).to_vec();
        key.extend_from_slice(&generation.to_be_bytes());
        key
    }

    /// The run index of container `container` in `generation`.
    pub(crate) fn runs(&self, generation: u32, container: u32) -> Vec<u8> {
        let mut key = self.runs.clone();
        key.extend_from_slice(&generation.to_be_bytes());
        key.extend_from_slice(&container.to_be_bytes());
        key
    }

    /// The rows of every version of the node at `position` in `generation`.
    pub(crate) fn position(
        &self,
        generation: u32,
        position: &Position,
    ) -> Result<Vec<u8>, Refusal> {
        self.row(position.tree, generation, &|out| position.write(out))
    }

    /// The row of page `key` in `generation`.
    pub(crate) fn page(&self, generation: u32, key: &Key) -> Result<Vec<u8>, Refusal> {
        self.row(key.position.tree, generation, &|out| key.write(out))
    }

    /// The pages of `tree` in `generation` then what `write` spells, built at its exact size.
    fn row(
        &self,
        tree: Tree,
        generation: u32,
        write: &dyn Fn(&mut value::Writer<'_>),
    ) -> Result<Vec<u8>, Refusal> {
        let mut measured = value::Writer::measure();
        write(&mut measured);
        let head = self.tree(tree);
        let at = head.len() + size_of::<u32>();
        let mut row = vec![0; at + measured.size()];
        row[..head.len()].copy_from_slice(head);
        row[head.len()..at].copy_from_slice(&generation.to_be_bytes());
        let mut filling = value::Writer::filling(&mut row[at..]);
        write(&mut filling);
        filling.filled().map(|_| row)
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

    /// Delete generation `generation`'s pages and run index.
    pub(crate) fn clear(&self, generation: u32, staged: &mut Writes) {
        let mut runs = self.runs.clone();
        runs.extend_from_slice(&generation.to_be_bytes());
        for pages in [
            self.pages(Tree::Order, generation),
            self.pages(Tree::View, generation),
            runs,
        ] {
            staged.range(pages.clone(), Self::end(&pages));
        }
    }

    /// Every range a field's records sit in but its meta.
    pub(crate) fn ranges(&self) -> [&Vec<u8>; 6] {
        [
            &self.order,
            &self.view,
            &self.gone,
            &self.runs,
            &self.pending,
            &self.steps,
        ]
    }
}
