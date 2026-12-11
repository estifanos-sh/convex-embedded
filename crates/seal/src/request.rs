use hkdf::Hkdf;
use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::Sha256;
use value::Digest;
use zeroize::Zeroize as _;

use crate::key::strong;
use crate::layout::Public;
use crate::suite::{PUBLIC, Suite, named};
use crate::{Device, SealError};

/// docs/spec/sync/seal.yaml, Requested; docs/spec/sync/keys.yaml, Texts, Approved
const SECRET: &[u8] = b"convex-embedded/seal/request\0";
const APPROVED: &[u8] = b"convex-embedded/seal/approved\0";

/// docs/spec/sync/seal.yaml, Requested
const PREFIX: usize = 16;
const SECRET_WIDTH: usize = 16;
/// docs/spec/sync/seal.yaml, Requested
pub(crate) const REQUEST: usize = 32 + PREFIX + SECRET_WIDTH + 1 + PUBLIC;
const SUITE_AT: usize = 32 + PREFIX + SECRET_WIDTH;

/// docs/spec/sync/seal.yaml, Requested; docs/spec/sync/keys.yaml, Texts
pub struct Request {
    key: [u8; 32],
    prefix: [u8; PREFIX],
    secret: [u8; SECRET_WIDTH],
    public: Public,
}

impl Request {
    /// docs/spec/sync/seal.yaml, Requested
    pub fn new(device: &Device, root: &Digest) -> Result<Self, SealError> {
        let mut seed = device.seed();
        let mut secret = [0; SECRET_WIDTH];
        let expanded = Hkdf::<Sha256>::new(Some(root), &seed).expand(SECRET, &mut secret);
        seed.zeroize();
        expanded.map_err(|_| SealError::malformed("a request's secret"))?;
        let mut prefix = [0; PREFIX];
        prefix.copy_from_slice(&root[..PREFIX]);
        Ok(Self {
            key: device.key(),
            prefix,
            secret,
            public: device.holder().published().clone(),
        })
    }

    /// docs/spec/sync/keys.yaml, Texts; docs/spec/fields/sealed.yaml, Suited
    pub(crate) fn from_bytes(bytes: &[u8; REQUEST]) -> Option<Self> {
        let suite = Suite::decode(u32::from(bytes[SUITE_AT])).ok()?;
        let mut key = [0; 32];
        let mut prefix = [0; PREFIX];
        let mut secret = [0; SECRET_WIDTH];
        key.copy_from_slice(&bytes[..32]);
        prefix.copy_from_slice(&bytes[32..32 + PREFIX]);
        secret.copy_from_slice(&bytes[32 + PREFIX..SUITE_AT]);
        Some(Self {
            key,
            prefix,
            secret,
            public: Public {
                suite: suite.number(),
                key: bytes[SUITE_AT + 1..].to_vec(),
            },
        })
    }

    pub(crate) fn bytes(&self) -> [u8; REQUEST] {
        let mut out = [0; REQUEST];
        out[..32].copy_from_slice(&self.key);
        out[32..32 + PREFIX].copy_from_slice(&self.prefix);
        out[32 + PREFIX..SUITE_AT].copy_from_slice(&self.secret);
        out[SUITE_AT] = u8::try_from(self.public.suite).unwrap_or_default();
        if let Some(public) = out.get_mut(SUITE_AT + 1..SUITE_AT + 1 + self.public.key.len()) {
            public.copy_from_slice(&self.public.key);
        }
        out
    }

    /// docs/spec/sync/seal.yaml, Requested
    #[must_use]
    pub const fn public(&self) -> &Public {
        &self.public
    }

    /// docs/spec/sync/seal.yaml, Requested
    #[must_use]
    pub const fn key(&self) -> &[u8; 32] {
        &self.key
    }

    /// docs/spec/sync/seal.yaml, Requested
    #[must_use]
    pub fn names(&self, root: &Digest) -> bool {
        root.get(..PREFIX) == Some(&self.prefix[..])
    }

    /// docs/spec/sync/seal.yaml, Requested, Verified; docs/spec/sync/keys.yaml, Strict
    #[must_use]
    pub fn strong(&self) -> bool {
        strong(&self.key)
    }

    /// docs/spec/sync/seal.yaml, Requested
    pub fn proof(&self, root: &Digest) -> Result<[u8; 32], SealError> {
        let mac = self.mac(root)?;
        Ok(mac.finalize().into_bytes().into())
    }

    /// docs/spec/sync/seal.yaml, Requested
    #[must_use]
    pub fn proves(&self, root: &Digest, proof: &[u8; 32]) -> bool {
        self.mac(root)
            .is_ok_and(|mac| mac.verify_slice(proof).is_ok())
    }

    fn mac(&self, root: &Digest) -> Result<Hmac<Sha256>, SealError> {
        let mut mac = <Hmac<Sha256>>::new_from_slice(&self.secret)
            .map_err(|_| SealError::malformed("a request's secret"))?;
        mac.update(APPROVED);
        mac.update(root);
        mac.update(&self.key);
        mac.update(&named(&self.public));
        Ok(mac)
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}
