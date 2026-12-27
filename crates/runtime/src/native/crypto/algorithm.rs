//! docs/spec/runtime/engine.yaml, Crypto

use super::curve::Named;
use super::edwards::Curve;
use super::lattice::{Dsa, Hybrid, Kem, Lattice};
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

impl Hash {
    pub(super) fn decode(call: &Call<'_>, at: usize) -> Result<Self, Fault> {
        match Algorithm::decode(call, at)? {
            Algorithm::Hash(hash) => Ok(hash),
            _ => Err(Fault::kind("a hash the shim does not name")),
        }
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
#[derive(Clone, Copy)]
pub(super) enum Algorithm {
    Hash(Hash),
    Hmac,
    Aes,
    AesKw,
    Derivation,
    Rsa { pss: bool },
    Ec,
    Curve(Named),
    Okp(Curve),
    Lattice(Lattice),
}

const NAMES: &[(&str, Algorithm)] = &[
    ("SHA-1", Algorithm::Hash(Hash::Sha1)),
    ("SHA-256", Algorithm::Hash(Hash::Sha256)),
    ("SHA-384", Algorithm::Hash(Hash::Sha384)),
    ("SHA-512", Algorithm::Hash(Hash::Sha512)),
    ("HMAC", Algorithm::Hmac),
    ("AES-CTR", Algorithm::Aes),
    ("AES-CBC", Algorithm::Aes),
    ("AES-GCM", Algorithm::Aes),
    ("AES-KW", Algorithm::AesKw),
    ("PBKDF2", Algorithm::Derivation),
    ("HKDF", Algorithm::Derivation),
    ("RSASSA-PKCS1-v1_5", Algorithm::Rsa { pss: false }),
    ("RSA-PSS", Algorithm::Rsa { pss: true }),
    ("RSA-OAEP", Algorithm::Rsa { pss: false }),
    ("ECDSA", Algorithm::Ec),
    ("ECDH", Algorithm::Ec),
    ("P-256", Algorithm::Curve(Named::P256)),
    ("P-384", Algorithm::Curve(Named::P384)),
    ("P-521", Algorithm::Curve(Named::P521)),
    ("Ed25519", Algorithm::Okp(Curve::Ed25519)),
    ("X25519", Algorithm::Okp(Curve::X25519)),
    ("ML-DSA-44", Algorithm::Lattice(Lattice::Dsa(Dsa::L44))),
    ("ML-DSA-65", Algorithm::Lattice(Lattice::Dsa(Dsa::L65))),
    ("ML-DSA-87", Algorithm::Lattice(Lattice::Dsa(Dsa::L87))),
    ("ML-KEM-512", Algorithm::Lattice(Lattice::Kem(Kem::K512))),
    ("ML-KEM-768", Algorithm::Lattice(Lattice::Kem(Kem::K768))),
    ("ML-KEM-1024", Algorithm::Lattice(Lattice::Kem(Kem::K1024))),
    (
        "MLKEM768-P256",
        Algorithm::Lattice(Lattice::Hybrid(Hybrid::P256)),
    ),
    (
        "MLKEM768-X25519",
        Algorithm::Lattice(Lattice::Hybrid(Hybrid::X25519)),
    ),
    (
        "MLKEM1024-P384",
        Algorithm::Lattice(Lattice::Hybrid(Hybrid::P384)),
    ),
];

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unnamed() -> Fault {
    Fault::kind("an algorithm the shim does not name")
}

impl Algorithm {
    pub(super) fn decode(call: &Call<'_>, at: usize) -> Result<Self, Fault> {
        let text = call.text(at)?;
        NAMES
            .iter()
            .find(|(name, _)| *name == text.str())
            .map(|&(_, algorithm)| algorithm)
            .ok_or_else(unnamed)
    }

    fn family(self) -> Option<&'static str> {
        Some(match self {
            Self::Hash(_) => "hash",
            Self::Hmac => "hmac",
            Self::Aes => "aes",
            Self::AesKw => "aes-kw",
            Self::Derivation => "derivation",
            Self::Rsa { .. } => "rsa",
            Self::Ec => "ec",
            Self::Curve(_) => return None,
            Self::Okp(_) => "okp",
            Self::Lattice(Lattice::Dsa(_)) => "dsa",
            Self::Lattice(Lattice::Kem(_)) => "kem",
            Self::Lattice(Lattice::Hybrid(_)) => "hybrid",
        })
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn named<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let text = call.text(0)?;
    let found = NAMES.iter().find(|(name, _)| {
        name.bytes()
            .map(|byte| byte.to_ascii_lowercase())
            .eq(text.bytes().iter().copied())
    });
    let Some((name, family)) =
        found.and_then(|&(name, algorithm)| Some((name, algorithm.family()?)))
    else {
        return Ok(call.ctx.null());
    };
    let answer = call.ctx.object()?;
    answer.set(c"family", call.ctx.string(family)?);
    answer.set(c"name", call.ctx.string(name)?);
    Ok(answer)
}
