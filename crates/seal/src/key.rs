use aes_gcm_siv::{Aes256GcmSiv, KeyInit as _};
use hkdf::Hkdf;
use hpke::{Deserializable as _, Serializable as _};
use sha2::Sha256;
use value::Domain;
use zeroize::Zeroize as _;

use crate::{Entropy, Kem, SealError};

/// A key's id width: what an envelope, a wrap's info and a log's `Key` entry name it by.
pub const KEY_ID: usize = 16;

/// The labels a key's one secret is expanded under, so its X25519 scalar, its AEAD key and its id
/// never share an input (docs/spec/sync/keys.yaml, Separated).
const SCALAR: &[u8] = b"convex-embedded/seal/scalar\0";
const AEAD: &[u8] = b"convex-embedded/seal/aead\0";
const ID: &[u8] = b"convex-embedded/seal/id\0";

/// A keyring's generation or a sender key: 32 secret bytes and the id that commits to them, so a
/// key the deployment substitutes never matches an id a member signed.
pub struct Key {
    id: [u8; KEY_ID],
    secret: [u8; 32],
}

impl Key {
    /// # Errors
    /// None: HKDF expands 32 bytes far below its bound.
    pub fn fresh(entropy: &mut Entropy) -> Result<Self, SealError> {
        Self::new(entropy.draw())
    }

    pub(crate) fn new(secret: [u8; 32]) -> Result<Self, SealError> {
        let mut input = Self::expand(&secret, ID)?;
        let digest = Domain::SEAL_KEY.hash(&input);
        input.zeroize();
        let mut id = [0; KEY_ID];
        id.copy_from_slice(&digest[..KEY_ID]);
        Ok(Self { id, secret })
    }

    #[must_use]
    pub const fn id(&self) -> &[u8; KEY_ID] {
        &self.id
    }

    pub(crate) const fn secret(&self) -> &[u8; 32] {
        &self.secret
    }

    /// The X25519 key a generation is wrapped to and opens its wraps with: one scalar
    /// multiplication for its public half.
    ///
    /// # Errors
    /// None: every expanded scalar is a key once clamped.
    pub fn holder(&self) -> Result<Holder, SealError> {
        let mut scalar = Self::expand(&self.secret, SCALAR)?;
        let private = <Kem as hpke::Kem>::PrivateKey::from_bytes(&scalar)
            .map_err(|_| SealError::malformed("a generation's scalar"));
        scalar.zeroize();
        Holder::new(private?)
    }

    pub(crate) fn aead(&self) -> Result<Aes256GcmSiv, SealError> {
        let mut key = Self::expand(&self.secret, AEAD)?;
        let cipher = Aes256GcmSiv::new((&key).into());
        key.zeroize();
        Ok(cipher)
    }

    fn expand(secret: &[u8; 32], label: &[u8]) -> Result<[u8; 32], SealError> {
        let mut out = [0; 32];
        Hkdf::<Sha256>::new(None, secret)
            .expand(label, &mut out)
            .map_err(|_| SealError::malformed("an expanded key"))?;
        Ok(out)
    }
}

impl Clone for Key {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            secret: self.secret,
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

/// An X25519 secret and its public half, computed once: a device's derived key or a generation's.
pub struct Holder {
    private: <Kem as hpke::Kem>::PrivateKey,
    public: [u8; 32],
}

impl Holder {
    pub(crate) fn new(private: <Kem as hpke::Kem>::PrivateKey) -> Result<Self, SealError> {
        let public = <Kem as hpke::Kem>::sk_to_pk(&private).to_bytes();
        Ok(Self {
            public: public
                .as_slice()
                .try_into()
                .map_err(|_| SealError::malformed("an X25519 key"))?,
            private,
        })
    }

    #[must_use]
    pub const fn public(&self) -> &[u8; 32] {
        &self.public
    }

    pub(crate) const fn private(&self) -> &<Kem as hpke::Kem>::PrivateKey {
        &self.private
    }
}

/// A device: the replica's Ed25519 key (the endpoint's seed) and the X25519 key derived from the
/// same seed, whose public half anyone derives from the Ed25519 public key (RFC 7748's birational
/// map), so a member's one published key both signs and receives wraps.
pub struct Device {
    signing: ed25519_dalek::SigningKey,
    holder: Holder,
}

impl Device {
    /// # Errors
    /// None: the Ed25519 scalar is a clamped X25519 key.
    pub fn new(seed: &[u8; 32]) -> Result<Self, SealError> {
        let signing = ed25519_dalek::SigningKey::from_bytes(seed);
        let mut scalar = signing.to_scalar_bytes();
        let private = <Kem as hpke::Kem>::PrivateKey::from_bytes(&scalar)
            .map_err(|_| SealError::malformed("a device's scalar"));
        scalar.zeroize();
        let public = signing.verifying_key().to_montgomery().to_bytes();
        Ok(Self {
            holder: Holder {
                private: private?,
                public,
            },
            signing,
        })
    }

    #[must_use]
    pub fn key(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    #[must_use]
    pub const fn holder(&self) -> &Holder {
        &self.holder
    }

    /// The seed the device's keys are drawn from, which its request's secret is expanded from
    /// (docs/spec/sync/keys.yaml, Texts); the caller wipes it.
    pub(crate) fn seed(&self) -> [u8; 32] {
        self.signing.to_bytes()
    }

    /// Signs a message, which only [`crate::Message::new`] builds, under its domain (L7): no caller
    /// signs unprefixed bytes.
    pub(crate) fn sign(&self, message: &crate::Message) -> [u8; 64] {
        use ed25519_dalek::Signer as _;
        self.signing.sign(message.bytes()).to_bytes()
    }
}

/// The X25519 public key a device's Ed25519 key receives wraps at.
///
/// # Errors
/// A key that is not a point on the curve.
pub fn agreement(device: &[u8; 32]) -> Result<[u8; 32], SealError> {
    let point = ed25519_dalek::VerifyingKey::from_bytes(device)
        .map_err(|_| SealError::malformed("a device key"))?;
    Ok(point.to_montgomery().to_bytes())
}

/// Verifies `signature` over `message` by `signer`, strictly (docs/spec/sync/keys.yaml, Strict).
pub(crate) fn verify(
    signer: &[u8; 32],
    message: &crate::Message,
    signature: &[u8; 64],
) -> Result<(), SealError> {
    let key = ed25519_dalek::VerifyingKey::from_bytes(signer)
        .map_err(|_| SealError::malformed("a signer's key"))?;
    key.verify_strict(
        message.bytes(),
        &ed25519_dalek::Signature::from_bytes(signature),
    )
    .map_err(|_| SealError::forged("a signature"))
}

/// Whether `signature` over `message` is `signer`'s own: a key of large order and the signature
/// valid by Ed25519's plain equation, which only that key's holder satisfies, though a strict
/// verifier may still refuse its `R` (docs/spec/sync/keys.yaml, Split).
pub(crate) fn authored(signer: &[u8; 32], message: &crate::Message, signature: &[u8; 64]) -> bool {
    use ed25519_dalek::Verifier as _;
    ed25519_dalek::VerifyingKey::from_bytes(signer).is_ok_and(|key| {
        !key.is_weak()
            && key
                .verify(
                    message.bytes(),
                    &ed25519_dalek::Signature::from_bytes(signature),
                )
                .is_ok()
    })
}

/// Whether `key` is a point a member may be added under: on the curve and not of small order.
pub(crate) fn strong(key: &[u8; 32]) -> bool {
    ed25519_dalek::VerifyingKey::from_bytes(key).is_ok_and(|point| !point.is_weak())
}
