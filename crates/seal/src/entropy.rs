use std::convert::Infallible;

use value::{Digest, Hasher, Keyed};
use zeroize::Zeroize as _;

/// The sealing stream: a sub-stream of the core's `value::Entropy`, handed one of its draws at
/// open. Each draw replaces the secret it was keyed by with a keyed hash of it, so a memory image
/// of a running core yields no key drawn before it (docs/spec/sync/keys.yaml, Entropy).
pub struct Entropy {
    secret: Digest,
}

impl Entropy {
    #[must_use]
    pub const fn new(seed: Digest) -> Self {
        Self { secret: seed }
    }

    #[must_use]
    pub fn draw(&mut self) -> Digest {
        let draw = Hasher::keyed(Keyed::SEAL_DRAW, &self.secret).finish();
        let mut next = Hasher::keyed(Keyed::SEAL_RATCHET, &self.secret).finish();
        self.secret.copy_from_slice(&next);
        next.zeroize();
        draw
    }

    /// The first `N` bytes of one draw.
    #[must_use]
    pub fn bytes<const N: usize>(&mut self) -> [u8; N] {
        const { assert!(N <= 32) };
        let mut draw = self.draw();
        let mut out = [0; N];
        out.copy_from_slice(&draw[..N]);
        draw.zeroize();
        out
    }
}

impl Drop for Entropy {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

/// Every SHA-256 state a draw's keyed hashes or a key's HKDF expansion hold is keyed by a secret,
/// and is wiped when it drops, so no state of an earlier draw outlives it.
const _: fn() = wiped::<sha2::Sha256>;

const fn wiped<T: zeroize::ZeroizeOnDrop>() {}

/// The stream as the generator HPKE draws its ephemeral key from: every draw is infallible.
pub(crate) struct Drawn<'a>(pub(crate) &'a mut Entropy);

impl rand_core::TryRng for Drawn<'_> {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        Ok(u32::from_le_bytes(self.0.bytes()))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        Ok(u64::from_le_bytes(self.0.bytes()))
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Infallible> {
        for chunk in dst.chunks_mut(32) {
            let mut draw = self.0.draw();
            chunk.copy_from_slice(&draw[..chunk.len()]);
            draw.zeroize();
        }
        Ok(())
    }
}

impl rand_core::TryCryptoRng for Drawn<'_> {}
