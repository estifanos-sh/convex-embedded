use hkdf::Hkdf;
use hpke::Deserializable as _;
use sha2::Sha256;
use value::{Digest, Hex};
use zeroize::Zeroize as _;

use crate::key::Holder;
use crate::{Device, Entropy, Kem, Message, SealError};

/// docs/spec/sync/seal.yaml, Invitations; docs/spec/sync/keys.yaml, Invited, Separated
const KEY: &[u8] = b"convex-embedded/seal/invite\0";
const WRAP: &[u8] = b"convex-embedded/seal/invite-wrap\0";
const TOKEN: &[u8] = b"convex-embedded/seal/invite-token\0";
/// docs/spec/sync/seal.yaml, Domains, Invitations; docs/spec/sync/keys.yaml, Invited
const INVITED: &[u8] = b"convex-embedded/seal/invited\0";

/// docs/spec/sync/seal.yaml, Invitations
pub const INVITE: usize = 16;
/// docs/spec/sync/seal.yaml, Invitations
const TOKEN_WIDTH: usize = 16;

/// docs/spec/sync/seal.yaml, Invitations, Wiped; docs/spec/sync/keys.yaml, Invited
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

    /// docs/spec/sync/seal.yaml, Invitations
    pub fn signer(&self) -> Result<Device, SealError> {
        let mut seed = self.expand(KEY)?;
        let device = Device::new(&seed);
        seed.zeroize();
        device
    }

    /// docs/spec/sync/seal.yaml, Invitations
    pub fn key(&self) -> Result<[u8; 32], SealError> {
        Ok(self.signer()?.key())
    }

    /// docs/spec/sync/seal.yaml, Invitations
    pub fn holder(&self) -> Result<Holder, SealError> {
        let mut scalar = self.expand(WRAP)?;
        let private = <Kem as hpke::Kem>::PrivateKey::from_bytes(&scalar)
            .map_err(|_| SealError::malformed("an invite's scalar"));
        scalar.zeroize();
        Holder::new(private?)
    }

    /// docs/spec/sync/seal.yaml, Invitations
    pub fn token(&self) -> Result<String, SealError> {
        let mut expanded = self.expand(TOKEN)?;
        let token = Hex::encode(&expanded[..TOKEN_WIDTH]);
        expanded.zeroize();
        Ok(token)
    }

    /// docs/spec/sync/seal.yaml, Invitations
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

/// docs/spec/sync/seal.yaml, Invitations, Verified; docs/spec/sync/keys.yaml, Invited
#[must_use]
pub fn proves(key: &[u8; 32], proof: &[u8; 64], invite: &Digest, account: &Digest) -> bool {
    proved(invite, account).is_ok_and(|message| crate::key::verify(key, &message, proof).is_ok())
}

impl Drop for Invitation {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
