//! A blocked Bloom filter over the keys of one partition of a segment's blocks: each key sets
//! `PROBES` bits within one 64-byte line chosen by its hash, so a query touches one cache line. At
//! `BITS_PER_KEY` bits a key, a key the partition does not hold passes about 1% of the time. A
//! builder keeps the hashes of the partition's keys and builds its filter, a unit of its own sized
//! for them, as the partition closes (docs/spec/storage/segments.md, Partitions).

use crate::Error;

const LINE_BITS: u64 = 512;
const BITS_PER_KEY: u64 = 10;
const PROBES: u64 = 6;

/// One partition's filter, read in place: its bits, in 64-byte lines, each eight little-endian
/// words, so its bytes are bit `n` at byte `n / 8`, bit `n % 8`, in the buffer its file was read
/// into, its tag past them.
pub(crate) struct Filter {
    bytes: Vec<u8>,
    /// The segment it belongs to, and its partition there.
    pub(crate) segment: u64,
    pub(crate) part: usize,
}

/// Words a line holds.
const WORDS: usize = (LINE_BITS / 64) as usize;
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

/// What a point read of `key` probes a filter with: its hash, or `None` for a key `filtered`
/// leaves out of every filter, which no filter can rule out.
pub(crate) fn probe(key: &[u8], filtered: fn(&[u8]) -> bool) -> Option<u64> {
    filtered(key).then(|| hash(key))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn malformed() -> Error {
    Error::corrupt("segment filter", "not whole lines".to_owned())
}

impl Filter {
    pub(crate) fn decode(bytes: Vec<u8>, segment: u64, part: usize) -> Result<Self, Error> {
        if bytes.is_empty() || !bytes.len().is_multiple_of(LINE) {
            return Err(malformed());
        }
        Ok(Self {
            bytes,
            segment,
            part,
        })
    }

    pub(crate) fn held(&self) -> usize {
        std::mem::size_of::<Self>() + self.bytes.capacity()
    }

    /// The lines a filter over `keys` keys calls for.
    fn lines(keys: usize) -> usize {
        usize::try_from((keys as u64 * BITS_PER_KEY).div_ceil(LINE_BITS).max(1)).unwrap_or(1)
    }

    /// The bytes a filter over `keys` keys takes.
    pub(crate) fn bytes(keys: usize) -> usize {
        Self::lines(keys) * LINE
    }

    /// Appends the filter of the keys whose hashes are `hashes`, built in `bits`.
    pub(crate) fn build(hashes: &[u64], bits: &mut Vec<u64>, out: &mut Vec<u8>) {
        let lines = Self::lines(hashes.len());
        bits.clear();
        bits.resize(lines * WORDS, 0);
        for &hash in hashes {
            for (word, mask) in Self::probes(hash, lines as u64) {
                if let Some(held) = bits.get_mut(word) {
                    *held |= mask;
                }
            }
        }
        for word in bits.iter() {
            out.extend_from_slice(&word.to_le_bytes());
        }
    }

    pub(crate) fn may_hold(&self, hash: Option<u64>) -> bool {
        let Some(hash) = hash else {
            return true;
        };
        let words = self.bytes.as_chunks::<8>().0;
        let lines = (self.bytes.len() / LINE) as u64;
        Self::probes(hash, lines).all(|(word, mask)| {
            words
                .get(word)
                .is_some_and(|word| u64::from_le_bytes(*word) & mask != 0)
        })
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
}
