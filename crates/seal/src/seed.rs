use value::{Domain, Hasher};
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

    /// The seed's proof that it holds its key as the principal whose partition key is
    /// `principal`: its signature of their directory digest, which the deployment checks before
    /// it writes the device's row (docs/spec/sync/peers.yaml, Members).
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

    /// docs/spec/sync/peers.yaml, Signed: the seed's signature of a session frame it authors,
    /// over the frame's bytes.
    #[must_use]
    pub fn framed(&self, frame: &[u8]) -> [u8; 64] {
        use ed25519_dalek::Signer as _;
        let signing = ed25519_dalek::SigningKey::from_bytes(&self.0);
        signing.sign(&frame_digest(frame)).to_bytes()
    }

    /// docs/spec/sync/peers.yaml, Tree and Released: the seed's signature of what it says of a
    /// session beside its frames, a link note or a verdict, `statement` as the link carries it.
    #[must_use]
    pub fn said(&self, statement: &[u8]) -> [u8; 64] {
        use ed25519_dalek::Signer as _;
        let signing = ed25519_dalek::SigningKey::from_bytes(&self.0);
        signing.sign(&statement_digest(statement)).to_bytes()
    }

    /// docs/spec/sync/peers.yaml, Room: the seed's signature of a room frame, a note or a proof,
    /// `digest` its digest under `sync/room-frame` over the room's id.
    #[must_use]
    pub fn roomed(&self, digest: &[u8; 32]) -> [u8; 64] {
        use ed25519_dalek::Signer as _;
        ed25519_dalek::SigningKey::from_bytes(&self.0)
            .sign(digest)
            .to_bytes()
    }
}

fn frame_digest(frame: &[u8]) -> [u8; 32] {
    let mut digest = Hasher::new(Domain::SESSION_FRAME);
    digest.bytes(frame);
    digest.finish()
}

/// The frame domain under an empty frame, then the statement: a frame's digest is its length and
/// its bytes, and no frame is empty, so no statement's digest is a frame's.
fn statement_digest(statement: &[u8]) -> [u8; 32] {
    let mut digest = Hasher::new(Domain::SESSION_FRAME);
    digest.bytes(&[]).fixed(statement);
    digest.finish()
}

/// docs/spec/sync/peers.yaml, Signed: whether `signature` is the device key `key`'s of the session
/// frame `frame`, verified strictly (docs/spec/sync/keys.yaml, Strict).
#[must_use]
pub fn framed_by(key: &[u8; 32], frame: &[u8], signature: &[u8; 64]) -> bool {
    verified(key, &frame_digest(frame), signature)
}

/// docs/spec/sync/peers.yaml, Tree and Released: whether `signature` is the device key `key`'s of
/// `statement`, verified strictly (docs/spec/sync/keys.yaml, Strict).
#[must_use]
pub fn said_by(key: &[u8; 32], statement: &[u8], signature: &[u8; 64]) -> bool {
    verified(key, &statement_digest(statement), signature)
}

/// docs/spec/sync/peers.yaml, Room: whether `signature` is the device key `key`'s of the room
/// frame digest `digest`, verified strictly (docs/spec/sync/keys.yaml, Strict).
#[must_use]
pub fn roomed_by(key: &[u8; 32], digest: &[u8; 32], signature: &[u8; 64]) -> bool {
    verified(key, digest, signature)
}

/// docs/spec/sync/peers.yaml, Projected: whether `signature` is the lease key `key`'s of a lease's
/// `body`, which the deployment signs whole, verified strictly (docs/spec/sync/keys.yaml, Strict).
#[must_use]
pub fn leased_by(key: &[u8; 32], body: &[u8], signature: &[u8; 64]) -> bool {
    ed25519_dalek::VerifyingKey::from_bytes(key).is_ok_and(|key| {
        key.verify_strict(body, &ed25519_dalek::Signature::from_bytes(signature))
            .is_ok()
    })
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
