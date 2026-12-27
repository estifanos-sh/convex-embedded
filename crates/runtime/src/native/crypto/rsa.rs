//! docs/spec/runtime/engine.yaml, Crypto

use std::borrow::Cow;

use der::asn1::UintRef;
use der::{Decode, Encode};
use rsa::pkcs1::{DecodeRsaPrivateKey, EncodeRsaPrivateKey};
use rsa::traits::{PrivateKeyParts, PublicKeyParts};
use rsa::{BoxedUint, Oaep, Pkcs1v15Sign, PrivateKey, Pss as PssPadding, PublicKey};

use super::algorithm::{Hash, by_hash};
use super::document::{self, Parameters};
use super::key::{Document, Key, Members, Scheme};
use super::{Entropy, base64url, data, failed, member, operation, optional, size};
use crate::native::{Call, Fault};
use crate::value::Held;

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) const RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];

/// docs/spec/runtime/engine.yaml, Crypto
trait Signer: Sync {
    fn sign(
        &self,
        call: &mut Call<'_>,
        key: &PrivateKey,
        hash: Hash,
        hashed: &[u8],
        salt: usize,
    ) -> Result<Vec<u8>, Fault>;

    fn verify(
        &self,
        key: &PublicKey,
        hash: Hash,
        hashed: &[u8],
        signature: &[u8],
        salt: usize,
    ) -> bool;
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Rsa(&'static dyn Signer);

/// docs/spec/runtime/engine.yaml, Crypto
struct Pkcs1;

/// docs/spec/runtime/engine.yaml, Crypto
struct Pss;

pub(super) const PKCS1: Rsa = Rsa(&Pkcs1);

pub(super) const PSS: Rsa = Rsa(&Pss);

/// docs/spec/runtime/engine.yaml, Crypto
struct Components {
    modulus: BoxedUint,
    exponent: BoxedUint,
    private_exponent: BoxedUint,
    crt: Option<[BoxedUint; 5]>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn parameters() -> Fault {
    failed("DataError", "invalid RSA parameters")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn inconsistent() -> Fault {
    failed("DataError", "inconsistent RSA private key")
}

/// docs/spec/runtime/engine.yaml, Crypto
fn trimmed(bytes: &[u8]) -> &[u8] {
    let skip = bytes.iter().take_while(|&&byte| byte == 0).count();
    &bytes[skip..]
}

fn number(bytes: &[u8]) -> BoxedUint {
    BoxedUint::from_be_slice_vartime(bytes)
}

fn private(der: &[u8]) -> Option<PrivateKey> {
    PrivateKey::from_pkcs1_der(der).ok()
}

fn verifier(n: &[u8], e: &[u8]) -> Option<PublicKey> {
    PublicKey::new_with_size_limits(number(n), number(e), PublicKey::MIN_SIZE..=16384).ok()
}

/// docs/spec/runtime/engine.yaml, Crypto
fn answer(key: &PrivateKey) -> Result<Key, Fault> {
    let der = key
        .to_pkcs1_der()
        .map_err(|_| data("invalid RSA PrivateKey"))?;
    Ok(Key {
        secret: Some(der.as_bytes().to_vec()),
        public: key.n().to_be_bytes_trimmed_vartime().into_vec(),
        exponent: Some(key.e().to_be_bytes_trimmed_vartime().into_vec()),
    })
}

fn shown(n: &[u8], e: &[u8]) -> Key {
    Key {
        secret: None,
        public: trimmed(n).to_vec(),
        exponent: Some(trimmed(e).to_vec()),
    }
}

fn pkcs8(document: &[u8]) -> Result<Key, Fault> {
    let info = pkcs8::PrivateKeyInfoRef::from_der(document)
        .map_err(|_| data("invalid RSA PrivateKeyInfo"))?;
    let wrong = "PrivateKeyInfo algorithm is not rsaEncryption";
    document::identified(&info.algorithm, RSA_ENCRYPTION, data, wrong)?;
    let key = private(info.private_key.as_bytes()).ok_or_else(|| data("invalid RSA PrivateKey"))?;
    answer(&key)
}

fn spki(document: &[u8]) -> Result<Key, Fault> {
    let info = spki::SubjectPublicKeyInfoRef::from_der(document)
        .map_err(|_| data("invalid RSA SubjectPublicKeyInfo"))?;
    let wrong = "SubjectPublicKeyInfo algorithm is not rsaEncryption";
    document::identified(&info.algorithm, RSA_ENCRYPTION, data, wrong)?;
    let key =
        rsa::pkcs1::RsaPublicKey::<UintRef<'_>>::from_der(info.subject_public_key.raw_bytes())
            .map_err(|_| data("invalid RSA SubjectPublicKey"))?;
    Ok(shown(
        key.modulus.as_bytes(),
        key.public_exponent.as_bytes(),
    ))
}

impl Components {
    /// docs/spec/runtime/engine.yaml, Crypto
    fn decode(call: &Call<'_>) -> Result<Self, Fault> {
        let required = |at: usize| -> Result<BoxedUint, Fault> {
            member(call, at, parameters)?
                .map(|bytes| number(&bytes))
                .ok_or_else(parameters)
        };
        let (modulus, exponent, private_exponent) = (required(1)?, required(2)?, required(3)?);
        let mut crt = Vec::with_capacity(5);
        for at in 4..9 {
            crt.extend(member(call, at, parameters)?.map(|bytes| number(&bytes)));
        }
        Ok(Self {
            modulus,
            exponent,
            private_exponent,
            crt: <[BoxedUint; 5]>::try_from(crt).ok(),
        })
    }

    /// docs/spec/runtime/engine.yaml, Crypto
    fn key(self) -> Result<PrivateKey, Fault> {
        let (primes, exponents) = match self.crt {
            Some([p, q, dp, dq, qi]) => (vec![p, q], Some([dp, dq, qi])),
            None => (Vec::new(), None),
        };
        let key =
            PrivateKey::from_components(self.modulus, self.exponent, self.private_exponent, primes)
                .map_err(|_| inconsistent())?;
        let agrees = |given: &BoxedUint, actual: Option<&BoxedUint>| {
            actual.is_some_and(|actual| {
                given.to_be_bytes_trimmed_vartime() == actual.to_be_bytes_trimmed_vartime()
            })
        };
        if let Some([dp, dq, qi]) = exponents
            && !(agrees(&dp, key.dp())
                && agrees(&dq, key.dq())
                && agrees(&qi, key.crt_coefficient().as_ref()))
        {
            return Err(inconsistent());
        }
        Ok(key)
    }
}

impl Scheme for Rsa {
    fn import(&self, format: &str, bytes: &[u8]) -> Result<Key, Fault> {
        if format == "spki" {
            spki(bytes)
        } else {
            pkcs8(bytes)
        }
    }

    fn jwk(&self, call: &Call<'_>) -> Result<Key, Fault> {
        if call.arg(3).is_null() {
            let n = member(call, 1, parameters)?.ok_or_else(parameters)?;
            let e = member(call, 2, parameters)?.ok_or_else(parameters)?;
            return Ok(shown(&n, &e));
        }
        answer(&Components::decode(call)?.key()?)
    }

    fn document<'a>(
        &self,
        secret: Option<&'a [u8]>,
        public: &'a [u8],
        exponent: &[u8],
    ) -> Result<Document<'a>, Fault> {
        let bytes = match secret {
            Some(der) => Cow::Borrowed(der),
            None => Cow::Owned(
                rsa::pkcs1::RsaPublicKey {
                    modulus: UintRef::new(trimmed(public)).map_err(document::refused)?,
                    public_exponent: UintRef::new(trimmed(exponent)).map_err(document::refused)?,
                }
                .to_der()
                .map_err(document::refused)?,
            ),
        };
        Ok(Document {
            arcs: RSA_ENCRYPTION,
            parameters: Parameters::Null,
            bytes,
        })
    }

    fn members(
        &self,
        call: &Call<'_>,
        secret: Option<&[u8]>,
        public: &[u8],
    ) -> Result<Members, Fault> {
        let Some(der) = secret else {
            return Ok(vec![
                (c"n", base64url(public)),
                (c"e", base64url(optional(call, 3)?.unwrap_or_default())),
            ]);
        };
        let key = private(der).ok_or_else(|| operation("invalid RSA PrivateKey"))?;
        let text = |value: &BoxedUint| base64url(&value.to_be_bytes_trimmed_vartime());
        let primes = key.primes();
        let mut fields = vec![
            (c"n", text(key.n())),
            (c"e", text(key.e())),
            (c"d", text(key.d())),
        ];
        if let (Some(p), Some(q), Some(dp), Some(dq), Some(qi)) = (
            primes.first(),
            primes.get(1),
            key.dp(),
            key.dq(),
            key.crt_coefficient(),
        ) {
            fields.extend([
                (c"p", text(p)),
                (c"q", text(q)),
                (c"dp", text(dp)),
                (c"dq", text(dq)),
                (c"qi", text(&qi)),
            ]);
        }
        Ok(fields)
    }

    /// docs/spec/runtime/engine.yaml, Crypto
    fn generate(&self, call: &mut Call<'_>) -> Result<Key, Fault> {
        let bits = size(call, 1)?;
        let given = trimmed(call.bytes(2)?);
        let entropy = Entropy::open(call)?;
        let refused = || operation("failed to generate RSA key");
        let odd = given.last().is_some_and(|&last| last & 1 == 1);
        if !odd || given == [1] {
            return Err(refused());
        }
        let mut rng = entropy.rng();
        let key = PrivateKey::new_with_exp_unchecked(&mut rng, bits, number(given))
            .map_err(|_| refused())?;
        answer(&key)
    }

    fn sign(&self, call: &mut Call<'_>, key: &[u8], data: &[u8]) -> Result<Vec<u8>, Fault> {
        let hash = Hash::decode(call, 3)?;
        let salt = size(call, 4)?;
        let key = private(key).ok_or_else(signing)?;
        self.0.sign(call, &key, hash, &hash.digest(data), salt)
    }

    fn verify(
        &self,
        call: &Call<'_>,
        key: &[u8],
        data: &[u8],
        signature: &[u8],
    ) -> Result<bool, Fault> {
        let exponent = call.bytes(6)?;
        let hash = Hash::decode(call, 3)?;
        let salt = size(call, 4)?;
        let Some(key) = verifier(key, exponent) else {
            return Ok(false);
        };
        Ok(self
            .0
            .verify(&key, hash, &hash.digest(data), signature, salt))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn signing() -> Fault {
    operation("RSA signing failed")
}

impl Signer for Pkcs1 {
    fn sign(
        &self,
        _call: &mut Call<'_>,
        key: &PrivateKey,
        hash: Hash,
        hashed: &[u8],
        _salt: usize,
    ) -> Result<Vec<u8>, Fault> {
        by_hash!(hash, D => key.sign(Pkcs1v15Sign::new::<D>(), hashed)).map_err(|_| signing())
    }

    fn verify(
        &self,
        key: &PublicKey,
        hash: Hash,
        hashed: &[u8],
        signature: &[u8],
        _salt: usize,
    ) -> bool {
        by_hash!(hash, D => key.verify(Pkcs1v15Sign::new::<D>(), hashed, signature)).is_ok()
    }
}

impl Signer for Pss {
    fn sign(
        &self,
        call: &mut Call<'_>,
        key: &PrivateKey,
        hash: Hash,
        hashed: &[u8],
        salt: usize,
    ) -> Result<Vec<u8>, Fault> {
        let entropy = Entropy::open(call)?;
        let mut rng = entropy.rng();
        by_hash!(hash, D => key.sign_with_rng(&mut rng, PssPadding::<D>::new_with_salt(salt), hashed))
            .map_err(|_| signing())
    }

    fn verify(
        &self,
        key: &PublicKey,
        hash: Hash,
        hashed: &[u8],
        signature: &[u8],
        salt: usize,
    ) -> bool {
        by_hash!(hash, D => key.verify(PssPadding::<D>::new_with_salt(salt), hashed, signature))
            .is_ok()
    }
}

pub(super) fn encrypt<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let (n, e) = (call.bytes(0)?, call.bytes(1)?);
    let hash = Hash::decode(call, 2)?;
    let label = optional(call, 3)?.unwrap_or_default();
    let data = call.bytes(4)?;
    let entropy = Entropy::open(call)?;
    let encrypting = || operation("OAEP encryption failed");
    let key = verifier(n, e).ok_or_else(encrypting)?;
    let mut rng = entropy.rng();
    let sealed = by_hash!(hash, D => key.encrypt(&mut rng, Oaep::<D>::new_with_label(label), data));
    Ok(call.ctx.buffer(&sealed.map_err(|_| encrypting())?)?)
}

pub(super) fn decrypt<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let der = call.bytes(0)?;
    let hash = Hash::decode(call, 1)?;
    let label = optional(call, 2)?.unwrap_or_default();
    let data = call.bytes(3)?;
    let decrypting = || operation("OAEP decryption failed");
    let key = private(der).ok_or_else(decrypting)?;
    let opened = by_hash!(hash, D => key.decrypt(Oaep::<D>::new_with_label(label), data));
    Ok(call.ctx.buffer(&opened.map_err(|_| decrypting())?)?)
}
