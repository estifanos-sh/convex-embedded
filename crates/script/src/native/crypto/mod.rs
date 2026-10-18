//! `crypto.subtle`'s arithmetic for the shim's `SubtleCrypto` (`globals/crypto/`): what Convex's
//! ops compute with aws-lc (`isolate/src/ops/subtle_crypto`), computed with the `RustCrypto` crates.
//! The shim reads every argument, checks every key and usage, and hands these natives plain
//! bytes, numbers and strings; a native fails only where Convex's computation fails, with its
//! `DOMException` and text.
//!
//! Cryptographic randomness (key generation, RSA-PSS salts, RSA-OAEP padding, ECDSA nonces) is
//! the system's, drawn only by an action's run: a query's or a mutation's is refused, as Convex
//! refuses its `crypto_rng`.

use std::ffi::CStr;

use crate::native::{Call, Entry, Fault, Native};
use crate::port::Kind;
use crate::sys::{self, JSValue};

mod curve;
mod der;
mod edwards;
mod rsa;
mod secret;

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"entropy", 0, entropy),
    entry(c"random", 1, random),
    entry(c"decode", 1, decode),
    entry(c"encode", 1, encode),
    entry(c"digest", 2, secret::digest),
    entry(c"hmac", 3, secret::hmac),
    entry(c"hmacVerify", 4, secret::hmac_verify),
    entry(c"cbc", 4, secret::cbc),
    entry(c"ctr", 4, secret::ctr),
    entry(c"gcm", 6, secret::gcm),
    entry(c"pbkdf2", 5, secret::pbkdf2),
    entry(c"hkdf", 5, secret::hkdf),
    entry(c"rsaPkcs8", 1, rsa::pkcs8),
    entry(c"rsaSpki", 1, rsa::spki),
    entry(c"rsaJwk", 4, rsa::jwk),
    entry(c"rsaPublic", 2, rsa::public),
    entry(c"rsaMembers", 1, rsa::members),
    entry(c"rsaExport", 4, rsa::export),
    entry(c"rsaSign", 5, rsa::sign),
    entry(c"rsaVerify", 7, rsa::verify),
    entry(c"rsaEncrypt", 5, rsa::encrypt),
    entry(c"rsaDecrypt", 4, rsa::decrypt),
    entry(c"rsaGenerate", 2, rsa::generate),
    entry(c"ecPkcs8", 2, curve::pkcs8),
    entry(c"ecSpki", 2, curve::spki),
    entry(c"ecPoint", 2, curve::point),
    entry(c"ecJwk", 4, curve::jwk),
    entry(c"ecExport", 4, curve::export),
    entry(c"ecMembers", 3, curve::members),
    entry(c"ecSign", 4, curve::sign),
    entry(c"ecVerify", 5, curve::verify),
    entry(c"ecDerive", 3, curve::derive),
    entry(c"ecGenerate", 1, curve::generate),
    entry(c"okpPkcs8", 2, edwards::pkcs8),
    entry(c"okpSpki", 2, edwards::spki),
    entry(c"okpPublic", 2, edwards::public),
    entry(c"okpExport", 3, edwards::export),
    entry(c"okpGenerate", 1, edwards::generate),
    entry(c"edSign", 2, edwards::sign),
    entry(c"edVerify", 3, edwards::verify),
    entry(c"xDerive", 2, edwards::derive),
];

const fn entry(name: &'static CStr, length: i32, native: Native) -> Entry {
    Entry {
        name,
        length,
        native,
    }
}

/// A hash Web Crypto names.
#[derive(Clone, Copy)]
enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    fn decode(call: &Call<'_>, at: usize) -> Result<Self, Fault> {
        match call.text(at)?.str() {
            "SHA-1" => Ok(Self::Sha1),
            "SHA-256" => Ok(Self::Sha256),
            "SHA-384" => Ok(Self::Sha384),
            "SHA-512" => Ok(Self::Sha512),
            _ => Err(Fault::kind("a hash the shim does not name")),
        }
    }
}

/// The text of the error Convex throws for cryptographic randomness outside an action
/// (`environment/udf/mod.rs` `not_allowed_in_udf`).
const RANDOMNESS: &str = "Can't use cryptographic randomness in queries and mutations. Please \
     consider using an action. See https://docs.convex.dev/functions/actions for more details.";

/// Refuses cryptographic randomness unless the run is an action's.
fn allowed(call: &mut Call<'_>) -> Result<(), Fault> {
    if call.state().segment.kind == Kind::Action {
        Ok(())
    } else {
        Err(refused())
    }
}

#[cold]
#[inline(never)]
fn refused() -> Fault {
    Fault::Error(RANDOMNESS.to_owned())
}

#[cold]
#[inline(never)]
fn failed(name: &'static str, message: &str) -> Fault {
    Fault::dom(name, message)
}

#[cold]
#[inline(never)]
fn unavailable() -> Fault {
    Fault::Error("the system's entropy is unavailable".to_owned())
}

/// The system's entropy, which only an action's run draws.
struct Entropy {
    system: getrandom04::SysRng,
}

impl Entropy {
    fn open(call: &mut Call<'_>) -> Result<Self, Fault> {
        allowed(call)?;
        let mut entropy = Self {
            system: getrandom04::SysRng,
        };
        entropy.fill(&mut [0u8; 1])?;
        Ok(entropy)
    }

    fn fill(&mut self, out: &mut [u8]) -> Result<(), Fault> {
        rand_core::TryRng::try_fill_bytes(&mut self.system, out).map_err(|_| unavailable())
    }

    /// The generator key generation and padding draw from: the system's, which
    /// [`Entropy::open`] found working.
    fn rng(&self) -> rand_core::UnwrapErr<getrandom04::SysRng> {
        rand_core::UnwrapErr(self.system)
    }
}

fn entropy(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    allowed(call)?;
    Ok(JSValue::UNDEFINED)
}

fn random(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let count = size(call, 0)?.min(1024);
    let mut entropy = Entropy::open(call)?;
    let mut out = vec![0u8; count];
    entropy.fill(&mut out)?;
    Ok(call.uint8(&out))
}

/// Base64url as Convex decodes a JWK member: `URL_SAFE_NO_PAD` forgiving trailing bits.
const JWK: base64_13::Config = base64_13::URL_SAFE_NO_PAD.decode_allow_trailing_bits(true);

fn decode(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let text = call.text(0)?;
    Ok(match base64_13::decode_config(text.str(), JWK) {
        Ok(bytes) => call.uint8(&bytes),
        Err(_) => JSValue::NULL,
    })
}

fn encode(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let bytes = call.bytes(0)?;
    Ok(call.string(&base64url(bytes)))
}

fn base64url(bytes: &[u8]) -> String {
    base64_13::encode_config(bytes, base64_13::URL_SAFE_NO_PAD)
}

/// The bytes of a JWK member's base64url text: `None` for `null` or text that does not decode.
fn member(call: &Call<'_>, at: usize) -> Result<Option<Vec<u8>>, Fault> {
    if call.arg(at).tag() == sys::JS_TAG_NULL {
        return Ok(None);
    }
    let text = call.text(at)?;
    Ok(base64_13::decode_config(text.str(), JWK).ok())
}

/// The bytes at `at`, or `None` for `null`.
fn optional<'a>(call: &Call<'a>, at: usize) -> Result<Option<&'a [u8]>, Fault> {
    if call.arg(at).tag() == sys::JS_TAG_NULL {
        Ok(None)
    } else {
        call.bytes(at).map(Some)
    }
}

/// A non-negative integer argument, saturated to `usize`.
fn size(call: &Call<'_>, at: usize) -> Result<usize, Fault> {
    let value = call.number(at)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a float to integer cast saturates, which a size wants"
    )]
    Ok(value as usize)
}

/// An object of `fields`, each a `Uint8Array` or `null`.
fn record(call: &Call<'_>, fields: &[(&CStr, Option<&[u8]>)]) -> JSValue {
    let object = call.object();
    for (name, bytes) in fields {
        let value = bytes.map_or(JSValue::NULL, |bytes| call.uint8(bytes));
        call.set(object, name, value);
    }
    object
}

/// An object of string `fields`.
fn texts(call: &Call<'_>, fields: &[(&CStr, String)]) -> JSValue {
    let object = call.object();
    for (name, text) in fields {
        let value = call.string(text);
        call.set(object, name, value);
    }
    object
}
