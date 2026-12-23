//! docs/spec/storage/lsm.yaml, Filtered

use crate::Error;

const LINE_BITS: u64 = 512;
const BITS_PER_KEY: u64 = 10;
const PROBES: u64 = 6;

/// docs/spec/storage/lsm.yaml, Filtered
pub(crate) struct Filter {
    bytes: Vec<u8>,
    /// docs/spec/storage/lsm.yaml, Filtered
    pub(crate) segment: u64,
    pub(crate) part: usize,
}

/// docs/spec/storage/lsm.yaml, Filtered
const WORDS: usize = (LINE_BITS / 64) as usize;
/// docs/spec/storage/lsm.yaml, Filtered
const LINE: usize = (LINE_BITS / 8) as usize;

/// docs/spec/storage/lsm.yaml, Filtered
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

/// docs/spec/storage/lsm.yaml, Filtered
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

    /// docs/spec/storage/lsm.yaml, Filtered
    fn lines(keys: usize) -> usize {
        usize::try_from((keys as u64 * BITS_PER_KEY).div_ceil(LINE_BITS).max(1)).unwrap_or(1)
    }

    /// docs/spec/storage/lsm.yaml, Filtered
    pub(crate) fn bytes(keys: usize) -> usize {
        Self::lines(keys) * LINE
    }

    /// docs/spec/storage/lsm.yaml, Filtered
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
        #[cfg(feature = "counters")]
        crate::counted::FILTERED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let words = self.bytes.as_chunks::<8>().0;
        let lines = (self.bytes.len() / LINE) as u64;
        Self::probes(hash, lines).all(|(word, mask)| {
            words
                .get(word)
                .is_some_and(|word| u64::from_le_bytes(*word) & mask != 0)
        })
    }

    /// docs/spec/storage/lsm.yaml, Filtered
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
