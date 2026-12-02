use hkdf::Hkdf;
use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::Sha256;
use value::Digest;
use zeroize::Zeroize as _;

use crate::key::strong;
use crate::{Device, SealError};

/// The labels a request's secret is expanded under and an `Approved` entry's proof is made under
/// (docs/spec/sync/keys.yaml, Texts, Approved).
const SECRET: &[u8] = b"convex-embedded/seal/request\0";
const APPROVED: &[u8] = b"convex-embedded/seal/approved\0";

/// The bytes of a root a request names.
const PREFIX: usize = 16;
const SECRET_WIDTH: usize = 16;
/// A request's bytes: its key, its root's prefix and its secret.
pub(crate) const REQUEST: usize = 32 + PREFIX + SECRET_WIDTH;

/// A locked device's request (docs/spec/sync/keys.yaml, Texts): its key, the first bytes of the
/// root of the account its user's log roots, and a secret only its seed and that root expand to,
/// wiped as it drops. A device of that account that reads it approves the key it names by a proof
/// under the secret, which only the device showing it can check (Approved).
pub struct Request {
    key: [u8; 32],
    prefix: [u8; PREFIX],
    secret: [u8; SECRET_WIDTH],
}

impl Request {
    /// The request `device` shows while its user's log roots `root`: stable across restarts, with
    /// nothing stored, and another for every root.
    ///
    /// # Errors
    /// None: HKDF expands 16 bytes far below its bound.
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
        })
    }

    pub(crate) fn from_bytes(bytes: &[u8; REQUEST]) -> Self {
        let mut key = [0; 32];
        let mut prefix = [0; PREFIX];
        let mut secret = [0; SECRET_WIDTH];
        key.copy_from_slice(&bytes[..32]);
        prefix.copy_from_slice(&bytes[32..32 + PREFIX]);
        secret.copy_from_slice(&bytes[32 + PREFIX..]);
        Self {
            key,
            prefix,
            secret,
        }
    }

    pub(crate) fn bytes(&self) -> [u8; REQUEST] {
        let mut out = [0; REQUEST];
        out[..32].copy_from_slice(&self.key);
        out[32..32 + PREFIX].copy_from_slice(&self.prefix);
        out[32 + PREFIX..].copy_from_slice(&self.secret);
        out
    }

    /// The device key the request names.
    #[must_use]
    pub const fn key(&self) -> &[u8; 32] {
        &self.key
    }

    /// Whether the request names the account rooted at `root`.
    #[must_use]
    pub fn names(&self, root: &Digest) -> bool {
        root.get(..PREFIX) == Some(&self.prefix[..])
    }

    /// Whether the key it names is a point a member may be added under (docs/spec/sync/keys.yaml,
    /// Strict).
    #[must_use]
    pub fn strong(&self) -> bool {
        strong(&self.key)
    }

    /// The proof an `Approved` of this request's key in the account rooted at `root` carries.
    ///
    /// # Errors
    /// None: HMAC takes a key of any length.
    pub fn proof(&self, root: &Digest) -> Result<[u8; 32], SealError> {
        let mac = self.mac(root)?;
        Ok(mac.finalize().into_bytes().into())
    }

    /// Whether `proof` is the one this request's secret makes for its key in the account rooted
    /// at `root`, compared in constant time.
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
        Ok(mac)
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}
