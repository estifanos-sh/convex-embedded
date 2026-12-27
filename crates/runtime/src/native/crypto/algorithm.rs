//! docs/spec/runtime/engine.yaml, Crypto

use super::key::{Scheme, Unkeyed};
use super::secret::Mac;
use super::{Member, curve, edwards, lattice, record, rsa};
use crate::native::{Call, Fault};
use crate::value::Held;

/// docs/spec/runtime/engine.yaml, Crypto
#[derive(Clone, Copy)]
pub(super) enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

/// docs/spec/runtime/engine.yaml, Crypto
macro_rules! by_hash {
    ($hash:expr, $digest:ident => $body:expr) => {
        match $hash {
            $crate::native::crypto::algorithm::Hash::Sha1 => {
                type $digest = sha1::Sha1;
                $body
            }
            $crate::native::crypto::algorithm::Hash::Sha256 => {
                type $digest = sha2::Sha256;
                $body
            }
            $crate::native::crypto::algorithm::Hash::Sha384 => {
                type $digest = sha2::Sha384;
                $body
            }
            $crate::native::crypto::algorithm::Hash::Sha512 => {
                type $digest = sha2::Sha512;
                $body
            }
        }
    };
}
pub(super) use by_hash;

/// docs/spec/runtime/engine.yaml, Crypto
#[derive(Clone, Copy)]
pub(super) enum Algorithm {
    Hash(Hash),
    Keyed(&'static dyn Scheme),
}

impl Hash {
    pub(super) fn decode(call: &Call<'_>, at: usize) -> Result<Self, Fault> {
        match Algorithm::decode(call, at)? {
            Algorithm::Hash(hash) => Ok(hash),
            Algorithm::Keyed(_) => Err(Fault::kind("a hash the shim does not name")),
        }
    }
}

impl Algorithm {
    pub(super) fn decode(call: &Call<'_>, at: usize) -> Result<Self, Fault> {
        let text = call.text(at)?;
        NAMES
            .iter()
            .find(|row| row.name == text.str())
            .map(|row| row.algorithm)
            .ok_or_else(unnamed)
    }

    pub(super) fn scheme(self) -> &'static dyn Scheme {
        match self {
            Self::Hash(_) => &Unkeyed,
            Self::Keyed(scheme) => scheme,
        }
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
struct Row {
    name: &'static str,
    family: Option<&'static str>,
    algorithm: Algorithm,
}

impl Row {
    const fn new(name: &'static str, family: Option<&'static str>, algorithm: Algorithm) -> Self {
        Self {
            name,
            family,
            algorithm,
        }
    }
}

#[rustfmt::skip]
const NAMES: &[Row] = &[
    Row::new("SHA-1", Some("hash"), Algorithm::Hash(Hash::Sha1)),
    Row::new("SHA-256", Some("hash"), Algorithm::Hash(Hash::Sha256)),
    Row::new("SHA-384", Some("hash"), Algorithm::Hash(Hash::Sha384)),
    Row::new("SHA-512", Some("hash"), Algorithm::Hash(Hash::Sha512)),
    Row::new("HMAC", Some("hmac"), Algorithm::Keyed(&Mac)),
    Row::new("AES-CTR", Some("aes"), Algorithm::Keyed(&Unkeyed)),
    Row::new("AES-CBC", Some("aes"), Algorithm::Keyed(&Unkeyed)),
    Row::new("AES-GCM", Some("aes"), Algorithm::Keyed(&Unkeyed)),
    Row::new("AES-KW", Some("aes-kw"), Algorithm::Keyed(&Unkeyed)),
    Row::new("PBKDF2", Some("derivation"), Algorithm::Keyed(&Unkeyed)),
    Row::new("HKDF", Some("derivation"), Algorithm::Keyed(&Unkeyed)),
    Row::new("RSASSA-PKCS1-v1_5", Some("rsa"), Algorithm::Keyed(&rsa::PKCS1)),
    Row::new("RSA-PSS", Some("rsa"), Algorithm::Keyed(&rsa::PSS)),
    Row::new("RSA-OAEP", Some("rsa"), Algorithm::Keyed(&rsa::PKCS1)),
    Row::new("ECDSA", Some("ec"), Algorithm::Keyed(&Unkeyed)),
    Row::new("ECDH", Some("ec"), Algorithm::Keyed(&Unkeyed)),
    Row::new("P-256", None, Algorithm::Keyed(&curve::P256)),
    Row::new("P-384", None, Algorithm::Keyed(&curve::P384)),
    Row::new("P-521", None, Algorithm::Keyed(&curve::P521)),
    Row::new("Ed25519", Some("okp"), Algorithm::Keyed(&edwards::ED25519)),
    Row::new("X25519", Some("okp"), Algorithm::Keyed(&edwards::X25519_KEYS)),
    Row::new("ML-DSA-44", Some("dsa"), Algorithm::Keyed(&lattice::DSA_44)),
    Row::new("ML-DSA-65", Some("dsa"), Algorithm::Keyed(&lattice::DSA_65)),
    Row::new("ML-DSA-87", Some("dsa"), Algorithm::Keyed(&lattice::DSA_87)),
    Row::new("ML-KEM-512", Some("kem"), Algorithm::Keyed(&lattice::KEM_512)),
    Row::new("ML-KEM-768", Some("kem"), Algorithm::Keyed(&lattice::KEM_768)),
    Row::new("ML-KEM-1024", Some("kem"), Algorithm::Keyed(&lattice::KEM_1024)),
    Row::new("MLKEM768-P256", Some("hybrid"), Algorithm::Keyed(&lattice::HYBRID_P256)),
    Row::new("MLKEM768-X25519", Some("hybrid"), Algorithm::Keyed(&lattice::HYBRID_X25519)),
    Row::new("MLKEM1024-P384", Some("hybrid"), Algorithm::Keyed(&lattice::HYBRID_P384)),
];

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unnamed() -> Fault {
    Fault::kind("an algorithm the shim does not name")
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn named<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let text = call.text(0)?;
    let found = NAMES.iter().find(|row| {
        row.name
            .bytes()
            .map(|byte| byte.to_ascii_lowercase())
            .eq(text.bytes().iter().copied())
    });
    let Some((name, family)) = found.and_then(|row| Some((row.name, row.family?))) else {
        return Ok(call.ctx.null());
    };
    let members = [
        (c"family", Member::Text(family)),
        (c"name", Member::Text(name)),
    ];
    record(call, &mut members.into_iter())
}
