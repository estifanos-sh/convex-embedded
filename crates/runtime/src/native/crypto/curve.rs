//! docs/spec/runtime/engine.yaml, Crypto

use std::ffi::CStr;

use der::asn1::ObjectIdentifier;
use der::{Decode, Encode};
use ecdsa::hazmat::{sign_prehashed, verify_prehashed};
use ecdsa::{EcdsaCurve, Signature};
use elliptic_curve::sec1::{FromSec1Point, ModulusSize, ToSec1Point};
use elliptic_curve::{
    AffinePoint, CurveArithmetic, FieldBytes, FieldBytesSize, Generate, NonZeroScalar, PrimeField,
    PublicKey,
};
use p256::NistP256;
use p384::NistP384;
use p521::NistP521;
use sec1::EcPrivateKey;

use super::algorithm::Hash;
use super::document;
use super::key::Key;
use super::{Entropy, base64url, failed, member};
use crate::native::{Call, Fault};

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) const EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];

/// docs/spec/runtime/engine.yaml, Crypto
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Named {
    P256,
    P384,
    P521,
}

impl Named {
    pub(super) fn arcs(self) -> &'static [u8] {
        match self {
            Self::P256 => &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07],
            Self::P384 => &[0x2b, 0x81, 0x04, 0x00, 0x22],
            Self::P521 => &[0x2b, 0x81, 0x04, 0x00, 0x23],
        }
    }

    fn of(identifier: &ObjectIdentifier) -> Option<Self> {
        [Self::P256, Self::P384, Self::P521]
            .into_iter()
            .find(|named| named.arcs() == identifier.as_bytes())
    }

    fn size(self) -> usize {
        match self {
            Self::P256 => 32,
            Self::P384 => 48,
            Self::P521 => 66,
        }
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
macro_rules! by_curve {
    ($named:expr, $curve:ident => $body:expr) => {
        match $named {
            Named::P256 => {
                type $curve = NistP256;
                $body
            }
            Named::P384 => {
                type $curve = NistP384;
                $body
            }
            Named::P521 => {
                type $curve = NistP521;
                $body
            }
        }
    };
}

/// docs/spec/runtime/engine.yaml, Crypto
fn uncompressed<C>(bytes: &[u8]) -> Option<Vec<u8>>
where
    C: CurveArithmetic,
    FieldBytesSize<C>: ModulusSize,
    AffinePoint<C>: FromSec1Point<C> + ToSec1Point<C>,
{
    let key = PublicKey::<C>::from_sec1_bytes(bytes).ok()?;
    Some(key.to_sec1_point(false).as_bytes().to_vec())
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn scalar<C>(d: &[u8]) -> Option<(NonZeroScalar<C>, Vec<u8>)>
where
    C: CurveArithmetic,
    FieldBytesSize<C>: ModulusSize,
    AffinePoint<C>: FromSec1Point<C> + ToSec1Point<C>,
{
    let repr = FieldBytes::<C>::try_from(d).ok()?;
    let secret = NonZeroScalar::<C>::from_repr(repr).into_option()?;
    let point = PublicKey::<C>::from_secret_scalar(&secret)
        .to_sec1_point(false)
        .as_bytes()
        .to_vec();
    Some((secret, point))
}

fn point_of(named: Named, bytes: &[u8]) -> Option<Vec<u8>> {
    by_curve!(named, C => uncompressed::<C>(bytes))
}

fn public_of(named: Named, d: &[u8]) -> Option<Vec<u8>> {
    by_curve!(named, C => scalar::<C>(d).map(|(_, point)| point))
}

/// docs/spec/runtime/engine.yaml, Crypto
fn sized(bytes: &[u8], size: usize) -> Option<Vec<u8>> {
    let skip = bytes.iter().take_while(|&&byte| byte == 0).count();
    let digits = &bytes[skip..];
    if digits.len() > size {
        return None;
    }
    let mut out = vec![0u8; size - digits.len()];
    out.extend_from_slice(digits);
    Some(out)
}

pub(super) fn import(named: Named, format: &str, bytes: &[u8]) -> Result<Key, Fault> {
    match format {
        "pkcs8" => pkcs8(named, bytes),
        "spki" => spki(named, bytes).map(Key::public),
        _ => point_of(named, bytes)
            .map(Key::public)
            .ok_or_else(|| failed("DataError", "invalid EC public key")),
    }
}

fn pkcs8(named: Named, document: &[u8]) -> Result<Key, Fault> {
    let unreadable = || failed("DataError", "invalid PublicKeyInfo");
    let info = pkcs8::PrivateKeyInfoRef::from_der(document).map_err(|_| unreadable())?;
    if info.algorithm.oid.as_bytes() != EC_PUBLIC_KEY {
        return Err(failed("DataError", "not an EC key"));
    }
    let curve = info
        .algorithm
        .parameters
        .and_then(|parameters| parameters.decode_as::<ObjectIdentifier>().ok())
        .ok_or_else(unreadable)?;
    if Named::of(&curve) != Some(named) {
        return Err(failed("DataError", "EC curve mismatch"));
    }
    let inner =
        sec1::EcPrivateKey::from_der(info.private_key.as_bytes()).map_err(|_| unreadable())?;
    let invalid = || failed("DataError", "invalid EC key");
    let d = sized(inner.private_key, named.size()).ok_or_else(invalid)?;
    let point = public_of(named, &d).ok_or_else(invalid)?;
    if let Some(given) = inner.public_key {
        let given = point_of(named, given).ok_or_else(unreadable)?;
        if given != point {
            return Err(invalid());
        }
    }
    Ok(Key::private(d, point))
}

fn spki(named: Named, document: &[u8]) -> Result<Vec<u8>, Fault> {
    let unreadable = || failed("DataError", "invalid SubjectPublicKeyInfo document");
    let info = spki::SubjectPublicKeyInfoRef::from_der(document).map_err(|_| unreadable())?;
    let curve = match info.algorithm.parameters {
        Some(parameters) => Some(
            parameters
                .decode_as::<ObjectIdentifier>()
                .map_err(|_| unreadable())?,
        ),
        None => None,
    };
    if info.algorithm.oid.as_bytes() != EC_PUBLIC_KEY {
        return Err(failed("DataError", "algorithm oid is not id-ecPublicKey"));
    }
    let curve = curve
        .and_then(|curve| Named::of(&curve))
        .ok_or_else(|| failed("DataError", "unknown ECParameters"))?;
    if curve != named {
        return Err(failed("DataError", "EC curve mismatch"));
    }
    point_of(named, info.subject_public_key.raw_bytes())
        .ok_or_else(|| failed("DataError", "invalid SubjectPublicKey"))
}

pub(super) fn jwk(call: &Call<'_>, named: Named) -> Result<Key, Fault> {
    let size = named.size();
    let coordinates = || failed("DataError", "invalid EC public key coordinates");
    let coordinate = |at: usize| -> Result<Vec<u8>, Fault> {
        member(call, at)?
            .filter(|bytes| bytes.len() == size)
            .ok_or_else(coordinates)
    };
    let (x, y) = (coordinate(1)?, coordinate(2)?);
    let encoded = [&[0x04][..], &x, &y].concat();
    let point = point_of(named, &encoded).ok_or_else(coordinates)?;
    if call.arg(3).is_null() {
        return Ok(Key::public(point));
    }
    let invalid = || failed("DataError", "invalid EC private key");
    let d = member(call, 3)?
        .filter(|bytes| bytes.len() == size)
        .ok_or_else(invalid)?;
    if public_of(named, &d).as_ref() != Some(&point) {
        return Err(invalid());
    }
    Ok(Key::private(d, point))
}

pub(super) fn encoded(d: &[u8], point: &[u8]) -> Result<Vec<u8>, Fault> {
    EcPrivateKey {
        private_key: d,
        parameters: None,
        public_key: Some(point),
    }
    .to_der()
    .map_err(document::refused)
}

pub(super) fn coordinates(named: Named, point: &[u8]) -> Vec<(&'static CStr, String)> {
    let size = named.size();
    let x = point.get(1..=size).unwrap_or_default();
    let y = point.get(size + 1..).unwrap_or_default();
    vec![(c"x", base64url(x)), (c"y", base64url(y))]
}

/// docs/spec/runtime/engine.yaml, Crypto, Entropy
fn signed<C>(d: &[u8], digest: &[u8], entropy: &Entropy) -> Option<Vec<u8>>
where
    C: CurveArithmetic + EcdsaCurve,
    FieldBytesSize<C>: ModulusSize,
    AffinePoint<C>: FromSec1Point<C> + ToSec1Point<C>,
{
    let (secret, _) = scalar::<C>(d)?;
    loop {
        let nonce = entropy.scalar::<C>()?;
        if let Ok((signature, _)) = sign_prehashed::<C>(&secret, &nonce, digest) {
            return Some(signature.to_bytes().to_vec());
        }
    }
}

fn verified<C>(point: &[u8], signature: &[u8], digest: &[u8]) -> bool
where
    C: CurveArithmetic + EcdsaCurve,
    FieldBytesSize<C>: ModulusSize,
    AffinePoint<C>: FromSec1Point<C> + ToSec1Point<C>,
{
    let (Ok(key), Ok(signature)) = (
        PublicKey::<C>::from_sec1_bytes(point),
        Signature::<C>::from_slice(signature),
    ) else {
        return false;
    };
    verify_prehashed::<C>(&key.to_projective(), digest, &signature).is_ok()
}

pub(super) fn sign(
    call: &mut Call<'_>,
    named: Named,
    hash: Hash,
    d: &[u8],
    data: &[u8],
) -> Result<Vec<u8>, Fault> {
    let entropy = Entropy::open(call)?;
    let digest = hash.digest(data);
    by_curve!(named, C => signed::<C>(d, &digest, &entropy))
        .ok_or_else(|| failed("OperationError", "ECDSA signing failed"))
}

pub(super) fn verify(
    named: Named,
    hash: Hash,
    point: &[u8],
    signature: &[u8],
    data: &[u8],
) -> bool {
    let digest = hash.digest(data);
    by_curve!(named, C => verified::<C>(point, signature, &digest))
}

pub(super) fn shared<C>(d: &[u8], point: &[u8]) -> Option<Vec<u8>>
where
    C: CurveArithmetic,
    FieldBytesSize<C>: ModulusSize,
    AffinePoint<C>: FromSec1Point<C> + ToSec1Point<C>,
{
    let (secret, _) = scalar::<C>(d)?;
    let key = PublicKey::<C>::from_sec1_bytes(point).ok()?;
    let shared = elliptic_curve::ecdh::diffie_hellman(secret, key.as_affine());
    Some(shared.raw_secret_bytes().to_vec())
}

pub(super) fn derive(named: Named, d: &[u8], point: &[u8]) -> Result<Vec<u8>, Fault> {
    by_curve!(named, C => shared::<C>(d, point))
        .ok_or_else(|| failed("OperationError", "ECDH key derivation failed"))
}

fn generated<C>(entropy: &Entropy) -> Option<(Vec<u8>, Vec<u8>)>
where
    C: CurveArithmetic,
    FieldBytesSize<C>: ModulusSize,
    AffinePoint<C>: FromSec1Point<C> + ToSec1Point<C>,
{
    let secret = entropy.scalar::<C>()?;
    let point = PublicKey::<C>::from_secret_scalar(&secret)
        .to_sec1_point(false)
        .as_bytes()
        .to_vec();
    Some((secret.to_repr().to_vec(), point))
}

impl Entropy {
    /// docs/spec/runtime/engine.yaml, Crypto, Entropy
    fn scalar<C: CurveArithmetic>(&self) -> Option<NonZeroScalar<C>> {
        NonZeroScalar::<C>::try_generate_from_rng(&mut self.rng().0).ok()
    }
}

pub(super) fn generate(call: &mut Call<'_>, named: Named) -> Result<Key, Fault> {
    let entropy = Entropy::open(call)?;
    let (d, point) =
        by_curve!(named, C => generated::<C>(&entropy)).ok_or_else(super::unavailable)?;
    Ok(Key::private(d, point))
}
