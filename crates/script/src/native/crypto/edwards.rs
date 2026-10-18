//! Ed25519 and X25519. A private key crosses to the shim as its 32 secret bytes, a public key as
//! its 32 bytes.

use der::asn1::OctetStringRef;
use der::Decode;
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};

use super::der::{bits, octets, oid, sequence, VERSION};
use super::{failed, Entropy};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Curve {
    Ed25519,
    X25519,
}

impl Curve {
    fn decode(call: &Call<'_>, at: usize) -> Result<Self, Fault> {
        match call.text(at)?.str() {
            "Ed25519" => Ok(Self::Ed25519),
            "X25519" => Ok(Self::X25519),
            _ => Err(Fault::kind("a curve the shim does not name")),
        }
    }

    /// `id-Ed25519` (1.3.101.112) and `id-X25519` (1.3.101.110)'s arcs.
    fn arcs(self) -> &'static [u8] {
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

    fn public(self, secret: [u8; 32]) -> [u8; 32] {
        match self {
            Self::Ed25519 => SigningKey::from_bytes(&secret).verifying_key().to_bytes(),
            Self::X25519 => {
                let secret = x25519_dalek::StaticSecret::from(secret);
                x25519_dalek::PublicKey::from(&secret).to_bytes()
            }
        }
    }
}

fn exact(bytes: &[u8]) -> Option<[u8; 32]> {
    <[u8; 32]>::try_from(bytes).ok()
}

/// The secret bytes of a `PrivateKeyInfo` (version 1, or version 2 whose public key agrees), with
/// Convex's words for each refusal: aws-lc's one for Ed25519, `x25519.rs`'s for X25519.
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
    if curve == Curve::Ed25519 {
        if let Some(public) = info.public_key {
            if public.as_bytes() != Some(&curve.public(secret)[..]) {
                return Err(refused(""));
            }
        }
    }
    Ok(secret)
}

pub(super) fn pkcs8(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let curve = Curve::decode(call, 0)?;
    let secret = secret(curve, call.bytes(1)?)?;
    Ok(call.uint8(&secret))
}

pub(super) fn spki(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let curve = Curve::decode(call, 0)?;
    let document = call.bytes(1)?;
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
    Ok(call.uint8(&key))
}

pub(super) fn public(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let curve = Curve::decode(call, 0)?;
    let secret = exact(call.bytes(1)?).ok_or_else(|| Fault::kind("a secret of 32 bytes"))?;
    Ok(call.uint8(&curve.public(secret)))
}

pub(super) fn export(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let curve = Curve::decode(call, 0)?;
    let format = call.text(1)?;
    let bytes = call.bytes(2)?;
    let algorithm = sequence(&[&oid(curve.arcs())]);
    let document = if format.str() == "pkcs8" {
        sequence(&[VERSION, &algorithm, &octets(&octets(bytes))])
    } else {
        sequence(&[&algorithm, &bits(bytes)])
    };
    Ok(call.buffer(&document))
}

pub(super) fn generate(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    Curve::decode(call, 0)?;
    let mut entropy = Entropy::open(call)?;
    let mut secret = [0u8; 32];
    entropy.fill(&mut secret)?;
    Ok(call.uint8(&secret))
}

pub(super) fn sign(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let secret =
        exact(call.bytes(0)?).ok_or_else(|| failed("OperationError", "ED25519 signing failed"))?;
    let data = call.bytes(1)?;
    let signature = SigningKey::from_bytes(&secret).sign(data);
    Ok(call.buffer(&signature.to_bytes()))
}

pub(super) fn verify(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let (x, signature, data) = (call.bytes(0)?, call.bytes(1)?, call.bytes(2)?);
    let valid = exact(x)
        .and_then(|x| VerifyingKey::from_bytes(&x).ok())
        .zip(ed25519_dalek::Signature::from_slice(signature).ok())
        .is_some_and(|(key, signature)| key.verify(data, &signature).is_ok());
    Ok(Call::boolean_value(valid))
}

pub(super) fn derive(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let failure = || failed("OperationError", "X25519 key derivation failed");
    let secret = exact(call.bytes(0)?).ok_or_else(failure)?;
    let peer = exact(call.bytes(1)?).ok_or_else(failure)?;
    let shared = x25519_dalek::StaticSecret::from(secret)
        .diffie_hellman(&x25519_dalek::PublicKey::from(peer));
    if !shared.was_contributory() {
        return Err(failure());
    }
    Ok(call.buffer(shared.as_bytes()))
}
