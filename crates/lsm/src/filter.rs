//! A blocked Bloom filter over a segment's keys: each key sets `PROBES` bits within one 64-byte
//! line chosen by its hash, so a query touches one cache line. At `BITS_PER_KEY` bits a key, a
//! key the segment does not hold passes about 1% of the time.

const LINE_BITS: u64 = 512;
const BITS_PER_KEY: u64 = 10;
const PROBES: u64 = 6;

/// The filter's bits, in 64-byte lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    bits: Vec<u8>,
}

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
    /// A filter over the keys whose hashes are `hashes`.
    pub(crate) fn new(hashes: &[u64]) -> Self {
        let lines = (hashes.len() as u64 * BITS_PER_KEY)
            .div_ceil(LINE_BITS)
            .max(1);
        let mut bits = vec![0u8; usize::try_from(lines * LINE_BITS / 8).unwrap_or(0)];
        for &hash in hashes {
            for bit in Self::probes(hash, lines) {
                bits[bit / 8] |= 1 << (bit % 8);
            }
        }
        Self { bits }
    }

    pub(crate) fn decode(bytes: &[u8]) -> Self {
        Self {
            bits: bytes.to_vec(),
        }
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.bits
    }

    /// Whether the segment may hold the key whose hash is `hash`. An empty filter holds any.
    pub(crate) fn may_hold(&self, hash: u64) -> bool {
        let lines = self.bits.len() as u64 * 8 / LINE_BITS;
        if lines == 0 {
            return true;
        }
        Self::probes(hash, lines).all(|bit| self.bits[bit / 8] & (1 << (bit % 8)) != 0)
    }

    /// The bits a key sets: its line from the hash's high half, and within it `PROBES` bits by
    /// double hashing on the low half.
    fn probes(hash: u64, lines: u64) -> impl Iterator<Item = usize> {
        let line = ((hash >> 32) * lines) >> 32;
        let first = hash & 0xffff;
        let step = ((hash >> 16) & 0xffff) | 1;
        (0..PROBES).map(move |probe| {
            let bit = (first + probe * step) % LINE_BITS;
            usize::try_from(line * LINE_BITS + bit).unwrap_or(usize::MAX)
        })
    }

    /// The bytes it holds in memory.
    pub(crate) fn bytes(&self) -> usize {
        self.bits.len()
    }
}
