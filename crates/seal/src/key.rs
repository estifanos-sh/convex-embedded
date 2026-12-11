use aes_gcm_siv::{Aes256GcmSiv, KeyInit as _};
use hkdf::Hkdf;
use hpke::Deserializable as _;
use sha2::Sha256;
use value::Domain;
use zeroize::Zeroize as _;

use crate::layout::Public;
use crate::suite::{named, published};
use crate::{Entropy, Kem, SealError};

/// docs/spec/sync/seal.yaml, Identified
pub const KEY_ID: usize = 16;

/// docs/spec/sync/seal.yaml, Identified; docs/spec/sync/keys.yaml, Separated
const SCALAR: &[u8] = b"convex-embedded/seal/scalar\0";
/// docs/spec/sync/seal.yaml, Devices, Published
const RECIPIENT: &[u8] = b"convex-embedded/seal/recipient\0";
const AEAD: &[u8] = b"convex-embedded/seal/aead\0";
const ID: &[u8] = b"convex-embedded/seal/id\0";

/// docs/spec/sync/seal.yaml, Identified
pub struct Key {
    id: [u8; KEY_ID],
    secret: [u8; 32],
}

impl Key {
    /// docs/spec/sync/seal.yaml, Identified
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

    /// docs/spec/sync/seal.yaml, Identified
    pub fn holder(&self) -> Result<Holder, SealError> {
        let mut seed = Self::expand(&self.secret, SCALAR)?;
        let holder = Holder::derive(&seed);
        seed.zeroize();
        holder
    }

    pub(crate) fn aead(&self) -> Result<Aes256GcmSiv, SealError> {
        let mut key = Self::expand(&self.secret, AEAD)?;
        let cipher = Aes256GcmSiv::new((&key).into());
        key.zeroize();
        Ok(cipher)
    }

    pub(crate) fn expand(secret: &[u8; 32], label: &[u8]) -> Result<[u8; 32], SealError> {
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

/// docs/spec/sync/seal.yaml, Identified, Published
pub struct Holder {
    private: <Kem as hpke::Kem>::PrivateKey,
    published: Public,
    name: [u8; 32],
}

impl Holder {
    /// docs/spec/sync/seal.yaml, Identified, Published
    pub(crate) fn derive(seed: &[u8; 32]) -> Result<Self, SealError> {
        let private = <Kem as hpke::Kem>::PrivateKey::from_bytes(seed)
            .map_err(|_| SealError::malformed("a recipient's seed"))?;
        let published = published(&<Kem as hpke::Kem>::sk_to_pk(&private));
        Ok(Self {
            name: named(&published),
            published,
            private,
        })
    }

    /// docs/spec/sync/seal.yaml, Published
    #[must_use]
    pub const fn public(&self) -> &[u8; 32] {
        &self.name
    }

    /// docs/spec/sync/seal.yaml, Published
    #[must_use]
    pub const fn published(&self) -> &Public {
        &self.published
    }

    pub(crate) const fn private(&self) -> &<Kem as hpke::Kem>::PrivateKey {
        &self.private
    }
}

/// docs/spec/sync/seal.yaml, Devices
pub struct Device {
    signing: ed25519_dalek::SigningKey,
    holder: Holder,
}

impl Device {
    /// docs/spec/sync/seal.yaml, Devices, Published
    pub fn new(seed: &[u8; 32]) -> Result<Self, SealError> {
        let mut expanded = Key::expand(seed, RECIPIENT)?;
        let holder = Holder::derive(&expanded);
        expanded.zeroize();
        Ok(Self {
            signing: ed25519_dalek::SigningKey::from_bytes(seed),
            holder: holder?,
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

    /// docs/spec/sync/seal.yaml, Requested; docs/spec/sync/keys.yaml, Texts
    pub(crate) fn seed(&self) -> [u8; 32] {
        self.signing.to_bytes()
    }

    /// docs/spec/sync/seal.yaml, Domains
    pub(crate) fn sign(&self, message: &crate::Message) -> [u8; 64] {
        use ed25519_dalek::Signer as _;
        self.signing.sign(message.bytes()).to_bytes()
    }
}

/// docs/spec/sync/seal.yaml, Verified; docs/spec/sync/keys.yaml, Strict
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

/// docs/spec/sync/seal.yaml, Verified; docs/spec/sync/keys.yaml, Split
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

/// docs/spec/sync/seal.yaml, Verified
pub(crate) fn strong(key: &[u8; 32]) -> bool {
    ed25519_dalek::VerifyingKey::from_bytes(key).is_ok_and(|point| !point.is_weak())
}
