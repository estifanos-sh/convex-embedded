//! docs/spec/storage/lsm.yaml, Built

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
    /// docs/spec/storage/lsm.yaml, Built
    const PER: usize = PAGE_BYTES / std::mem::size_of::<T>();

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn hold(&mut self, bytes: usize) {
        let room = (bytes.min(PAGE_BYTES) / std::mem::size_of::<T>()).max(1);
        Self::first(&mut self.pages, room);
    }

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn first(pages: &mut Vec<Vec<T>>, room: usize) {
        match pages.first_mut() {
            Some(page) => page.reserve_exact(room.saturating_sub(page.len())),
            None => pages.push(Vec::with_capacity(room)),
        }
    }

    pub(crate) fn push(&mut self, item: T) {
        match self.pages.last_mut() {
            Some(page) if page.len() < Self::PER => {
                if page.len() == page.capacity() {
                    page.reserve_exact(page.len().clamp(1, Self::PER - page.len()));
                }
                page.push(item);
            }
            _ => {
                let mut page = Vec::with_capacity(Self::PER);
                page.push(item);
                self.pages.push(page);
            }
        }
        self.len += 1;
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// docs/spec/storage/lsm.yaml, Built
    #[cfg(feature = "counters")]
    pub(crate) fn held(&self) -> usize {
        self.pages.len()
    }

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn clear(&mut self) {
        self.pages.truncate(1);
        if let Some(page) = self.pages.first_mut() {
            page.clear();
        }
        self.len = 0;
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
