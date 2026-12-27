//! docs/spec/runtime/engine.yaml, Crypto

use der::Decode;
use der::asn1::{BitStringRef, OctetStringRef};
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};

use super::algorithm::unnamed;
use super::document::{self, Refusals, refusals};
use super::key::{Document, Key, Members, Scheme, with_private};
use super::lattice::Group;
use super::{Entropy, base64url, data, failed};
use crate::native::{Call, Fault};

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) trait Curve: Sync {
    fn public(&self, secret: [u8; 32]) -> [u8; 32];

    fn agrees(&self, _public: Option<BitStringRef<'_>>, _secret: [u8; 32]) -> bool {
        true
    }

    fn sign(&self, _secret: &[u8], _data: &[u8]) -> Result<Vec<u8>, Fault> {
        Err(unnamed())
    }

    fn verify(&self, _public: &[u8], _data: &[u8], _signature: &[u8]) -> Result<bool, Fault> {
        Err(unnamed())
    }

    fn derive(&self, _secret: &[u8], _public: &[u8]) -> Result<Vec<u8>, Fault> {
        Err(unnamed())
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Okp {
    arcs: &'static [u8],
    spki: Refusals,
    pkcs8: Refusals,
    curve: &'static dyn Curve,
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Ed25519;

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct X25519;

pub(super) const ED25519: Okp = Okp {
    arcs: &[0x2b, 0x65, 0x70],
    spki: refusals!(data, "SubjectPublicKeyInfo", "is not id-Ed25519"),
    pkcs8: refusals!(ed25519_private, "PrivateKeyInfo", "is not id-X25519"),
    curve: &Ed25519,
};

pub(super) const X25519_KEYS: Okp = Okp {
    arcs: &[0x2b, 0x65, 0x6e],
    spki: refusals!(data, "SubjectPublicKeyInfo", "is not id-X25519"),
    pkcs8: refusals!(data, "PrivateKeyInfo", "is not id-X25519"),
    curve: &X25519,
};

#[cold]
#[optimize(size)]
#[inline(never)]
fn ed25519_private(_: &str) -> Fault {
    failed("DataError", "Invalid Ed25519 private key")
}

fn exact(bytes: &[u8]) -> Option<[u8; 32]> {
    <[u8; 32]>::try_from(bytes).ok()
}

fn agreed(secret: [u8; 32], peer: [u8; 32]) -> x25519_dalek::SharedSecret {
    x25519_dalek::StaticSecret::from(secret).diffie_hellman(&x25519_dalek::PublicKey::from(peer))
}

impl Curve for Ed25519 {
    fn public(&self, secret: [u8; 32]) -> [u8; 32] {
        SigningKey::from_bytes(&secret).verifying_key().to_bytes()
    }

    fn agrees(&self, public: Option<BitStringRef<'_>>, secret: [u8; 32]) -> bool {
        public.is_none_or(|public| public.as_bytes() == Some(&self.public(secret)[..]))
    }

    fn sign(&self, secret: &[u8], data: &[u8]) -> Result<Vec<u8>, Fault> {
        let secret =
            exact(secret).ok_or_else(|| failed("OperationError", "ED25519 signing failed"))?;
        Ok(SigningKey::from_bytes(&secret)
            .sign(data)
            .to_bytes()
            .to_vec())
    }

    fn verify(&self, public: &[u8], data: &[u8], signature: &[u8]) -> Result<bool, Fault> {
        Ok(exact(public)
            .and_then(|public| VerifyingKey::from_bytes(&public).ok())
            .zip(ed25519_dalek::Signature::from_slice(signature).ok())
            .is_some_and(|(key, signature)| key.verify(data, &signature).is_ok()))
    }
}

impl Curve for X25519 {
    fn public(&self, secret: [u8; 32]) -> [u8; 32] {
        let secret = x25519_dalek::StaticSecret::from(secret);
        x25519_dalek::PublicKey::from(&secret).to_bytes()
    }

    fn derive(&self, secret: &[u8], public: &[u8]) -> Result<Vec<u8>, Fault> {
        let failure = || failed("OperationError", "X25519 key derivation failed");
        let secret = exact(secret).ok_or_else(failure)?;
        let shared = agreed(secret, exact(public).ok_or_else(failure)?);
        if !shared.was_contributory() {
            return Err(failure());
        }
        Ok(shared.as_bytes().to_vec())
    }
}

impl Group for X25519 {
    fn scalar(&self, seed: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
        exact(seed).map(|secret| (seed.to_vec(), Curve::public(self, secret).to_vec()))
    }

    fn shared(&self, secret: &[u8], element: &[u8]) -> Option<Vec<u8>> {
        exact(secret)
            .zip(exact(element))
            .map(|(secret, element)| agreed(secret, element).as_bytes().to_vec())
    }
}

impl Okp {
    /// docs/spec/runtime/engine.yaml, Crypto
    fn secret(&self, document: &[u8]) -> Result<[u8; 32], Fault> {
        let refusals = &self.pkcs8;
        let info = pkcs8::PrivateKeyInfoRef::from_der(document)
            .map_err(|_| (refusals.refuse)("invalid X25519 PrivateKeyInfo"))?;
        document::checked(&info.algorithm, self.arcs, refusals)?;
        let secret = <&OctetStringRef>::from_der(info.private_key.as_bytes())
            .ok()
            .and_then(|inner| exact(inner.as_bytes()))
            .ok_or_else(|| (refusals.refuse)("invalid X25519 private key"))?;
        if !self.curve.agrees(info.public_key, secret) {
            return Err((refusals.refuse)(""));
        }
        Ok(secret)
    }

    fn spki(&self, document: &[u8]) -> Result<Vec<u8>, Fault> {
        let info = spki::SubjectPublicKeyInfoRef::from_der(document)
            .map_err(|_| data("invalid SubjectPublicKeyInfo document"))?;
        document::checked(&info.algorithm, self.arcs, &self.spki)?;
        let key = info
            .subject_public_key
            .as_bytes()
            .and_then(exact)
            .ok_or_else(|| data("SubjectPublicKeyInfo public key has wrong length"))?;
        Ok(key.to_vec())
    }

    fn private(&self, secret: [u8; 32]) -> Key {
        Key::private(secret.to_vec(), self.curve.public(secret).to_vec())
    }
}

impl Scheme for Okp {
    fn import(&self, format: &str, bytes: &[u8]) -> Result<Key, Fault> {
        match format {
            "pkcs8" => Ok(self.private(self.secret(bytes)?)),
            "spki" => self.spki(bytes).map(Key::public),
            _ => Ok(Key::public(bytes.to_vec())),
        }
    }

    fn public(&self, secret: &[u8]) -> Result<Vec<u8>, Fault> {
        let secret = exact(secret).ok_or_else(|| Fault::kind("a secret of 32 bytes"))?;
        Ok(self.curve.public(secret).to_vec())
    }

    fn document<'a>(
        &self,
        secret: Option<&'a [u8]>,
        public: &'a [u8],
        _exponent: &[u8],
    ) -> Result<Document<'a>, Fault> {
        Document::bare(self.arcs, secret, public, document::octets)
    }

    fn members(
        &self,
        _call: &Call<'_>,
        secret: Option<&[u8]>,
        public: &[u8],
    ) -> Result<Members, Fault> {
        Ok(with_private(vec![(c"x", base64url(public))], c"d", secret))
    }

    fn generate(&self, call: &mut Call<'_>) -> Result<Key, Fault> {
        let mut entropy = Entropy::open(call)?;
        let mut secret = [0u8; 32];
        entropy.fill(&mut secret)?;
        Ok(self.private(secret))
    }

    fn sign(&self, _call: &mut Call<'_>, key: &[u8], data: &[u8]) -> Result<Vec<u8>, Fault> {
        self.curve.sign(key, data)
    }

    fn verify(
        &self,
        _call: &Call<'_>,
        key: &[u8],
        data: &[u8],
        signature: &[u8],
    ) -> Result<bool, Fault> {
        self.curve.verify(key, data, signature)
    }

    fn derive(&self, secret: &[u8], public: &[u8]) -> Result<Vec<u8>, Fault> {
        self.curve.derive(secret, public)
    }
}
