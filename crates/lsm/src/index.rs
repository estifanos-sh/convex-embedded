//! A segment's block index: where each block lies in its file, and its first key. The keys lie
//! end to end in shared pages rather than in an allocation a block, and the places in fixed-size
//! pages, so the index holds its key bytes and 28 bytes a block, and grows by at most a page in
//! any one step, however large the segment. A block's last key is written to the file, as the
//! segment's format holds it, and kept only while the segment is built: a read finds a key's
//! block by the first keys alone, and a key past a block's last reads that block and finds
//! nothing there, which its filter makes rare.

use crate::frame::length;
use crate::pages::Pages;

/// Bytes a page of keys holds; a key longer gets a page of its own.
const KEY_PAGE: usize = 16_384;

/// Keys end to end in pages that never grow past what they were made with, so the keys already
/// held never move.
#[derive(Default)]
pub(crate) struct Keys {
    places: Pages<Key>,
    pages: Vec<Vec<u8>>,
}

struct Key {
    page: u32,
    start: u32,
    len: u32,
}

impl Keys {
    pub(crate) fn push(&mut self, key: &[u8]) {
        let fits = self
            .pages
            .last()
            .is_some_and(|page| page.capacity() - page.len() >= key.len());
        if !fits {
            self.pages.push(Vec::with_capacity(key.len().max(KEY_PAGE)));
        }
        let page = self.pages.len() - 1;
        let keys = &mut self.pages[page];
        let start = keys.len();
        keys.extend_from_slice(key);
        self.places.push(Key {
            page: length(page),
            start: length(start),
            len: length(key.len()),
        });
    }

    pub(crate) fn get(&self, number: usize) -> &[u8] {
        let place = &self.places[number];
        let start = place.start as usize;
        &self.pages[place.page as usize][start..start + place.len as usize]
    }
}

#[derive(Default)]
pub(crate) struct Index {
    places: Pages<Place>,
    firsts: Keys,
}

struct Place {
    at: u64,
    size: u32,
}

impl Index {
    /// Adds the block at `at` of `size` bytes, whose first key is `first`.
    pub(crate) fn push(&mut self, first: &[u8], at: u64, size: u32) {
        self.firsts.push(first);
        self.places.push(Place { at, size });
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
        self.firsts.get(number)
    }
}
