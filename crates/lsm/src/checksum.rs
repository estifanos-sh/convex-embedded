//! docs/spec/storage/lsm.yaml, Summed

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

/// docs/spec/storage/lsm.yaml, Summed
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

    /// docs/spec/storage/lsm.yaml, Summed
    ///
    /// Sums the whole stripes of `bytes`, answering what is left past them.
    pub(crate) fn update<'a>(&mut self, bytes: &'a [u8]) -> &'a [u8] {
        let (stripes, rest) = bytes.as_chunks::<32>();
        for stripe in stripes {
            for (value, word) in self.lanes.iter_mut().zip(stripe.as_chunks::<8>().0) {
                *value = round(*value, u64::from_le_bytes(*word));
            }
            self.total += 32;
        }
        rest
    }

    /// docs/spec/storage/lsm.yaml, Summed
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

    /// docs/spec/storage/lsm.yaml, Summed
    pub(crate) fn finish(&self, rest: &[u8]) -> u32 {
        u32::try_from(self.digest(rest) & u64::from(u32::MAX)).unwrap_or_default()
    }
}

/// docs/spec/storage/lsm.yaml, Summed
pub struct Accumulator {
    checksum: Checksum,
    open: [u8; 32],
    held: usize,
}

impl Default for Accumulator {
    fn default() -> Self {
        Self::new()
    }
}

impl Accumulator {
    #[must_use]
    pub fn new() -> Self {
        Self {
            checksum: Checksum::new(),
            open: [0; 32],
            held: 0,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        // What the open stripe lacks, nothing where none is open.
        let (top, bytes) = bytes.split_at(((32 - self.held) % 32).min(bytes.len()));
        self.open[self.held..self.held + top.len()].copy_from_slice(top);
        self.held += top.len();
        if self.held == 32 {
            self.checksum.update(&self.open);
            self.held = 0;
        }
        let rest = self.checksum.update(bytes);
        self.open[self.held..self.held + rest.len()].copy_from_slice(rest);
        self.held += rest.len();
    }

    #[must_use]
    pub fn finish(&self) -> u32 {
        self.checksum.finish(&self.open[..self.held])
    }
}

/// docs/spec/storage/lsm.yaml, Summed
#[must_use]
pub fn of(bytes: &[u8]) -> u32 {
    let mut checksum = Checksum::new();
    let rest = checksum.update(bytes);
    checksum.finish(rest)
}
