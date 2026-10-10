//! A blocked Bloom filter over a segment's keys: each key sets `PROBES` bits within one 64-byte
//! line chosen by its hash, so a query touches one cache line. At `BITS_PER_KEY` bits a key, a
//! key the segment does not hold passes about 1% of the time.
//!
//! A builder sets each key's bits as it pushes the key, into a filter sized for an upper bound
//! of the keys it will push, then folds it to the size its keys call for. A key's line is the
//! high half of its hash scaled to the lines, `(h * lines) >> 32`, so with `m` dividing the
//! lines, the line a key takes among `lines / m` is the one it took among `lines`, divided by
//! `m`: OR-ing each run of `m` lines into one gives exactly the filter built at the smaller
//! size. The bound is rounded up to keep its top four significant bits, so it divides by a power
//! of two down to within twice what the keys call for.

const LINE_BITS: u64 = 512;
const BITS_PER_KEY: u64 = 10;
const PROBES: u64 = 6;
/// Words a page of the filter holds: a page is made when a key first sets a bit in it, so a
/// filter sized for more keys than it gets allocates only the pages its keys reach.
const PAGE: usize = 2048;
/// Significant bits a builder's line count keeps when rounded up.
const SIGNIFICANT: u32 = 4;

/// The filter's bits, in 64-byte lines, each eight little-endian words, so its bytes are bit
/// `n` at byte `n / 8`, bit `n % 8`. The lines are paged, so a large filter is built and decoded
/// without one allocation of its whole size.
#[derive(Default)]
pub(crate) struct Filter {
    lines: usize,
    pages: Vec<Option<Box<[u64]>>>,
}

/// Words a line holds.
const WORDS: usize = (LINE_BITS / 64) as usize;
/// Bytes a line holds.
pub(crate) const LINE: usize = (LINE_BITS / 8) as usize;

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
    /// The lines a filter over `keys` keys calls for.
    fn lines(keys: usize) -> usize {
        usize::try_from((keys as u64 * BITS_PER_KEY).div_ceil(LINE_BITS).max(1)).unwrap_or(1)
    }

    /// The most keys the filter's size was called for by: a segment's, as a bound for a merge of
    /// it.
    pub(crate) fn keys(&self) -> usize {
        usize::try_from(self.lines as u64 * LINE_BITS / BITS_PER_KEY).unwrap_or(usize::MAX)
    }

    /// An empty filter for at most `keys` keys, its pages made as keys reach them.
    pub(crate) fn sized(keys: usize) -> Self {
        let lines = Self::lines(keys);
        let shift = lines.bit_width().saturating_sub(SIGNIFICANT);
        let lines = lines.div_ceil(1 << shift) << shift;
        Self {
            lines,
            pages: (0..(lines * WORDS).div_ceil(PAGE)).map(|_| None).collect(),
        }
    }

    /// The lines this filter holds when folded for `keys` keys: its own divided by the largest
    /// power of two it divides by that leaves at least what they call for.
    pub(crate) fn folded(&self, keys: usize) -> usize {
        let wanted = Self::lines(keys);
        let mut lines = self.lines;
        while lines.is_multiple_of(2) && lines / 2 >= wanted {
            lines /= 2;
        }
        lines
    }

    /// The lines folding to `lines` gathers into each.
    pub(crate) fn gather(&self, lines: usize) -> usize {
        self.lines / lines.max(1)
    }

    /// Words the filter holds.
    pub(crate) fn words(&self) -> usize {
        self.lines * WORDS
    }

    fn word(&self, at: usize) -> u64 {
        self.pages
            .get(at / PAGE)
            .and_then(Option::as_deref)
            .map_or(0, |page| page[at % PAGE])
    }

    fn set(&mut self, at: usize, mask: u64) {
        if mask == 0 {
            return;
        }
        if let Some(slot) = self.pages.get_mut(at / PAGE) {
            let page = slot.get_or_insert_with(|| vec![0; PAGE].into_boxed_slice());
            page[at % PAGE] |= mask;
        }
    }

    /// Sets the bits of the key whose hash is `hash`.
    pub(crate) fn insert(&mut self, hash: u64) {
        for (word, mask) in Self::probes(hash, self.lines as u64) {
            self.set(word, mask);
        }
    }

    /// Folds lines `from..to` of the filter folded to `lines`: each is the OR of the run of
    /// lines it gathers. Folding in ascending order reads only lines at or past those it writes.
    pub(crate) fn fold(&mut self, lines: usize, from: usize, to: usize) {
        let gather = self.lines / lines;
        for line in from..to {
            for word in 0..WORDS {
                let mask = (0..gather)
                    .map(|run| self.word((line * gather + run) * WORDS + word))
                    .fold(0, |mask, held| mask | held);
                let at = line * WORDS + word;
                if self.word(at) != mask {
                    if let Some(Some(page)) = self.pages.get_mut(at / PAGE) {
                        page[at % PAGE] = 0;
                    }
                    self.set(at, mask);
                }
            }
        }
    }

    /// Ends a fold to `lines`: drops the lines past them.
    pub(crate) fn truncate(&mut self, lines: usize) {
        self.lines = lines;
        self.pages.truncate((lines * WORDS).div_ceil(PAGE));
        if let Some(Some(page)) = self.pages.last_mut() {
            let end = lines * WORDS % PAGE;
            if end > 0 {
                page[end..].fill(0);
            }
        }
    }

    pub(crate) fn decode(bytes: &[u8]) -> Self {
        let whole = bytes.len() / LINE * LINE;
        let words = bytes[..whole].as_chunks::<8>().0;
        Self {
            lines: whole / LINE,
            pages: words
                .chunks(PAGE)
                .map(|page| {
                    Some(
                        page.iter()
                            .map(|word| u64::from_le_bytes(*word))
                            .collect::<Box<[u64]>>(),
                    )
                })
                .collect(),
        }
    }

    /// Appends word `at`'s bytes to `out`.
    pub(crate) fn write_word(&self, at: usize, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.word(at).to_le_bytes());
    }

    /// Whether the segment may hold the key whose hash is `hash`. An empty filter holds any.
    pub(crate) fn may_hold(&self, hash: u64) -> bool {
        let lines = self.lines as u64;
        if lines == 0 {
            return true;
        }
        Self::probes(hash, lines).all(|(word, mask)| self.word(word) & mask != 0)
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

    /// The bytes it holds on disk.
    pub(crate) fn bytes(&self) -> usize {
        self.lines * LINE
    }
}
