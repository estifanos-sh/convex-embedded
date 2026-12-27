//! docs/spec/runtime/engine.yaml, Crypto

use std::ffi::CStr;

use der::asn1::UintRef;
use der::{Decode, Encode};
use rsa::pkcs1::{DecodeRsaPrivateKey, EncodeRsaPrivateKey};
use rsa::traits::{PrivateKeyParts, PublicKeyParts};
use rsa::{BoxedUint, Oaep, Pkcs1v15Sign, PrivateKey, Pss, PublicKey};

use super::algorithm::{Hash, by_hash};
use super::document;
use super::key::Key;
use super::{Entropy, base64url, failed, member, optional, size};
use crate::native::{Call, Fault};
use crate::value::Held;

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) const RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];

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
        .map_err(|_| failed("DataError", "invalid RSA PrivateKey"))?;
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

pub(super) fn import(format: &str, document: &[u8]) -> Result<Key, Fault> {
    if format == "spki" {
        spki(document)
    } else {
        pkcs8(document)
    }
}

fn pkcs8(document: &[u8]) -> Result<Key, Fault> {
    let info = pkcs8::PrivateKeyInfoRef::from_der(document)
        .map_err(|_| failed("DataError", "invalid RSA PrivateKeyInfo"))?;
    if info.algorithm.oid.as_bytes() != RSA_ENCRYPTION {
        return Err(failed(
            "DataError",
            "PrivateKeyInfo algorithm is not rsaEncryption",
        ));
    }
    let key = private(info.private_key.as_bytes())
        .ok_or_else(|| failed("DataError", "invalid RSA PrivateKey"))?;
    answer(&key)
}

fn spki(document: &[u8]) -> Result<Key, Fault> {
    let info = spki::SubjectPublicKeyInfoRef::from_der(document)
        .map_err(|_| failed("DataError", "invalid RSA SubjectPublicKeyInfo"))?;
    if info.algorithm.oid.as_bytes() != RSA_ENCRYPTION {
        return Err(failed(
            "DataError",
            "SubjectPublicKeyInfo algorithm is not rsaEncryption",
        ));
    }
    let key = rsa::pkcs1::RsaPublicKey::<der::asn1::UintRef<'_>>::from_der(
        info.subject_public_key.raw_bytes(),
    )
    .map_err(|_| failed("DataError", "invalid RSA SubjectPublicKey"))?;
    Ok(shown(
        key.modulus.as_bytes(),
        key.public_exponent.as_bytes(),
    ))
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
pub(super) fn jwk(call: &Call<'_>) -> Result<Key, Fault> {
    if call.arg(3).is_null() {
        let n = member(call, 1)?.ok_or_else(parameters)?;
        let e = member(call, 2)?.ok_or_else(parameters)?;
        return Ok(shown(&n, &e));
    }
    let mut members = Vec::with_capacity(8);
    for at in 0..8 {
        let absent = at >= 3 && call.arg(at + 1).is_null();
        members.push(if absent {
            None
        } else {
            Some(member(call, at + 1)?.ok_or_else(parameters)?)
        });
    }
    let value = |at: usize| members.get(at).and_then(Option::as_deref).map(number);
    let (Some(modulus), Some(exponent), Some(private_exponent)) = (value(0), value(1), value(2))
    else {
        return Err(parameters());
    };
    let primes = match (value(3), value(4)) {
        (Some(first), Some(second)) => vec![first, second],
        _ => Vec::new(),
    };
    let checked = !primes.is_empty();
    let key = PrivateKey::from_components(modulus, exponent, private_exponent, primes)
        .map_err(|_| inconsistent())?;
    if checked {
        let agrees = |given: Option<BoxedUint>, actual: Option<&BoxedUint>| {
            given.zip(actual).is_some_and(|(given, actual)| {
                given.to_be_bytes_trimmed_vartime() == actual.to_be_bytes_trimmed_vartime()
            })
        };
        let coefficient = key.crt_coefficient();
        if !agrees(value(5), key.dp())
            || !agrees(value(6), key.dq())
            || !agrees(value(7), coefficient.as_ref())
        {
            return Err(inconsistent());
        }
    }
    answer(&key)
}

pub(super) fn members(der: &[u8]) -> Result<Vec<(&'static CStr, String)>, Fault> {
    let key = private(der).ok_or_else(|| failed("OperationError", "invalid RSA PrivateKey"))?;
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

pub(super) fn encoded(n: &[u8], e: &[u8]) -> Result<Vec<u8>, Fault> {
    rsa::pkcs1::RsaPublicKey {
        modulus: UintRef::new(trimmed(n)).map_err(document::refused)?,
        public_exponent: UintRef::new(trimmed(e)).map_err(document::refused)?,
    }
    .to_der()
    .map_err(document::refused)
}

pub(super) fn sign(
    call: &mut Call<'_>,
    pss: bool,
    der: &[u8],
    hash: Hash,
    data: &[u8],
) -> Result<Vec<u8>, Fault> {
    let salt = size(call, 4)?;
    let signing = || failed("OperationError", "RSA signing failed");
    let key = private(der).ok_or_else(signing)?;
    let hashed = hash.digest(data);
    let signature = if pss {
        let entropy = Entropy::open(call)?;
        let mut rng = entropy.rng();
        by_hash!(hash, D => key.sign_with_rng(&mut rng, Pss::<D>::new_with_salt(salt), &hashed))
    } else {
        by_hash!(hash, D => key.sign(Pkcs1v15Sign::new::<D>(), &hashed))
    };
    signature.map_err(|_| signing())
}

pub(super) fn verify(
    call: &Call<'_>,
    pss: bool,
    (n, e): (&[u8], &[u8]),
    hash: Hash,
    signature: &[u8],
    data: &[u8],
) -> Result<bool, Fault> {
    let salt = size(call, 4)?;
    let Some(key) = verifier(n, e) else {
        return Ok(false);
    };
    let hashed = hash.digest(data);
    let verified = if pss {
        by_hash!(hash, D => key.verify(Pss::<D>::new_with_salt(salt), &hashed, signature))
    } else {
        by_hash!(hash, D => key.verify(Pkcs1v15Sign::new::<D>(), &hashed, signature))
    };
    Ok(verified.is_ok())
}

pub(super) fn encrypt<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let (n, e) = (call.bytes(0)?, call.bytes(1)?);
    let hash = Hash::decode(call, 2)?;
    let label = optional(call, 3)?;
    let data = call.bytes(4)?;
    let entropy = Entropy::open(call)?;
    let encrypting = || failed("OperationError", "OAEP encryption failed");
    let key = verifier(n, e).ok_or_else(encrypting)?;
    let mut rng = entropy.rng();
    let sealed = by_hash!(hash, D => match label {
        Some(label) => key.encrypt(&mut rng, Oaep::<D>::new_with_label(label), data),
        None => key.encrypt(&mut rng, Oaep::<D>::new(), data),
    });
    Ok(call.ctx.buffer(&sealed.map_err(|_| encrypting())?)?)
}

pub(super) fn decrypt<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let der = call.bytes(0)?;
    let hash = Hash::decode(call, 1)?;
    let label = optional(call, 2)?;
    let data = call.bytes(3)?;
    let decrypting = || failed("OperationError", "OAEP decryption failed");
    let key = private(der).ok_or_else(decrypting)?;
    let opened = by_hash!(hash, D => match label {
        Some(label) => key.decrypt(Oaep::<D>::new_with_label(label), data),
        None => key.decrypt(Oaep::<D>::new(), data),
    });
    Ok(call.ctx.buffer(&opened.map_err(|_| decrypting())?)?)
}

pub(super) fn generate(call: &mut Call<'_>) -> Result<Key, Fault> {
    let bits = size(call, 1)?;
    let given = trimmed(call.bytes(2)?);
    let entropy = Entropy::open(call)?;
    let refused = || failed("OperationError", "failed to generate RSA key");
    // docs/spec/runtime/engine.yaml, Crypto
    let odd = given.last().is_some_and(|&last| last & 1 == 1);
    if !odd || given == [1] {
        return Err(refused());
    }
    let mut rng = entropy.rng();
    let key =
        PrivateKey::new_with_exp_unchecked(&mut rng, bits, number(given)).map_err(|_| refused())?;
    answer(&key)
}
