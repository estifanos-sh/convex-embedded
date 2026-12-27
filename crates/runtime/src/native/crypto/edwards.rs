//! docs/spec/runtime/engine.yaml, Crypto

use der::Decode;
use der::asn1::OctetStringRef;
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};

use super::key::Key;
use super::{Entropy, failed};
use crate::native::{Call, Fault};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Curve {
    Ed25519,
    X25519,
}

impl Curve {
    /// docs/spec/runtime/engine.yaml, Crypto
    pub(super) fn arcs(self) -> &'static [u8] {
        match self {
            Self::Ed25519 => &[0x2b, 0x65, 0x70],
            Self::X25519 => &[0x2b, 0x65, 0x6e],
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Ed25519 => "Ed25519",
            Self::X25519 => "X25519",
        }
    }

    pub(super) fn public(self, secret: [u8; 32]) -> [u8; 32] {
        match self {
            Self::Ed25519 => SigningKey::from_bytes(&secret).verifying_key().to_bytes(),
            Self::X25519 => {
                let secret = x25519_dalek::StaticSecret::from(secret);
                x25519_dalek::PublicKey::from(&secret).to_bytes()
            }
        }
    }
}

pub(super) fn exact(bytes: &[u8]) -> Option<[u8; 32]> {
    <[u8; 32]>::try_from(bytes).ok()
}

/// docs/spec/runtime/engine.yaml, Crypto
fn secret(curve: Curve, document: &[u8]) -> Result<[u8; 32], Fault> {
    let refused = |message: &str| match curve {
        Curve::Ed25519 => failed("DataError", "Invalid Ed25519 private key"),
        Curve::X25519 => failed("DataError", message),
    };
    let info = pkcs8::PrivateKeyInfoRef::from_der(document)
        .map_err(|_| refused("invalid X25519 PrivateKeyInfo"))?;
    if info.algorithm.oid.as_bytes() != curve.arcs() {
        return Err(refused("PrivateKeyInfo algorithm is not id-X25519"));
    }
    if info.algorithm.parameters.is_some() {
        return Err(refused("PrivateKeyInfo parameters must not be present"));
    }
    let secret = <&OctetStringRef>::from_der(info.private_key.as_bytes())
        .ok()
        .and_then(|inner| exact(inner.as_bytes()))
        .ok_or_else(|| refused("invalid X25519 private key"))?;
    if curve == Curve::Ed25519
        && let Some(public) = info.public_key
        && public.as_bytes() != Some(&curve.public(secret)[..])
    {
        return Err(refused(""));
    }
    Ok(secret)
}

pub(super) fn import(curve: Curve, format: &str, bytes: &[u8]) -> Result<Key, Fault> {
    match format {
        "pkcs8" => {
            let secret = secret(curve, bytes)?;
            Ok(Key::private(secret.to_vec(), curve.public(secret).to_vec()))
        }
        "spki" => spki(curve, bytes).map(Key::public),
        _ => Ok(Key::public(bytes.to_vec())),
    }
}

fn spki(curve: Curve, document: &[u8]) -> Result<Vec<u8>, Fault> {
    let info = spki::SubjectPublicKeyInfoRef::from_der(document)
        .map_err(|_| failed("DataError", "invalid SubjectPublicKeyInfo document"))?;
    if info.algorithm.oid.as_bytes() != curve.arcs() {
        let message = format!("SubjectPublicKeyInfo algorithm is not id-{}", curve.name());
        return Err(failed("DataError", &message));
    }
    if info.algorithm.parameters.is_some() {
        return Err(failed(
            "DataError",
            "SubjectPublicKeyInfo parameters must not be present",
        ));
    }
    let key = info
        .subject_public_key
        .as_bytes()
        .and_then(exact)
        .ok_or_else(|| {
            failed(
                "DataError",
                "SubjectPublicKeyInfo public key has wrong length",
            )
        })?;
    Ok(key.to_vec())
}

pub(super) fn generate(call: &mut Call<'_>, curve: Curve) -> Result<Key, Fault> {
    let mut entropy = Entropy::open(call)?;
    let mut secret = [0u8; 32];
    entropy.fill(&mut secret)?;
    Ok(Key::private(secret.to_vec(), curve.public(secret).to_vec()))
}

pub(super) fn sign(secret: &[u8], data: &[u8]) -> Result<Vec<u8>, Fault> {
    let secret = exact(secret).ok_or_else(|| failed("OperationError", "ED25519 signing failed"))?;
    Ok(SigningKey::from_bytes(&secret)
        .sign(data)
        .to_bytes()
        .to_vec())
}

pub(super) fn verify(x: &[u8], signature: &[u8], data: &[u8]) -> bool {
    exact(x)
        .and_then(|x| VerifyingKey::from_bytes(&x).ok())
        .zip(ed25519_dalek::Signature::from_slice(signature).ok())
        .is_some_and(|(key, signature)| key.verify(data, &signature).is_ok())
}

pub(super) fn derive(secret: &[u8], peer: &[u8]) -> Result<Vec<u8>, Fault> {
    let failure = || failed("OperationError", "X25519 key derivation failed");
    let secret = exact(secret).ok_or_else(failure)?;
    let peer = exact(peer).ok_or_else(failure)?;
    let shared = x25519_dalek::StaticSecret::from(secret)
        .diffie_hellman(&x25519_dalek::PublicKey::from(peer));
    if !shared.was_contributory() {
        return Err(failure());
    }
    Ok(shared.as_bytes().to_vec())
}
