use hkdf::Hkdf;
use hpke::Deserializable as _;
use sha2::Sha256;
use value::{Digest, Hex};
use zeroize::Zeroize as _;

use crate::key::Holder;
use crate::{Device, Entropy, Kem, Message, SealError};

/// The labels an invite's seed is expanded under: its signing key, the X25519 key its escrow is
/// wrapped to, and its token, none sharing an input (docs/spec/sync/keys.yaml, Invited, Separated).
const KEY: &[u8] = b"convex-embedded/seal/invite\0";
const WRAP: &[u8] = b"convex-embedded/seal/invite-wrap\0";
const TOKEN: &[u8] = b"convex-embedded/seal/invite-token\0";
/// What a join's proof is signed under (docs/spec/sync/keys.yaml, Invited).
const INVITED: &[u8] = b"convex-embedded/seal/invited\0";

/// An invite's seed's width.
pub const INVITE: usize = 16;
/// A token's bytes, spelled in hex.
const TOKEN_WIDTH: usize = 16;

/// An audience's invite, from its 16-byte seed, wiped as it drops (docs/spec/sync/keys.yaml,
/// Invited): the log holds only the public halves of the keys it expands to, so a party that
/// reads the log signs nothing under the key, opens no escrow and computes no token.
pub struct Invitation([u8; INVITE]);

impl Invitation {
    #[must_use]
    pub fn fresh(entropy: &mut Entropy) -> Self {
        Self(entropy.bytes())
    }

    #[must_use]
    pub const fn new(seed: [u8; INVITE]) -> Self {
        Self(seed)
    }

    #[must_use]
    pub const fn seed(&self) -> &[u8; INVITE] {
        &self.0
    }

    fn expand(&self, label: &[u8]) -> Result<[u8; 32], SealError> {
        let mut out = [0; 32];
        Hkdf::<Sha256>::new(None, &self.0)
            .expand(label, &mut out)
            .map_err(|_| SealError::malformed("an invite's key"))?;
        Ok(out)
    }

    /// The Ed25519 key the invite signs its joins' proofs with.
    ///
    /// # Errors
    /// None: HKDF expands 32 bytes far below its bound.
    pub fn signer(&self) -> Result<Device, SealError> {
        let mut seed = self.expand(KEY)?;
        let device = Device::new(&seed);
        seed.zeroize();
        device
    }

    /// The `Invite`'s `key`: the public half of [`Self::signer`].
    ///
    /// # Errors
    /// None in practice.
    pub fn key(&self) -> Result<[u8; 32], SealError> {
        Ok(self.signer()?.key())
    }

    /// The X25519 key the escrow is wrapped to, whose public half is the `Invite`'s `recipient`.
    ///
    /// # Errors
    /// None: every expanded scalar is a key once clamped.
    pub fn holder(&self) -> Result<Holder, SealError> {
        let mut scalar = self.expand(WRAP)?;
        let private = <Kem as hpke::Kem>::PrivateKey::from_bytes(&scalar)
            .map_err(|_| SealError::malformed("an invite's scalar"));
        scalar.zeroize();
        Holder::new(private?)
    }

    /// The token the component finds the `Invite` by: the hex of the first 16 bytes the seed
    /// expands under its label, no credential (`token_inert`).
    ///
    /// # Errors
    /// None in practice.
    pub fn token(&self) -> Result<String, SealError> {
        let mut expanded = self.expand(TOKEN)?;
        let token = Hex::encode(&expanded[..TOKEN_WIDTH]);
        expanded.zeroize();
        Ok(token)
    }

    /// A join's proof: the invite key's signature over the `Invite` entry's digest, which covers
    /// the log's prefix and so its row and root, and the joining account's root, so a proof made
    /// for one log verifies in no other.
    ///
    /// # Errors
    /// None in practice.
    pub fn prove(&self, invite: &Digest, account: &Digest) -> Result<[u8; 64], SealError> {
        Ok(self.signer()?.sign(&proved(invite, account)?))
    }
}

fn proved(invite: &Digest, account: &Digest) -> Result<Message, SealError> {
    Message::new(INVITED, &mut |out| {
        out.raw(invite);
        out.raw(account);
    })
}

/// Whether `proof` is the invite key `key`'s, verified strictly, for the `Invite` whose entry's
/// digest is `invite` and the joining account `account` (docs/spec/sync/keys.yaml, Invited).
#[must_use]
pub fn proves(key: &[u8; 32], proof: &[u8; 64], invite: &Digest, account: &Digest) -> bool {
    proved(invite, account).is_ok_and(|message| crate::key::verify(key, &message, proof).is_ok())
}

impl Drop for Invitation {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
