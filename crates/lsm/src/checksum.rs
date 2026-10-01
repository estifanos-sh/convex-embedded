//! The checksum every log frame, segment block, segment table and manifest carries: the low 32
//! bits of XXH64 (seed 0), as zstd frames carry. A browser has no CRC instruction, and XXH64's
//! four 64-bit multiply lanes check a cold block about four times faster in WASM than a
//! table-driven CRC32C (8 MiB: 1.0 ms against 3.9 ms), with no lookup table to ship. A torn
//! or corrupted range passes it about once in 2^32, as it would a 32-bit CRC.

const P1: u64 = 0x9E37_79B1_85EB_CA87;
const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
const P3: u64 = 0x1656_67B1_9E37_79F9;
const P4: u64 = 0x85EB_CA77_C2B2_AE63;
const P5: u64 = 0x27D4_EB2F_1656_67C5;

fn round(acc: u64, input: u64) -> u64 {
    acc.wrapping_add(input.wrapping_mul(P2))
        .rotate_left(31)
        .wrapping_mul(P1)
}

fn word(bytes: &[u8]) -> u64 {
    let mut word = [0; 8];
    word.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(word)
}

/// XXH64 over bytes that arrive in pieces: a segment's table is checksummed as it is written,
/// a slice at a time.
pub(crate) struct Checksum {
    lanes: [u64; 4],
    /// The bytes of a stripe not yet whole.
    stripe: [u8; 32],
    held: usize,
    total: u64,
}

impl Checksum {
    pub(crate) fn new() -> Self {
        Self {
            lanes: [P1.wrapping_add(P2), P2, 0, P1.wrapping_neg()],
            stripe: [0; 32],
            held: 0,
            total: 0,
        }
    }

    fn consume(&mut self, stripe: &[u8; 32]) {
        for (lane, value) in self.lanes.iter_mut().enumerate() {
            *value = round(*value, word(&stripe[lane * 8..]));
        }
    }

    pub(crate) fn update(&mut self, input: &[u8]) {
        self.total += input.len() as u64;
        let mut rest = input;
        if self.held != 0 {
            let take = (32 - self.held).min(rest.len());
            self.stripe[self.held..self.held + take].copy_from_slice(&rest[..take]);
            self.held += take;
            rest = &rest[take..];
            if self.held < 32 {
                return;
            }
            let stripe = self.stripe;
            self.consume(&stripe);
            self.held = 0;
        }
        while let Some((stripe, tail)) = rest.split_first_chunk::<32>() {
            self.consume(stripe);
            rest = tail;
        }
        self.stripe[..rest.len()].copy_from_slice(rest);
        self.held = rest.len();
    }

    fn digest(&self) -> u64 {
        let mut hash = if self.total >= 32 {
            let lanes = self.lanes;
            let mut hash = lanes[0]
                .rotate_left(1)
                .wrapping_add(lanes[1].rotate_left(7))
                .wrapping_add(lanes[2].rotate_left(12))
                .wrapping_add(lanes[3].rotate_left(18));
            for lane in lanes {
                hash = (hash ^ round(0, lane)).wrapping_mul(P1).wrapping_add(P4);
            }
            hash
        } else {
            P5
        };
        hash = hash.wrapping_add(self.total);
        let mut rest = &self.stripe[..self.held];
        while let Some((eight, tail)) = rest.split_first_chunk::<8>() {
            hash = (hash ^ round(0, u64::from_le_bytes(*eight)))
                .rotate_left(27)
                .wrapping_mul(P1)
                .wrapping_add(P4);
            rest = tail;
        }
        if let Some((four, tail)) = rest.split_first_chunk::<4>() {
            hash = (hash ^ u64::from(u32::from_le_bytes(*four)).wrapping_mul(P1))
                .rotate_left(23)
                .wrapping_mul(P2)
                .wrapping_add(P3);
            rest = tail;
        }
        for &byte in rest {
            hash = (hash ^ u64::from(byte).wrapping_mul(P5))
                .rotate_left(11)
                .wrapping_mul(P1);
        }
        hash ^= hash >> 33;
        hash = hash.wrapping_mul(P2);
        hash ^= hash >> 29;
        hash = hash.wrapping_mul(P3);
        hash ^ (hash >> 32)
    }

    /// The checksum of every byte so far.
    pub(crate) fn finish(&self) -> u32 {
        u32::try_from(self.digest() & u64::from(u32::MAX)).unwrap_or_default()
    }
}

/// The checksum of `bytes`.
pub(crate) fn of(bytes: &[u8]) -> u32 {
    let mut checksum = Checksum::new();
    checksum.update(bytes);
    checksum.finish()
}

#[cfg(test)]
mod tests {
    use super::Checksum;

    fn xxh64(bytes: &[u8]) -> u64 {
        let mut checksum = Checksum::new();
        checksum.update(bytes);
        checksum.digest()
    }

    /// XXH64's published vectors, so the checksum is the one other tools compute.
    #[test]
    fn it_is_xxh64() {
        assert_eq!(xxh64(b""), 0xEF46_DB37_51D8_E999);
        assert_eq!(xxh64(b"a"), 0xD24E_C4F1_A98C_6E5B);
        assert_eq!(xxh64(b"abc"), 0x44BC_2CF5_AD77_0999);
        assert_eq!(xxh64(b"abcdefgh"), 0x3AD3_5177_5B46_34B7);
        assert_eq!(
            xxh64(b"Nobody inspects the spammish repetition"),
            0xFBCE_A83C_8A37_8BF1
        );
        assert_eq!(
            xxh64(b"Nobody inspects the spammish repetition!"),
            0xE47E_9A81_618E_DB79
        );
        let counted: Vec<u8> = (0..100).collect();
        assert_eq!(xxh64(&counted), 0x6AC1_E580_3216_6597);
    }

    /// A checksum fed in pieces is the checksum of their concatenation, wherever they split.
    #[test]
    fn pieces_checksum_as_their_whole() {
        let bytes: Vec<u8> = (0..200u32).map(|at| (at * 37 % 251) as u8).collect();
        for first in 0..bytes.len() {
            for second in first..bytes.len().min(first + 70) {
                let mut checksum = Checksum::new();
                checksum.update(&bytes[..first]);
                checksum.update(&bytes[first..second]);
                checksum.update(&bytes[second..]);
                assert_eq!(
                    checksum.finish(),
                    super::of(&bytes),
                    "split at {first}, {second}"
                );
            }
        }
    }
}
