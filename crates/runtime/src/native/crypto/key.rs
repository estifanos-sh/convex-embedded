//! docs/spec/runtime/engine.yaml, Crypto

use std::borrow::Cow;
use std::ffi::CStr;

use super::algorithm::{Algorithm, unnamed};
use super::document::{self, Parameters};
use super::{Member, base64url, optional, record};
use crate::native::{Call, Fault};
use crate::value::Held;

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Key {
    pub(super) secret: Option<Vec<u8>>,
    pub(super) public: Vec<u8>,
    pub(super) exponent: Option<Vec<u8>>,
}

impl Key {
    pub(super) fn public(public: Vec<u8>) -> Self {
        Self {
            secret: None,
            public,
            exponent: None,
        }
    }

    pub(super) fn private(secret: Vec<u8>, public: Vec<u8>) -> Self {
        Self {
            secret: Some(secret),
            public,
            exponent: None,
        }
    }

    fn answer<'c>(&self, call: &Call<'c>) -> Result<Held<'c>, Fault> {
        let members = [
            (c"secret", Member::from(self.secret.as_deref())),
            (c"public", Member::Bytes(&self.public)),
            (c"exponent", Member::from(self.exponent.as_deref())),
        ];
        record(call, &mut members.into_iter())
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Document<'a> {
    pub(super) arcs: &'static [u8],
    pub(super) parameters: Parameters<'static>,
    pub(super) bytes: Cow<'a, [u8]>,
}

impl<'a> Document<'a> {
    /// docs/spec/runtime/engine.yaml, Crypto
    pub(super) fn bare(
        arcs: &'static [u8],
        secret: Option<&[u8]>,
        public: &'a [u8],
        wrap: fn(&[u8]) -> Result<Vec<u8>, Fault>,
    ) -> Result<Self, Fault> {
        let bytes = match secret {
            Some(secret) => Cow::Owned(wrap(secret)?),
            None => Cow::Borrowed(public),
        };
        Ok(Self {
            arcs,
            parameters: Parameters::None,
            bytes,
        })
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) type Members = Vec<(&'static CStr, String)>;

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Sealed {
    pub(super) shared: Vec<u8>,
    pub(super) ciphertext: Vec<u8>,
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) trait Scheme: Sync {
    fn import(&self, _format: &str, _bytes: &[u8]) -> Result<Key, Fault> {
        Err(unnamed())
    }

    fn jwk(&self, _call: &Call<'_>) -> Result<Key, Fault> {
        Err(unnamed())
    }

    fn public(&self, _secret: &[u8]) -> Result<Vec<u8>, Fault> {
        Err(unnamed())
    }

    fn document<'a>(
        &self,
        _secret: Option<&'a [u8]>,
        _public: &'a [u8],
        _exponent: &[u8],
    ) -> Result<Document<'a>, Fault> {
        Err(unnamed())
    }

    fn members(
        &self,
        _call: &Call<'_>,
        _secret: Option<&[u8]>,
        _public: &[u8],
    ) -> Result<Members, Fault> {
        Err(unnamed())
    }

    fn generate(&self, _call: &mut Call<'_>) -> Result<Key, Fault> {
        Err(unnamed())
    }

    fn sign(&self, _call: &mut Call<'_>, _key: &[u8], _data: &[u8]) -> Result<Vec<u8>, Fault> {
        Err(unnamed())
    }

    fn verify(
        &self,
        _call: &Call<'_>,
        _key: &[u8],
        _data: &[u8],
        _signature: &[u8],
    ) -> Result<bool, Fault> {
        Err(unnamed())
    }

    fn derive(&self, _secret: &[u8], _public: &[u8]) -> Result<Vec<u8>, Fault> {
        Err(unnamed())
    }

    fn encapsulate(&self, _call: &mut Call<'_>) -> Result<Sealed, Fault> {
        Err(unlattice())
    }

    fn decapsulate(&self, _call: &Call<'_>) -> Result<Vec<u8>, Fault> {
        Err(unlattice())
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Unkeyed;

impl Scheme for Unkeyed {}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unlattice() -> Fault {
    Fault::kind("a lattice algorithm the shim does not name")
}

pub(super) fn import<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let scheme = Algorithm::decode(call, 0)?.scheme();
    let format = call.text(1)?;
    let bytes = call.bytes(2)?;
    scheme.import(format.str(), bytes)?.answer(call)
}

pub(super) fn jwk<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    Algorithm::decode(call, 0)?.scheme().jwk(call)?.answer(call)
}

pub(super) fn public<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let scheme = Algorithm::decode(call, 0)?.scheme();
    let secret = call.bytes(1)?;
    Ok(call.ctx.uint8(&scheme.public(secret)?)?)
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn export<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let scheme = Algorithm::decode(call, 0)?.scheme();
    let pkcs8 = call.text(1)?.str() == "pkcs8";
    let secret = optional(call, 2)?.filter(|_| pkcs8);
    let public = call.bytes(3)?;
    let exponent = optional(call, 4)?.unwrap_or_default();
    let Document {
        arcs,
        parameters,
        bytes,
    } = scheme.document(secret, public, exponent)?;
    let document = if secret.is_some() {
        document::private(arcs, &parameters, &bytes)?
    } else {
        document::public(arcs, &parameters, &bytes)?
    };
    Ok(call.ctx.buffer(&document)?)
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn members<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let scheme = Algorithm::decode(call, 0)?.scheme();
    let secret = optional(call, 1)?;
    let public = call.bytes(2)?;
    let members = scheme.members(call, secret, public)?;
    record(
        call,
        &mut members
            .iter()
            .map(|(name, text)| (*name, Member::Text(text))),
    )
}

pub(super) fn generate<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let scheme = Algorithm::decode(call, 0)?.scheme();
    scheme.generate(call)?.answer(call)
}

pub(super) fn sign<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let scheme = Algorithm::decode(call, 0)?.scheme();
    let (key, data) = (call.bytes(1)?, call.bytes(2)?);
    let signature = scheme.sign(call, key, data)?;
    Ok(call.ctx.buffer(&signature)?)
}

pub(super) fn verify<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let scheme = Algorithm::decode(call, 0)?.scheme();
    let (key, data) = (call.bytes(1)?, call.bytes(2)?);
    let signature = call.bytes(5)?;
    let valid = scheme.verify(call, key, data, signature)?;
    Ok(call.ctx.boolean(valid))
}

pub(super) fn derive<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let scheme = Algorithm::decode(call, 0)?.scheme();
    let (secret, public) = (call.bytes(1)?, call.bytes(2)?);
    Ok(call.ctx.buffer(&scheme.derive(secret, public)?)?)
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn with_private(
    mut members: Members,
    name: &'static CStr,
    secret: Option<&[u8]>,
) -> Members {
    members.extend(secret.map(|secret| (name, base64url(secret))));
    members
}
