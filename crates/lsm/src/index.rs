//! A segment's block index: where each block lies in its file, and its first key. The keys lie
//! end to end in shared pages rather than in an allocation a block, and the places in fixed-size
//! pages, so the index holds its key bytes and 28 bytes a block, and grows by at most a page in
//! any one step, however large the segment. A block's last key is written to the file, as the
//! segment's format holds it, and kept only while the segment is built: a read finds a key's
//! block by the first keys alone, and a key past a block's last reads that block and finds
//! nothing there, which its filter makes rare.
//!
//! A sealed index also keeps each first key's normalized word: the eight bytes past the prefix
//! every first key shares, big-endian, zero-padded. Words order as their keys do wherever they
//! differ, so a search compares words, branch-free, and compares whole keys only among the blocks
//! whose words tie with the key's (Graefe's "poor man's normalized keys").

use std::cmp::Ordering;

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
    /// The prefix every first key shares, once sealed.
    prefix: Vec<u8>,
    /// Each block's normalized word, once sealed.
    words: Pages<u64>,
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

    /// Normalizes block `number`'s first key, once every block is pushed: each block in turn
    /// from the first, so a builder seals its index a bounded slice at a time.
    pub(crate) fn seal(&mut self, number: usize) {
        if number == 0 {
            let last = self.first(self.len() - 1);
            let first = self.first(0);
            let shared = first.iter().zip(last).take_while(|(a, b)| a == b).count();
            self.prefix = first[..shared].to_vec();
        }
        let word = word(&self.first(number)[self.prefix.len()..]);
        self.words.push(word);
    }

    /// The first block whose first key is past `key`, or is `key` itself unless `inclusive`:
    /// the end of the blocks before it. The index is sealed.
    pub(crate) fn bound(&self, key: &[u8], inclusive: bool) -> usize {
        let prefix = &*self.prefix;
        let lead = key.get(..prefix.len()).unwrap_or(key);
        match lead.cmp(&prefix[..lead.len()]) {
            Ordering::Less => return 0,
            Ordering::Greater => return self.words.len(),
            Ordering::Equal if lead.len() < prefix.len() => return 0,
            Ordering::Equal => {}
        }
        let rest = &key[prefix.len()..];
        let word = word(rest);
        let mut high = word
            .checked_add(1)
            .map_or(self.words.len(), |past| self.rank(past));
        let mut low = self.rank(word);
        while low < high {
            let middle = low + (high - low) / 2;
            let held = &self.first(middle)[prefix.len()..];
            if held < rest || (inclusive && held == rest) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// How many words lie below `word`, found without a branch on the words.
    fn rank(&self, word: u64) -> usize {
        let words = &self.words;
        let mut size = words.len();
        if size == 0 {
            return 0;
        }
        let mut base = 0;
        while size > 1 {
            let half = size / 2;
            let middle = base + half;
            base = if words[middle] < word { middle } else { base };
            size -= half;
        }
        base + usize::from(words[base] < word)
    }
}

/// The first eight bytes of `key`, big-endian and zero-padded: a key orders below another
/// whenever its word does.
fn word(key: &[u8]) -> u64 {
    let mut bytes = [0; 8];
    let take = key.len().min(8);
    bytes[..take].copy_from_slice(&key[..take]);
    u64::from_be_bytes(bytes)
}
