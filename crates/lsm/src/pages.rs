//! docs/spec/storage/lsm.yaml, Built, Slabs

use std::ops::{Index, IndexMut};

const PAGE_BYTES: usize = 16_384;

/// Fixed-size items in pages of `BYTES`, which never move once whole.
pub(crate) struct Pages<T, const BYTES: usize = PAGE_BYTES> {
    pages: Vec<Vec<T>>,
    len: usize,
}

impl<T, const BYTES: usize> Default for Pages<T, BYTES> {
    fn default() -> Self {
        Self {
            pages: Vec::new(),
            len: 0,
        }
    }
}

impl<T> Pages<T> {
    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn first(pages: &mut Vec<Vec<T>>, room: usize) {
        match pages.first_mut() {
            Some(page) => page.reserve_exact(room.saturating_sub(page.len())),
            None => pages.push(Vec::with_capacity(room)),
        }
    }
}

impl<T, const BYTES: usize> Pages<T, BYTES> {
    /// docs/spec/storage/lsm.yaml, Built
    const PER: usize = BYTES / std::mem::size_of::<T>();

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn hold(&mut self, bytes: usize) {
        let room = (bytes.min(BYTES) / std::mem::size_of::<T>()).max(1);
        Pages::<T>::first(&mut self.pages, room);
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

    /// The items its pages have room for.
    pub(crate) fn room(&self) -> usize {
        let first = self.pages.first().map_or_default(Vec::capacity);
        first + self.pages.len().saturating_sub(1) * Self::PER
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

impl<T, const BYTES: usize> Index<usize> for Pages<T, BYTES> {
    type Output = T;

    fn index(&self, at: usize) -> &T {
        &self.pages[at / Self::PER][at % Self::PER]
    }
}

impl<T, const BYTES: usize> IndexMut<usize> for Pages<T, BYTES> {
    fn index_mut(&mut self, at: usize) -> &mut T {
        &mut self.pages[at / Self::PER][at % Self::PER]
    }
}

/// Runs of bytes laid whole, in slabs made once at their size.
///
/// docs/spec/storage/lsm.yaml, Slabs, Backlog
#[derive(Default)]
pub(crate) struct Slabs {
    made: Vec<Vec<u8>>,
    /// The bytes the slabs' regions reserve.
    pub(crate) reserved: usize,
    pub(crate) laid: usize,
}

impl Slabs {
    /// Ensures the last slab has room for `need` bytes, making one of `size`, or `need` if more.
    pub(crate) fn hold(&mut self, need: usize, size: usize) {
        let spare = self
            .made
            .last()
            .map_or_default(|slab| slab.capacity() - slab.len());
        if spare < need {
            let made = Vec::with_capacity(size.max(need));
            self.reserved += value::region::reserved(made.capacity());
            self.made.push(made);
        }
    }

    /// Lays `bytes` whole, answering their slab and place in it. A place lies within its slab's
    /// capacity, never at its end, so it is under `size` where that bounds `bytes`, and zero in a
    /// larger slab.
    pub(crate) fn lay(&mut self, bytes: &[u8], size: usize) -> (usize, usize) {
        self.hold(bytes.len().max(1), size);
        let slab = self.made.len() - 1;
        let laid = &mut self.made[slab];
        let at = laid.len();
        laid.extend_from_slice(bytes);
        self.laid += bytes.len();
        (slab, at)
    }

    pub(crate) fn get(&self, slab: usize, at: usize, len: usize) -> &[u8] {
        &self.made[slab][at..at + len]
    }

    /// The slabs, the last trimmed to what it holds.
    pub(crate) fn finish(&mut self) -> Box<[Vec<u8>]> {
        if let Some(last) = self.made.last_mut() {
            self.reserved -= value::region::reserved(last.capacity());
            last.shrink_to_fit();
            self.reserved += value::region::reserved(last.capacity());
        }
        std::mem::take(&mut self.made).into_boxed_slice()
    }
}
