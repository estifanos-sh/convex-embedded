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
        let item = match self.pages.last_mut() {
            Some(page) => match page.push_within_capacity(item) {
                Ok(_) => {
                    self.len += 1;
                    return;
                }
                Err(item) => item,
            },
            None => item,
        };
        let mut page = Vec::with_capacity(Self::PER);
        page.push(item);
        self.pages.push(page);
        self.len += 1;
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn get(&self, at: usize) -> Option<&T> {
        self.pages.get(at / Self::PER)?.get(at % Self::PER)
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.pages.iter().flatten()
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
