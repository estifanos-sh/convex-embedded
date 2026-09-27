//! The segment block codec: LZ77 in LZ4's sequence layout. A sequence is a token (the literal
//! run's length in its high four bits, the match length less `MIN` in its low four, each 15
//! continued by bytes of 255 and a final byte below it), the literals, then the match as a
//! two-byte little-endian offset back into the output and its length; the last sequence holds
//! literals only. Decoding is a copy loop with no tables, so a cold block decodes at about the
//! speed it is read; encoding searches a bounded hash chain for the longest match, spending time
//! once per fold for bytes every later read saves.

/// The shortest match worth a sequence: a token and an offset cost three bytes.
const MIN: usize = 4;
/// How far back a match may reach: the largest two-byte offset.
const WINDOW: usize = u16::MAX as usize;
const HASH_BITS: u32 = 12;
/// Earlier positions of one hash a search tries before it settles for the longest found.
const DEPTH: usize = 16;

/// A compressor's scratch, kept across blocks so each one allocates nothing new. The hash heads
/// hold positions counted across every block compressed, so a block starts with no memset of the
/// table: a head below `base` belongs to an earlier block and is empty for this one.
#[derive(Default)]
pub(crate) struct Codec {
    head: Vec<u32>,
    chain: Vec<u32>,
    base: u32,
}

impl Codec {
    /// Appends `input` compressed to `out`.
    pub(crate) fn compress(&mut self, input: &[u8], out: &mut Vec<u8>) {
        let size = input.len();
        let fits = u32::try_from(size)
            .ok()
            .and_then(|size| self.base.checked_add(size))
            .is_some();
        if self.base == 0 || !fits {
            self.head.clear();
            self.head.resize(1 << HASH_BITS, 0);
            self.base = 1;
        }
        self.chain.resize(size, 0);
        let (mut at, mut anchor) = (0, 0);
        while at + MIN <= size {
            let (length, offset) = self.longest(input, at);
            self.insert(input, at);
            if length < MIN {
                at += 1;
                continue;
            }
            Self::sequence(out, &input[anchor..at], Some((offset, length)));
            for inside in at + 1..(at + length).min(size + 1 - MIN) {
                self.insert(input, inside);
            }
            at += length;
            anchor = at;
        }
        if anchor < size {
            Self::sequence(out, &input[anchor..], None);
        }
        self.base += u32::try_from(size).unwrap_or(0);
    }

    fn hash(input: &[u8], at: usize) -> usize {
        let word = u32::from_le_bytes([input[at], input[at + 1], input[at + 2], input[at + 3]]);
        (word.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    }

    fn insert(&mut self, input: &[u8], at: usize) {
        let hash = Self::hash(input, at);
        self.chain[at] = self.head[hash];
        self.head[hash] = self.base + u32::try_from(at).unwrap_or(0);
    }

    /// The longest earlier match of the bytes at `at` within the window: its length and offset.
    fn longest(&self, input: &[u8], at: usize) -> (usize, usize) {
        let (mut best, mut offset) = (0, 0);
        let mut candidate = self.head[Self::hash(input, at)];
        for _ in 0..DEPTH {
            let Some(from) = candidate.checked_sub(self.base).map(|from| from as usize) else {
                break;
            };
            if at - from > WINDOW {
                break;
            }
            candidate = self.chain[from];
            // A candidate that differs where the best so far ends cannot be longer.
            if best > 0 && input.get(at + best) != input.get(from + best) {
                continue;
            }
            let length = Self::common(&input[from..], &input[at..]);
            if length > best {
                best = length;
                offset = at - from;
                if at + length == input.len() {
                    break;
                }
            }
        }
        (best, offset)
    }

    /// The length of the prefix `earlier` and `here` share, compared eight bytes at a time.
    fn common(mut earlier: &[u8], mut here: &[u8]) -> usize {
        let mut length = 0;
        while let (Some((left, rest)), Some((right, tail))) = (
            earlier.split_first_chunk::<8>(),
            here.split_first_chunk::<8>(),
        ) {
            let differ = u64::from_le_bytes(*left) ^ u64::from_le_bytes(*right);
            if differ != 0 {
                return length + (differ.trailing_zeros() / 8) as usize;
            }
            length += 8;
            earlier = rest;
            here = tail;
        }
        length
            + earlier
                .iter()
                .zip(here)
                .take_while(|(left, right)| left == right)
                .count()
    }

    fn sequence(out: &mut Vec<u8>, literals: &[u8], matched: Option<(usize, usize)>) {
        let extra = matched.map_or(0, |(_, length)| length - MIN);
        out.push((Self::nibble(literals.len()) << 4) | Self::nibble(extra));
        Self::continued(out, literals.len());
        out.extend_from_slice(literals);
        if let Some((offset, _)) = matched {
            out.extend_from_slice(&u16::try_from(offset).unwrap_or(0).to_le_bytes());
            Self::continued(out, extra);
        }
    }

    fn nibble(length: usize) -> u8 {
        u8::try_from(length.min(15)).unwrap_or(15)
    }

    fn continued(out: &mut Vec<u8>, length: usize) {
        if length < 15 {
            return;
        }
        let mut rest = length - 15;
        while rest >= 255 {
            out.push(255);
            rest -= 255;
        }
        out.push(u8::try_from(rest).unwrap_or(0));
    }

    /// `input` decompressed, when it decodes to exactly `size` bytes; `None` for anything else.
    pub(crate) fn decompress(input: &[u8], size: usize) -> Option<Vec<u8>> {
        let mut out = vec![0; size];
        let (mut at, mut written) = (0usize, 0usize);
        while at < input.len() {
            let token = input[at];
            at += 1;
            let literals = Self::length(input, &mut at, usize::from(token >> 4))?;
            let end = at.checked_add(literals)?;
            if end > input.len() || literals > size - written {
                return None;
            }
            out[written..written + literals].copy_from_slice(&input[at..end]);
            written += literals;
            at = end;
            if at == input.len() {
                break;
            }
            let offset = usize::from(u16::from_le_bytes([*input.get(at)?, *input.get(at + 1)?]));
            at += 2;
            let length = Self::length(input, &mut at, usize::from(token & 0x0f))? + MIN;
            if offset == 0 || offset > written || length > size - written {
                return None;
            }
            // The match repeats the `offset` bytes before it: copy what is already there, which
            // doubles each round, so a long run of one byte costs a few copies, not one per byte.
            let from = written - offset;
            let mut copied = 0;
            while copied < length {
                let step = (length - copied).min(offset + copied);
                out.copy_within(from..from + step, written + copied);
                copied += step;
            }
            written += length;
        }
        (written == size).then_some(out)
    }

    fn length(input: &[u8], at: &mut usize, nibble: usize) -> Option<usize> {
        let mut length = nibble;
        if nibble == 15 {
            loop {
                let byte = *input.get(*at)?;
                *at += 1;
                length = length.checked_add(usize::from(byte))?;
                if byte != 255 {
                    break;
                }
            }
        }
        Some(length)
    }
}

#[cfg(test)]
mod tests {
    use super::{Codec, WINDOW};

    /// Bytes that repeat nothing, from a xorshift seeded by `seed`.
    fn noise(seed: u64, size: usize) -> Vec<u8> {
        let mut state = seed | 1;
        (0..size)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect()
    }

    /// Text of words drawn from a small vocabulary, as the Linear rows hold.
    fn text(seed: u64, words: usize) -> Vec<u8> {
        const WORDS: [&str; 8] = [
            "sync ", "cache ", "layout ", "crash ", "index ", "query ", "offline ", "editor ",
        ];
        noise(seed, words)
            .into_iter()
            .flat_map(|byte| WORDS[usize::from(byte) % WORDS.len()].bytes())
            .collect()
    }

    /// Compresses each input with one codec, as a builder does its blocks, checking each decodes
    /// back; answers the compressed sizes.
    fn sizes(inputs: &[Vec<u8>]) -> Vec<usize> {
        let mut codec = Codec::default();
        inputs
            .iter()
            .map(|input| {
                let mut out = Vec::new();
                codec.compress(input, &mut out);
                assert_eq!(
                    Codec::decompress(&out, input.len()).as_deref(),
                    Some(input.as_slice())
                );
                out.len()
            })
            .collect()
    }

    /// The sizes pin the match search: a shorter match taken, a longer one missed, or a sequence
    /// spent where none was needed each moves one of them.
    #[test]
    fn inputs_round_trip_at_their_pinned_sizes() {
        let mut far = noise(3, WINDOW);
        far.extend_from_within(..200);
        let mut beyond = noise(4, WINDOW + 1);
        beyond.extend_from_within(..200);
        let inputs = vec![
            Vec::new(),
            b"abc".to_vec(),
            b"abcdabcd".to_vec(),
            vec![7; 5000],
            text(1, 700),
            text(2, 700),
            noise(5, 4096),
            [
                b"prefix-".to_vec(),
                noise(6, 40),
                b"prefix-".to_vec(),
                noise(6, 40),
            ]
            .concat(),
            far,
            beyond,
        ];
        assert_eq!(
            sizes(&inputs),
            [0, 4, 7, 24, 1129, 1127, 4114, 52, 65799, 65993]
        );
    }

    #[test]
    fn a_malformed_input_decodes_to_nothing() {
        let mut valid = Vec::new();
        Codec::default().compress(&text(9, 200), &mut valid);
        for (input, size) in [
            (vec![0x50, b'a'], 5),
            (vec![0x30, b'a', b'b', b'c'], 2),
            (vec![0x10, b'a', 0, 0], 8),
            (vec![0x10, b'a', 2, 0], 8),
            (vec![0x10, b'a', 1, 0], 4),
            (vec![0x1f, b'a', 1, 0, 255], 40),
            (vec![0xf0, 255], 400),
            (vec![0x10, b'a', 1, 0, 0x30, b'b', b'c', b'd'], 6),
            (valid.clone(), 200),
            (valid[..valid.len() - 1].to_vec(), 1400),
        ] {
            assert_eq!(
                Codec::decompress(&input, size),
                None,
                "{input:?} into {size}"
            );
        }
    }
}
