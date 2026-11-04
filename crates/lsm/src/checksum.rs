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
/// whole 32-byte stripes at a time, and the bytes past the last stripe at the end.
pub(crate) struct Checksum {
    lanes: [u64; 4],
    total: u64,
}

impl Checksum {
    pub(crate) fn new() -> Self {
        Self {
            lanes: [P1.wrapping_add(P2), P2, 0, P1.wrapping_neg()],
            total: 0,
        }
    }

    /// Takes in the whole stripes of `stripes`; a caller hands what is left to `digest`.
    pub(crate) fn update(&mut self, stripes: &[u8]) {
        let mut rest = stripes;
        while let Some((stripe, tail)) = rest.split_first_chunk::<32>() {
            for (lane, value) in self.lanes.iter_mut().enumerate() {
                *value = round(*value, word(&stripe[lane * 8..]));
            }
            self.total += 32;
            rest = tail;
        }
    }

    /// The XXH64 of every stripe so far followed by `rest`, fewer than 32 bytes.
    fn digest(&self, rest: &[u8]) -> u64 {
        let lanes = self.lanes;
        let mut hash = if self.total >= 32 {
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
        hash = hash.wrapping_add(self.total + rest.len() as u64);
        let mut rest = rest;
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

    /// The checksum of every stripe so far followed by `rest`, fewer than 32 bytes.
    pub(crate) fn finish(&self, rest: &[u8]) -> u32 {
        u32::try_from(self.digest(rest) & u64::from(u32::MAX)).unwrap_or_default()
    }
}

/// [`Checksum`] over pieces of any length: whole stripes go in as they complete, and the bytes of
/// the stripe still open wait until the next piece or the finish.
pub struct Running {
    checksum: Checksum,
    open: [u8; 32],
    held: usize,
}

impl Default for Running {
    fn default() -> Self {
        Self::new()
    }
}

impl Running {
    #[must_use]
    pub fn new() -> Self {
        Self {
            checksum: Checksum::new(),
            open: [0; 32],
            held: 0,
        }
    }

    pub fn feed(&mut self, mut bytes: &[u8]) {
        if self.held > 0 {
            let taken = (32 - self.held).min(bytes.len());
            self.open[self.held..self.held + taken].copy_from_slice(&bytes[..taken]);
            self.held += taken;
            bytes = &bytes[taken..];
            if self.held < 32 {
                return;
            }
            self.checksum.update(&self.open);
            self.held = 0;
        }
        let whole = bytes.len() / 32 * 32;
        self.checksum.update(&bytes[..whole]);
        let rest = &bytes[whole..];
        self.open[..rest.len()].copy_from_slice(rest);
        self.held = rest.len();
    }

    #[must_use]
    pub fn finish(&self) -> u32 {
        self.checksum.finish(&self.open[..self.held])
    }
}

/// The checksum of `bytes`.
#[must_use]
pub fn of(bytes: &[u8]) -> u32 {
    let whole = bytes.len() / 32 * 32;
    let mut checksum = Checksum::new();
    checksum.update(&bytes[..whole]);
    checksum.finish(&bytes[whole..])
}
