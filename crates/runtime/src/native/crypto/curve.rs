//! docs/spec/runtime/engine.yaml, Crypto

use std::borrow::Cow;
use std::marker::PhantomData;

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
use super::document::{self, Parameters};
use super::key::{Document, Key, Members, Scheme, with_private};
use super::lattice::Group;
use super::{Entropy, base64url, data, failed, member};
use crate::native::{Call, Fault};

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) const EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];

const P256_ARCS: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const P384_ARCS: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];
const P521_ARCS: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x23];

/// docs/spec/runtime/engine.yaml, Crypto
const CURVES: [&[u8]; 3] = [P256_ARCS, P384_ARCS, P521_ARCS];

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Named<C> {
    arcs: &'static [u8],
    size: usize,
    curve: PhantomData<fn() -> C>,
}

pub(super) const P256: Named<NistP256> = Named {
    arcs: P256_ARCS,
    size: 32,
    curve: PhantomData,
};

pub(super) const P384: Named<NistP384> = Named {
    arcs: P384_ARCS,
    size: 48,
    curve: PhantomData,
};

pub(super) const P521: Named<NistP521> = Named {
    arcs: P521_ARCS,
    size: 66,
    curve: PhantomData,
};

/// docs/spec/runtime/engine.yaml, Crypto
fn sized(bytes: &[u8], size: usize) -> Option<Vec<u8>> {
    let skip = bytes.iter().take_while(|&&byte| byte == 0).count();
    let digits = &bytes[skip..];
    let mut out = vec![0u8; size.checked_sub(digits.len())?];
    out.extend_from_slice(digits);
    Some(out)
}

impl Entropy {
    /// docs/spec/runtime/engine.yaml, Crypto, Entropy
    fn scalar<C: CurveArithmetic>(&self) -> Option<NonZeroScalar<C>> {
        NonZeroScalar::<C>::try_generate_from_rng(&mut self.rng().0).ok()
    }
}

impl<C> Named<C>
where
    C: CurveArithmetic + EcdsaCurve,
    FieldBytesSize<C>: ModulusSize,
    AffinePoint<C>: FromSec1Point<C> + ToSec1Point<C>,
{
    fn point_of(bytes: &[u8]) -> Option<Vec<u8>> {
        let key = PublicKey::<C>::from_sec1_bytes(bytes).ok()?;
        Some(key.to_sec1_point(false).as_bytes().to_vec())
    }

    fn point(secret: &NonZeroScalar<C>) -> Vec<u8> {
        PublicKey::<C>::from_secret_scalar(secret)
            .to_sec1_point(false)
            .as_bytes()
            .to_vec()
    }

    fn pair(d: &[u8]) -> Option<(NonZeroScalar<C>, Vec<u8>)> {
        let repr = FieldBytes::<C>::try_from(d).ok()?;
        let secret = NonZeroScalar::<C>::from_repr(repr).into_option()?;
        let point = Self::point(&secret);
        Some((secret, point))
    }

    fn agreement(d: &[u8], point: &[u8]) -> Option<Vec<u8>> {
        let (secret, _) = Self::pair(d)?;
        let key = PublicKey::<C>::from_sec1_bytes(point).ok()?;
        let shared = elliptic_curve::ecdh::diffie_hellman(secret, key.as_affine());
        Some(shared.raw_secret_bytes().to_vec())
    }

    fn matching(&self, curve: &ObjectIdentifier) -> Result<(), Fault> {
        if curve.as_bytes() != self.arcs {
            return Err(data("EC curve mismatch"));
        }
        Ok(())
    }

    fn pkcs8(&self, document: &[u8]) -> Result<Key, Fault> {
        let unreadable = || data("invalid PublicKeyInfo");
        let info = pkcs8::PrivateKeyInfoRef::from_der(document).map_err(|_| unreadable())?;
        document::identified(&info.algorithm, EC_PUBLIC_KEY, data, "not an EC key")?;
        let curve = info
            .algorithm
            .parameters
            .and_then(|parameters| parameters.decode_as::<ObjectIdentifier>().ok())
            .ok_or_else(unreadable)?;
        self.matching(&curve)?;
        let inner =
            EcPrivateKey::from_der(info.private_key.as_bytes()).map_err(|_| unreadable())?;
        let invalid = || data("invalid EC key");
        let d = sized(inner.private_key, self.size).ok_or_else(invalid)?;
        let (_, point) = Self::pair(&d).ok_or_else(invalid)?;
        if let Some(given) = inner.public_key {
            let given = Self::point_of(given).ok_or_else(unreadable)?;
            if given != point {
                return Err(invalid());
            }
        }
        Ok(Key::private(d, point))
    }

    fn spki(&self, document: &[u8]) -> Result<Vec<u8>, Fault> {
        let unreadable = || data("invalid SubjectPublicKeyInfo document");
        let info = spki::SubjectPublicKeyInfoRef::from_der(document).map_err(|_| unreadable())?;
        let curve = info
            .algorithm
            .parameters
            .map(der::AnyRef::decode_as::<ObjectIdentifier>)
            .transpose()
            .map_err(|_| unreadable())?;
        let wrong = "algorithm oid is not id-ecPublicKey";
        document::identified(&info.algorithm, EC_PUBLIC_KEY, data, wrong)?;
        let curve = curve
            .filter(|curve| CURVES.contains(&curve.as_bytes()))
            .ok_or_else(|| data("unknown ECParameters"))?;
        self.matching(&curve)?;
        Self::point_of(info.subject_public_key.raw_bytes())
            .ok_or_else(|| data("invalid SubjectPublicKey"))
    }
}

impl<C> Scheme for Named<C>
where
    C: CurveArithmetic + EcdsaCurve,
    FieldBytesSize<C>: ModulusSize,
    AffinePoint<C>: FromSec1Point<C> + ToSec1Point<C>,
{
    fn import(&self, format: &str, bytes: &[u8]) -> Result<Key, Fault> {
        match format {
            "pkcs8" => self.pkcs8(bytes),
            "spki" => self.spki(bytes).map(Key::public),
            _ => Self::point_of(bytes)
                .map(Key::public)
                .ok_or_else(|| data("invalid EC public key")),
        }
    }

    fn jwk(&self, call: &Call<'_>) -> Result<Key, Fault> {
        let coordinates = || data("invalid EC public key coordinates");
        let coordinate = |at: usize| -> Result<Vec<u8>, Fault> {
            member(call, at, || data("invalid EC public key coordinates"))?
                .filter(|bytes| bytes.len() == self.size)
                .ok_or_else(coordinates)
        };
        let (x, y) = (coordinate(1)?, coordinate(2)?);
        let encoded = [&[0x04][..], &x, &y].concat();
        let point = Self::point_of(&encoded).ok_or_else(coordinates)?;
        if call.arg(3).is_null() {
            return Ok(Key::public(point));
        }
        let invalid = || data("invalid EC private key");
        let d = member(call, 3, || data("invalid EC private key"))?
            .filter(|bytes| bytes.len() == self.size)
            .ok_or_else(invalid)?;
        if Self::pair(&d).is_none_or(|(_, derived)| derived != point) {
            return Err(invalid());
        }
        Ok(Key::private(d, point))
    }

    fn document<'a>(
        &self,
        secret: Option<&'a [u8]>,
        public: &'a [u8],
        _exponent: &[u8],
    ) -> Result<Document<'a>, Fault> {
        let bytes = match secret {
            Some(d) => Cow::Owned(
                EcPrivateKey {
                    private_key: d,
                    parameters: None,
                    public_key: Some(public),
                }
                .to_der()
                .map_err(document::refused)?,
            ),
            None => Cow::Borrowed(public),
        };
        Ok(Document {
            arcs: EC_PUBLIC_KEY,
            parameters: Parameters::Curve(self.arcs),
            bytes,
        })
    }

    fn members(
        &self,
        _call: &Call<'_>,
        secret: Option<&[u8]>,
        public: &[u8],
    ) -> Result<Members, Fault> {
        let x = public.get(1..=self.size).unwrap_or_default();
        let y = public.get(self.size + 1..).unwrap_or_default();
        let members = vec![(c"x", base64url(x)), (c"y", base64url(y))];
        Ok(with_private(members, c"d", secret))
    }

    fn generate(&self, call: &mut Call<'_>) -> Result<Key, Fault> {
        let entropy = Entropy::open(call)?;
        let secret = entropy.scalar::<C>().ok_or_else(super::unavailable)?;
        let point = Self::point(&secret);
        Ok(Key::private(secret.to_repr().to_vec(), point))
    }

    /// docs/spec/runtime/engine.yaml, Crypto, Entropy
    fn sign(&self, call: &mut Call<'_>, key: &[u8], data: &[u8]) -> Result<Vec<u8>, Fault> {
        let hash = Hash::decode(call, 4)?;
        let entropy = Entropy::open(call)?;
        let digest = hash.digest(data);
        let failure = || failed("OperationError", "ECDSA signing failed");
        let (secret, _) = Self::pair(key).ok_or_else(failure)?;
        loop {
            let nonce = entropy.scalar::<C>().ok_or_else(failure)?;
            if let Ok((signature, _)) = sign_prehashed::<C>(&secret, &nonce, &digest) {
                return Ok(signature.to_bytes().to_vec());
            }
        }
    }

    fn verify(
        &self,
        call: &Call<'_>,
        key: &[u8],
        data: &[u8],
        signature: &[u8],
    ) -> Result<bool, Fault> {
        let digest = Hash::decode(call, 4)?.digest(data);
        let (Ok(key), Ok(signature)) = (
            PublicKey::<C>::from_sec1_bytes(key),
            Signature::<C>::from_slice(signature),
        ) else {
            return Ok(false);
        };
        Ok(verify_prehashed::<C>(&key.to_projective(), &digest, &signature).is_ok())
    }

    fn derive(&self, secret: &[u8], public: &[u8]) -> Result<Vec<u8>, Fault> {
        Self::agreement(secret, public)
            .ok_or_else(|| failed("OperationError", "ECDH key derivation failed"))
    }
}

impl<C> Group for Named<C>
where
    C: CurveArithmetic + EcdsaCurve,
    FieldBytesSize<C>: ModulusSize,
    AffinePoint<C>: FromSec1Point<C> + ToSec1Point<C>,
{
    fn scalar(&self, seed: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
        seed.chunks_exact(self.size)
            .find_map(|chunk| Self::pair(chunk).map(|(_, point)| (chunk.to_vec(), point)))
    }

    fn shared(&self, secret: &[u8], element: &[u8]) -> Option<Vec<u8>> {
        match element.first() {
            Some(0x04) => Self::agreement(secret, element),
            _ => None,
        }
    }
}
