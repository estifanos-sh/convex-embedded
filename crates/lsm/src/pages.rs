//! A growing list kept in fixed-size pages: a push allocates at most one page and never moves
//! what the list holds, so a segment's block index, filter and key hashes grow by a bounded
//! amount in any one step, however large the segment.

use std::ops::{Index, IndexMut};

const PAGE_BYTES: usize = 16_384;

pub(crate) struct Pages<T> {
    pages: Vec<Vec<T>>,
    len: usize,
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self {
            pages: Vec::new(),
            len: 0,
        }
    }
}

impl<T> Pages<T> {
    /// Items a page holds; every item kept in pages is far smaller than a page.
    const PER: usize = PAGE_BYTES / std::mem::size_of::<T>();

    pub(crate) fn push(&mut self, item: T) {
        if self.pages.last().is_none_or(|page| page.len() == Self::PER) {
            self.pages.push(Vec::with_capacity(Self::PER));
        }
        if let Some(page) = self.pages.last_mut() {
            page.push(item);
            self.len += 1;
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn get(&self, at: usize) -> Option<&T> {
        self.pages.get(at / Self::PER)?.get(at % Self::PER)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.pages.iter().flatten()
    }

    /// The first position `before` rejects; `before` holds for a prefix of the items.
    pub(crate) fn partition_point(&self, before: &dyn Fn(&T) -> bool) -> usize {
        let page = self
            .pages
            .partition_point(|page| page.last().is_some_and(before));
        self.pages.get(page).map_or(self.len, |held| {
            page * Self::PER + held.partition_point(before)
        })
    }
}

impl<T> Index<usize> for Pages<T> {
    type Output = T;

    fn index(&self, at: usize) -> &T {
        &self.pages[at / Self::PER][at % Self::PER]
    }
}

impl<T> IndexMut<usize> for Pages<T> {
    fn index_mut(&mut self, at: usize) -> &mut T {
        &mut self.pages[at / Self::PER][at % Self::PER]
    }
}
