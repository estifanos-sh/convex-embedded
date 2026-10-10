//! A segment's block index: where each block lies in its file, and its first and last keys. The
//! keys lie end to end in shared pages rather than in two allocations a block, and the places in
//! fixed-size pages, so the index holds its key bytes and 32 bytes a block, and grows by at most a
//! page in any one step, however large the segment.

use crate::frame::length;
use crate::pages::Pages;

/// Bytes a page of keys holds; a block whose keys are longer gets a page of its own.
const KEY_PAGE: usize = 16_384;

#[derive(Default)]
pub(crate) struct Index {
    places: Pages<Place>,
    keys: Vec<Vec<u8>>,
}

struct Place {
    at: u64,
    size: u32,
    /// The page holding its keys, where they start there, and the lengths of the first and last.
    page: u32,
    start: u32,
    first: u32,
    last: u32,
}

impl Index {
    /// Adds the block at `at` of `size` bytes, holding keys from `first` to `last`. A page is
    /// never grown past what it was made with, so the keys already held never move.
    pub(crate) fn push(&mut self, first: &[u8], last: &[u8], at: u64, size: u32) {
        let need = first.len() + last.len();
        let fits = self
            .keys
            .last()
            .is_some_and(|page| page.capacity() - page.len() >= need);
        if !fits {
            self.keys.push(Vec::with_capacity(need.max(KEY_PAGE)));
        }
        let page = self.keys.len() - 1;
        let keys = &mut self.keys[page];
        let start = keys.len();
        keys.extend_from_slice(first);
        keys.extend_from_slice(last);
        self.places.push(Place {
            at,
            size,
            page: length(page),
            start: length(start),
            first: length(first.len()),
            last: length(last.len()),
        });
    }

    pub(crate) fn len(&self) -> usize {
        self.places.len()
    }

    /// Where block `number` starts in the file.
    pub(crate) fn at(&self, number: usize) -> u64 {
        self.places[number].at
    }

    /// The bytes block `number` takes in the file.
    pub(crate) fn size(&self, number: usize) -> u32 {
        self.places[number].size
    }

    pub(crate) fn first(&self, number: usize) -> &[u8] {
        let place = &self.places[number];
        let start = place.start as usize;
        &self.keys[place.page as usize][start..start + place.first as usize]
    }

    pub(crate) fn last(&self, number: usize) -> &[u8] {
        let place = &self.places[number];
        let start = (place.start + place.first) as usize;
        &self.keys[place.page as usize][start..start + place.last as usize]
    }
}
