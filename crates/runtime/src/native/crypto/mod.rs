//! docs/spec/runtime/engine.yaml, Crypto, Entropy

use std::ffi::CStr;

use crate::native::{Call, Entry, Fault, entry};
use crate::port::Kind;
use crate::value::Held;

mod algorithm;
mod curve;
mod document;
mod edwards;
mod key;
mod lattice;
mod rsa;
mod secret;

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"entropy", 0, entropy),
    entry(c"random", 1, random),
    entry(c"decode", 1, decode),
    entry(c"encode", 1, encode),
    entry(c"algorithm", 1, algorithm::named),
    entry(c"digest", 2, secret::digest),
    entry(c"cbc", 4, secret::cbc),
    entry(c"ctr", 4, secret::ctr),
    entry(c"gcm", 6, secret::gcm),
    entry(c"pbkdf2", 5, secret::pbkdf2),
    entry(c"hkdf", 5, secret::hkdf),
    entry(c"rsaEncrypt", 5, rsa::encrypt),
    entry(c"rsaDecrypt", 4, rsa::decrypt),
    entry(c"importKey", 3, key::import),
    entry(c"importJwk", 9, key::jwk),
    entry(c"publicKey", 2, key::public),
    entry(c"exportKey", 5, key::export),
    entry(c"members", 4, key::members),
    entry(c"generate", 3, key::generate),
    entry(c"sign", 5, key::sign),
    entry(c"verify", 7, key::verify),
    entry(c"derive", 3, key::derive),
    entry(c"encapsulate", 2, lattice::encapsulate),
    entry(c"decapsulate", 3, lattice::decapsulate),
];

/// docs/spec/runtime/engine.yaml, Entropy
const RANDOMNESS: &str = "Can't use cryptographic randomness in queries and mutations. Please \
     consider using an action. See https://docs.convex.dev/functions/actions for more details.";

/// docs/spec/runtime/engine.yaml, Entropy
fn allowed(call: &mut Call<'_>) -> Result<(), Fault> {
    if call.state().kind() == Kind::Action {
        Ok(())
    } else {
        Err(refused())
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused() -> Fault {
    Fault::Error(RANDOMNESS.to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(name: &'static str, message: &str) -> Fault {
    Fault::dom(name, message)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn data(message: &str) -> Fault {
    failed("DataError", message)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn operation(message: &str) -> Fault {
    failed("OperationError", message)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unavailable() -> Fault {
    Fault::Error("the system's entropy is unavailable".to_owned())
}

/// docs/spec/runtime/engine.yaml, Entropy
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

    /// docs/spec/runtime/engine.yaml, Entropy
    fn rng(&self) -> rand_core::UnwrapErr<getrandom04::SysRng> {
        rand_core::UnwrapErr(self.system)
    }
}

fn entropy<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    allowed(call)?;
    Ok(call.ctx.undefined())
}

fn random<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let count = size(call, 0)?.min(1024);
    let mut entropy = Entropy::open(call)?;
    let mut out = vec![0u8; count];
    entropy.fill(&mut out)?;
    Ok(call.ctx.uint8(&out)?)
}

/// docs/spec/runtime/engine.yaml, Crypto
const JWK: base64_13::Config = base64_13::URL_SAFE_NO_PAD.decode_allow_trailing_bits(true);

fn decode<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let text = call.text(0)?;
    Ok(match base64_13::decode_config(text.str(), JWK) {
        Ok(bytes) => call.ctx.uint8(&bytes)?,
        Err(_) => call.ctx.null(),
    })
}

fn encode<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let bytes = call.bytes(0)?;
    Ok(call.ctx.string(&base64url(bytes))?)
}

fn base64url(bytes: &[u8]) -> String {
    base64_13::encode_config(bytes, base64_13::URL_SAFE_NO_PAD)
}

/// docs/spec/runtime/engine.yaml, Crypto
fn member(call: &Call<'_>, at: usize, refusal: fn() -> Fault) -> Result<Option<Vec<u8>>, Fault> {
    if call.arg(at).is_null() {
        return Ok(None);
    }
    let text = call.text(at)?;
    base64_13::decode_config(text.str(), JWK)
        .map(Some)
        .map_err(|_| refusal())
}

/// docs/spec/runtime/engine.yaml, Crypto
fn optional<'c>(call: &Call<'c>, at: usize) -> Result<Option<&'c [u8]>, Fault> {
    if call.arg(at).is_null() {
        Ok(None)
    } else {
        call.bytes(at).map(Some)
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
fn size(call: &Call<'_>, at: usize) -> Result<usize, Fault> {
    let value = call.number(at)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a float to integer cast saturates, which a size wants"
    )]
    Ok(value as usize)
}

/// docs/spec/runtime/engine.yaml, Crypto
enum Member<'a> {
    Bytes(&'a [u8]),
    Text(&'a str),
    Null,
}

impl<'a> From<Option<&'a [u8]>> for Member<'a> {
    fn from(bytes: Option<&'a [u8]>) -> Self {
        bytes.map_or(Self::Null, Self::Bytes)
    }
}

fn record<'c>(
    call: &Call<'c>,
    members: &mut dyn Iterator<Item = (&CStr, Member<'_>)>,
) -> Result<Held<'c>, Fault> {
    let object = call.ctx.object()?;
    for (name, member) in members {
        let value = match member {
            Member::Bytes(bytes) => call.ctx.uint8(bytes)?,
            Member::Text(text) => call.ctx.string(text)?,
            Member::Null => call.ctx.null(),
        };
        object.set(name, value);
    }
    Ok(object)
}
