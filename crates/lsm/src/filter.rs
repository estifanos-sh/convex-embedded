//! A blocked Bloom filter over a segment's keys: each key sets `PROBES` bits within one 64-byte
//! line chosen by its hash, so a query touches one cache line. At `BITS_PER_KEY` bits a key, a
//! key the segment does not hold passes about 1% of the time.

use crate::pages::Pages;

const LINE_BITS: u64 = 512;
const BITS_PER_KEY: u64 = 10;
const PROBES: u64 = 6;

/// The filter's bits, in 64-byte lines, each eight little-endian words, so its bytes are bit
/// `n` at byte `n / 8`, bit `n % 8`. The lines are paged, so a large filter is built and decoded
/// without one allocation of its whole size.
#[derive(Default)]
pub(crate) struct Filter {
    words: Pages<u64>,
}

/// Words a line holds.
pub(crate) const WORDS: usize = (LINE_BITS / 64) as usize;
/// Bytes a line holds.
const LINE: usize = (LINE_BITS / 8) as usize;

/// A 64-bit hash of `key`: FNV-1a folded through a `SplitMix64` finalizer, so every bit of the
/// result depends on every byte.
pub(crate) fn hash(key: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in key {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash = (hash ^ (hash >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    hash = (hash ^ (hash >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    hash ^ (hash >> 31)
}

impl Filter {
    /// The lines a filter over `keys` keys holds.
    pub(crate) fn lines(keys: usize) -> usize {
        usize::try_from((keys as u64 * BITS_PER_KEY).div_ceil(LINE_BITS).max(1)).unwrap_or(1)
    }

    /// Lines the filter holds so far.
    pub(crate) fn len(&self) -> usize {
        self.words.len() / WORDS
    }

    /// Words the filter holds so far.
    pub(crate) fn words(&self) -> usize {
        self.words.len()
    }

    /// Adds an empty word; a filter is grown to whole lines before a key is set.
    pub(crate) fn grow(&mut self) {
        self.words.push(0);
    }

    /// Sets the bits of the key whose hash is `hash`; every line is grown first.
    pub(crate) fn insert(&mut self, hash: u64) {
        let lines = self.len() as u64;
        for (word, mask) in Self::probes(hash, lines) {
            self.words[word] |= mask;
        }
    }

    pub(crate) fn decode(bytes: &[u8]) -> Self {
        let mut filter = Self::default();
        let whole = bytes.len() / LINE * LINE;
        for word in bytes[..whole].as_chunks::<8>().0 {
            filter.words.push(u64::from_le_bytes(*word));
        }
        filter
    }

    /// Appends word `at`'s bytes to `out`.
    pub(crate) fn write_word(&self, at: usize, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.words[at].to_le_bytes());
    }

    /// Whether the segment may hold the key whose hash is `hash`. An empty filter holds any.
    pub(crate) fn may_hold(&self, hash: u64) -> bool {
        let lines = self.len() as u64;
        if lines == 0 {
            return true;
        }
        Self::probes(hash, lines).all(|(word, mask)| self.words[word] & mask != 0)
    }

    /// The bits a key sets, as a word and the bit's mask there: its line from the hash's high
    /// half, and within it `PROBES` bits by double hashing on the low half.
    fn probes(hash: u64, lines: u64) -> impl Iterator<Item = (usize, u64)> {
        let line = ((hash >> 32) * lines) >> 32;
        let first = hash & 0xffff;
        let step = ((hash >> 16) & 0xffff) | 1;
        (0..PROBES).map(move |probe| {
            let bit = line * LINE_BITS + (first + probe * step) % LINE_BITS;
            (
                usize::try_from(bit / 64).unwrap_or(usize::MAX),
                1 << (bit % 64),
            )
        })
    }

    /// The bytes it holds in memory, and on disk.
    pub(crate) fn bytes(&self) -> usize {
        self.words.len() * 8
    }
}
