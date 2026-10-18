use crate::{Digest, Hasher, Keyed};

/// A private stream derived from the host's seed. Publishing a draw reveals no later draw.
pub struct Entropy {
    secret: Digest,
    counter: Vec<u8>,
}

impl Entropy {
    #[must_use]
    pub fn new(secret: Digest) -> Self {
        Self {
            secret,
            counter: vec![0],
        }
    }

    #[must_use]
    pub fn read(&mut self) -> Digest {
        let mut hash = Hasher::keyed(Keyed::DEVICE_ENTROPY, &self.secret);
        hash.fixed(&self.counter);
        let draw = hash.finish();
        for byte in &mut self.counter {
            let (next, carry) = byte.overflowing_add(1);
            *byte = next;
            if !carry {
                return draw;
            }
        }
        self.counter.push(1);
        draw
    }

    /// UUID v4's version and variant bits are fixed; the other 122 bits come from this stream.
    #[must_use]
    pub fn uuid(&mut self) -> [u8; 16] {
        let mut id = [0; 16];
        id.copy_from_slice(&self.read()[..16]);
        id[6] = (id[6] & 0x0f) | 0x40;
        id[8] = (id[8] & 0x3f) | 0x80;
        id
    }
}
