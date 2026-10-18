//! RSASSA-PKCS1-v1_5, RSA-PSS and RSA-OAEP. A private key crosses to the shim as its PKCS #1
//! `RSAPrivateKey`, a public one as its modulus and exponent, which Convex (OpenSSL) takes
//! without checking either.

use der::Decode;
use rsa::pkcs1::{DecodeRsaPrivateKey, EncodeRsaPrivateKey};
use rsa::traits::{PrivateKeyParts, PublicKeyParts};
use rsa::{BoxedUint, Oaep, Pkcs1v15Sign, Pss, RsaPrivateKey, RsaPublicKey};
use sha1::Sha1;
use sha2::{Sha256, Sha384, Sha512};

use super::der::{bits, octets, oid, sequence, tlv, VERSION};
use super::{base64url, failed, member, optional, record, size, texts, Entropy, Hash};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// `rsaEncryption` (1.2.840.113549.1.1.1)'s arcs.
const RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
/// `AlgorithmIdentifier { rsaEncryption, NULL }`.
fn algorithm() -> Vec<u8> {
    sequence(&[&oid(RSA_ENCRYPTION), &[0x05, 0x00]])
}

/// Runs `$body` with `$digest` the digest type of `$hash`.
macro_rules! by_hash {
    ($hash:expr, $digest:ident => $body:expr) => {
        match $hash {
            Hash::Sha1 => {
                type $digest = Sha1;
                $body
            }
            Hash::Sha256 => {
                type $digest = Sha256;
                $body
            }
            Hash::Sha384 => {
                type $digest = Sha384;
                $body
            }
            Hash::Sha512 => {
                type $digest = Sha512;
                $body
            }
        }
    };
}

/// An unsigned big-endian integer without its leading zeros, as OpenSSL's `BigNum::to_vec`.
fn trimmed(bytes: &[u8]) -> &[u8] {
    let skip = bytes.iter().take_while(|&&byte| byte == 0).count();
    &bytes[skip..]
}

fn number(bytes: &[u8]) -> BoxedUint {
    BoxedUint::from_be_slice_vartime(bytes)
}

fn private(der: &[u8]) -> Option<RsaPrivateKey> {
    RsaPrivateKey::from_pkcs1_der(der).ok()
}

fn verifier(n: &[u8], e: &[u8]) -> Option<RsaPublicKey> {
    RsaPublicKey::new_with_max_size(number(n), number(e), 16384).ok()
}

/// A private key's answer: its PKCS #1 document, modulus and exponent.
fn answer(call: &Call<'_>, key: &RsaPrivateKey) -> Result<JSValue, Fault> {
    let der = key
        .to_pkcs1_der()
        .map_err(|_| failed("DataError", "invalid RSA PrivateKey"))?;
    let n = key.n().to_be_bytes_trimmed_vartime();
    let e = key.e().to_be_bytes_trimmed_vartime();
    Ok(record(
        call,
        &[
            (c"der", Some(der.as_bytes())),
            (c"n", Some(&n)),
            (c"e", Some(&e)),
        ],
    ))
}

pub(super) fn pkcs8(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let document = call.bytes(0)?;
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
    answer(call, &key)
}

pub(super) fn spki(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let document = call.bytes(0)?;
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
    let (n, e) = (key.modulus.as_bytes(), key.public_exponent.as_bytes());
    Ok(record(
        call,
        &[
            (c"der", Some(&[])),
            (c"n", Some(trimmed(n))),
            (c"e", Some(trimmed(e))),
        ],
    ))
}

#[cold]
#[inline(never)]
fn parameters() -> Fault {
    failed("DataError", "invalid RSA parameters")
}

#[cold]
#[inline(never)]
fn inconsistent() -> Fault {
    failed("DataError", "inconsistent RSA private key")
}

/// A private key from a JWK's `n`, `e`, `d` and, unless they are all `null`, `p`, `q`, `dp`,
/// `dq` and `qi`, which must agree with the rest.
pub(super) fn jwk(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let mut members = Vec::with_capacity(8);
    for at in 0..8 {
        let absent = at >= 3 && call.arg(at).tag() == crate::sys::JS_TAG_NULL;
        members.push(if absent {
            None
        } else {
            Some(member(call, at)?.ok_or_else(parameters)?)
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
    let key = RsaPrivateKey::from_components(modulus, exponent, private_exponent, primes)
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
    answer(call, &key)
}

/// A public key from a JWK's `n` and `e`, taken as they are.
pub(super) fn public(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let n = member(call, 0)?.ok_or_else(parameters)?;
    let e = member(call, 1)?.ok_or_else(parameters)?;
    Ok(record(
        call,
        &[
            (c"der", Some(&[])),
            (c"n", Some(trimmed(&n))),
            (c"e", Some(trimmed(&e))),
        ],
    ))
}

pub(super) fn members(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let key = private(call.bytes(0)?)
        .ok_or_else(|| failed("OperationError", "invalid RSA PrivateKey"))?;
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
    Ok(texts(call, &fields))
}

/// An INTEGER of an unsigned big-endian value.
fn integer(bytes: &[u8]) -> Vec<u8> {
    let bytes = trimmed(bytes);
    if bytes.first().is_none_or(|&first| first & 0x80 != 0) {
        tlv(0x02, &[&[0u8][..], bytes].concat())
    } else {
        tlv(0x02, bytes)
    }
}

pub(super) fn export(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let format = call.text(0)?;
    let (der, n, e) = (call.bytes(1)?, call.bytes(2)?, call.bytes(3)?);
    let document = if format.str() == "pkcs8" {
        sequence(&[VERSION, &algorithm(), &octets(der)])
    } else {
        sequence(&[&algorithm(), &bits(&sequence(&[&integer(n), &integer(e)]))])
    };
    Ok(call.buffer(&document))
}

pub(super) fn sign(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let der = call.bytes(0)?;
    let pss = call.boolean(1);
    let hash = Hash::decode(call, 2)?;
    let salt = size(call, 3)?;
    let data = call.bytes(4)?;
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
    Ok(call.buffer(&signature.map_err(|_| signing())?))
}

pub(super) fn verify(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let (n, e) = (call.bytes(0)?, call.bytes(1)?);
    let pss = call.boolean(2);
    let hash = Hash::decode(call, 3)?;
    let salt = size(call, 4)?;
    let (signature, data) = (call.bytes(5)?, call.bytes(6)?);
    let Some(key) = verifier(n, e) else {
        return Ok(Call::boolean_value(false));
    };
    let hashed = hash.digest(data);
    let verified = if pss {
        by_hash!(hash, D => key.verify(Pss::<D>::new_with_salt(salt), &hashed, signature))
    } else {
        by_hash!(hash, D => key.verify(Pkcs1v15Sign::new::<D>(), &hashed, signature))
    };
    Ok(Call::boolean_value(verified.is_ok()))
}

pub(super) fn encrypt(call: &mut Call<'_>) -> Result<JSValue, Fault> {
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
    Ok(call.buffer(&sealed.map_err(|_| encrypting())?))
}

pub(super) fn decrypt(call: &mut Call<'_>) -> Result<JSValue, Fault> {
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
    Ok(call.buffer(&opened.map_err(|_| decrypting())?))
}

pub(super) fn generate(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let bits = size(call, 0)?;
    let given = trimmed(call.bytes(1)?);
    let entropy = Entropy::open(call)?;
    let refused = || failed("OperationError", "failed to generate RSA key");
    // No prime is coprime with an even exponent's `p - 1`: OpenSSL refuses one, where the search
    // for primes would never end.
    let odd = given.last().is_some_and(|&last| last & 1 == 1);
    if !odd || given == [1] {
        return Err(refused());
    }
    let mut rng = entropy.rng();
    let key = RsaPrivateKey::new_with_exp_unchecked(&mut rng, bits, number(given))
        .map_err(|_| refused())?;
    answer(call, &key)
}
