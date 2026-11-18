use zeroize::Zeroize as _;

use crate::Entropy;

/// A device's Ed25519 seed, as its host's secret slot holds it (docs/spec/sync/keys.yaml, Slot):
/// the replica's endpoint key and [`crate::Device`]'s, wiped as it drops.
pub struct Seed([u8; 32]);

impl Seed {
    /// A seed drawn from the sealing stream, for a slot that held none.
    #[must_use]
    pub fn fresh(entropy: &mut Entropy) -> Self {
        Self(entropy.draw())
    }

    /// The seed a slot answered, its bytes wiped once copied; none unless they are 32.
    #[must_use]
    pub fn take(mut bytes: Vec<u8>) -> Option<Self> {
        let seed = <[u8; 32]>::try_from(bytes.as_slice()).ok().map(Self);
        bytes.zeroize();
        seed
    }

    #[must_use]
    pub const fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The Ed25519 public key the seed signs under, which the endpoint proves on every link.
    #[must_use]
    pub fn key(&self) -> [u8; 32] {
        ed25519_dalek::SigningKey::from_bytes(&self.0)
            .verifying_key()
            .to_bytes()
    }
}

impl Drop for Seed {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
