use value::{Domain, Hasher};
use zeroize::Zeroize as _;

use crate::Entropy;

/// docs/spec/sync/seal.yaml, Devices, Wiped; docs/spec/sync/keys.yaml, Slot
pub struct Seed([u8; 32]);

impl Seed {
    /// docs/spec/sync/seal.yaml, Devices
    #[must_use]
    pub fn fresh(entropy: &mut Entropy) -> Self {
        Self(entropy.draw())
    }

    /// docs/spec/sync/seal.yaml, Devices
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

    /// docs/spec/sync/seal.yaml, Devices
    #[must_use]
    pub fn key(&self) -> [u8; 32] {
        ed25519_dalek::SigningKey::from_bytes(&self.0)
            .verifying_key()
            .to_bytes()
    }

    /// docs/spec/sync/seal.yaml, Devices; docs/spec/sync/peers.yaml, Members
    #[must_use]
    pub fn listed(&self, principal: &str) -> [u8; 64] {
        use ed25519_dalek::Signer as _;
        let signing = ed25519_dalek::SigningKey::from_bytes(&self.0);
        let mut digest = Hasher::new(Domain::DIRECTORY);
        digest
            .bytes(principal.as_bytes())
            .fixed(&signing.verifying_key().to_bytes());
        signing.sign(&digest.finish()).to_bytes()
    }

    /// docs/spec/sync/seal.yaml, Devices; docs/spec/sync/peers.yaml, Verdict
    #[must_use]
    pub fn said(&self, statement: &[u8]) -> [u8; 64] {
        use ed25519_dalek::Signer as _;
        let signing = ed25519_dalek::SigningKey::from_bytes(&self.0);
        signing.sign(&statement_digest(statement)).to_bytes()
    }

    /// docs/spec/sync/seal.yaml, Devices; docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn roomed(&self, digest: &[u8; 32]) -> [u8; 64] {
        use ed25519_dalek::Signer as _;
        ed25519_dalek::SigningKey::from_bytes(&self.0)
            .sign(digest)
            .to_bytes()
    }
}

fn statement_digest(statement: &[u8]) -> [u8; 32] {
    let mut digest = Hasher::new(Domain::STATEMENT);
    digest.fixed(statement);
    digest.finish()
}

/// docs/spec/sync/seal.yaml, Devices, Verified; docs/spec/sync/peers.yaml, Verdict;
/// docs/spec/sync/keys.yaml, Strict
#[must_use]
pub fn said_by(key: &[u8; 32], statement: &[u8], signature: &[u8; 64]) -> bool {
    verified(key, &statement_digest(statement), signature)
}

/// docs/spec/sync/seal.yaml, Devices, Verified; docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Strict
#[must_use]
pub fn roomed_by(key: &[u8; 32], digest: &[u8; 32], signature: &[u8; 64]) -> bool {
    verified(key, digest, signature)
}

fn verified(key: &[u8; 32], digest: &[u8; 32], signature: &[u8; 64]) -> bool {
    ed25519_dalek::VerifyingKey::from_bytes(key).is_ok_and(|key| {
        key.verify_strict(digest, &ed25519_dalek::Signature::from_bytes(signature))
            .is_ok()
    })
}

impl Drop for Seed {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
