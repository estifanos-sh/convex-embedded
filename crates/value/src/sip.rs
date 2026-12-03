use crate::Domain;

/// docs/spec/sync/push.yaml, Answered: SipHash-1-3 (Aumasson and Bernstein, 2012; one compression
/// round a word, three to finish) under the key the first sixteen bytes of the
/// `remote/record-print-key` digest of a record's seed's UTF-8, as `Sip`
/// (`packages/embedded/src/lib/sip.ts`) computes it.
pub struct Sip {
    k0: u64,
    k1: u64,
}

impl Sip {
    #[must_use]
    pub fn new(seed: &str) -> Self {
        let digest = Domain::PRINT_KEY.hash(seed.as_bytes());
        let mut k0 = [0; 8];
        let mut k1 = [0; 8];
        k0.copy_from_slice(&digest[..8]);
        k1.copy_from_slice(&digest[8..16]);
        Self {
            k0: u64::from_le_bytes(k0),
            k1: u64::from_le_bytes(k1),
        }
    }

    /// The hash of `bytes`, its eight bytes little-endian.
    #[must_use]
    pub fn hash(&self, bytes: &[u8]) -> [u8; 8] {
        let mut sipping = self.sipping();
        sipping.update(bytes);
        sipping.finish()
    }

    /// A hash fed its bytes piece by piece, which [`Sipping::finish`] ends as [`Self::hash`] of
    /// them all, so an encoding is hashed without a buffer of its own.
    #[must_use]
    pub(crate) const fn sipping(&self) -> Sipping {
        Sipping {
            state: [
                self.k0 ^ 0x736f_6d65_7073_6575,
                self.k1 ^ 0x646f_7261_6e64_6f6d,
                self.k0 ^ 0x6c79_6765_6e65_7261,
                self.k1 ^ 0x7465_6462_7974_6573,
            ],
            tail: [0; 8],
            held: 0,
            length: 0,
        }
    }
}

/// A [`Sip`] hash being fed: its state, the bytes of the word not yet absorbed and how many bytes
/// it was given.
#[derive(Debug, Clone)]
pub(crate) struct Sipping {
    state: [u64; 4],
    tail: [u8; 8],
    held: usize,
    length: usize,
}

impl Sipping {
    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.length = self.length.wrapping_add(bytes.len());
        let mut rest = bytes;
        if self.held > 0 {
            let take = (8 - self.held).min(rest.len());
            let (head, after) = rest.split_at(take);
            self.tail[self.held..self.held + take].copy_from_slice(head);
            self.held += take;
            rest = after;
            if self.held < 8 {
                return;
            }
            Self::absorb(&mut self.state, u64::from_le_bytes(self.tail));
            self.held = 0;
        }
        let (words, left) = rest.as_chunks::<8>();
        for word in words {
            Self::absorb(&mut self.state, u64::from_le_bytes(*word));
        }
        self.tail[..left.len()].copy_from_slice(left);
        self.held = left.len();
    }

    /// The hash of every byte it was given, its eight bytes little-endian.
    #[must_use]
    pub(crate) fn finish(mut self) -> [u8; 8] {
        let mut last = [0; 8];
        last[..self.held].copy_from_slice(&self.tail[..self.held]);
        last[7] = self.length.to_le_bytes()[0];
        Self::absorb(&mut self.state, u64::from_le_bytes(last));
        self.state[2] ^= 0xff;
        for _ in 0..3 {
            Self::round(&mut self.state);
        }
        let [v0, v1, v2, v3] = self.state;
        (v0 ^ v1 ^ v2 ^ v3).to_le_bytes()
    }

    fn absorb(state: &mut [u64; 4], word: u64) {
        state[3] ^= word;
        Self::round(state);
        state[0] ^= word;
    }

    fn round([v0, v1, v2, v3]: &mut [u64; 4]) {
        *v0 = v0.wrapping_add(*v1);
        *v1 = v1.rotate_left(13) ^ *v0;
        *v0 = v0.rotate_left(32);
        *v2 = v2.wrapping_add(*v3);
        *v3 = v3.rotate_left(16) ^ *v2;
        *v0 = v0.wrapping_add(*v3);
        *v3 = v3.rotate_left(21) ^ *v0;
        *v2 = v2.wrapping_add(*v1);
        *v1 = v1.rotate_left(17) ^ *v2;
        *v2 = v2.rotate_left(32);
    }
}
