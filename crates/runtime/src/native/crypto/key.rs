//! docs/spec/runtime/engine.yaml, Crypto

use std::borrow::Cow;
use std::ffi::CStr;

use super::algorithm::{Algorithm, Hash, unnamed};
use super::curve::{self, EC_PUBLIC_KEY};
use super::document::{self, Parameters};
use super::edwards::{self, Curve};
use super::lattice;
use super::rsa::{self, RSA_ENCRYPTION};
use super::{base64url, optional, record, texts};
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
        record(
            call,
            &[
                (c"secret", self.secret.as_deref()),
                (c"public", Some(&self.public)),
                (c"exponent", self.exponent.as_deref()),
            ],
        )
    }
}

pub(super) fn import<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let algorithm = Algorithm::decode(call, 0)?;
    let format = call.text(1)?;
    let bytes = call.bytes(2)?;
    let key = match algorithm {
        Algorithm::Rsa { .. } => rsa::import(format.str(), bytes),
        Algorithm::Curve(named) => curve::import(named, format.str(), bytes),
        Algorithm::Okp(curve) => edwards::import(curve, format.str(), bytes),
        Algorithm::Lattice(lattice) => lattice.import(format.str(), bytes),
        _ => Err(unnamed()),
    }?;
    key.answer(call)
}

pub(super) fn jwk<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let key = match Algorithm::decode(call, 0)? {
        Algorithm::Rsa { .. } => rsa::jwk(call),
        Algorithm::Curve(named) => curve::jwk(call, named),
        _ => Err(unnamed()),
    }?;
    key.answer(call)
}

pub(super) fn public<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let algorithm = Algorithm::decode(call, 0)?;
    let secret = call.bytes(1)?;
    let public = match algorithm {
        Algorithm::Okp(curve) => {
            let secret =
                edwards::exact(secret).ok_or_else(|| Fault::kind("a secret of 32 bytes"))?;
            curve.public(secret).to_vec()
        }
        Algorithm::Lattice(lattice) => lattice.public(secret)?,
        _ => return Err(unnamed()),
    };
    Ok(call.ctx.uint8(&public)?)
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn export<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let algorithm = Algorithm::decode(call, 0)?;
    let pkcs8 = call.text(1)?.str() == "pkcs8";
    let secret = optional(call, 2)?.filter(|_| pkcs8);
    let public = call.bytes(3)?;
    let exponent = optional(call, 4)?.unwrap_or_default();
    let (arcs, parameters, bytes): (&[u8], Parameters<'_>, Cow<'_, [u8]>) = match algorithm {
        Algorithm::Rsa { .. } => {
            let bytes = match secret {
                Some(der) => Cow::Borrowed(der),
                None => Cow::Owned(rsa::encoded(public, exponent)?),
            };
            (RSA_ENCRYPTION, Parameters::Null, bytes)
        }
        Algorithm::Curve(named) => {
            let bytes = match secret {
                Some(d) => Cow::Owned(curve::encoded(d, public)?),
                None => Cow::Borrowed(public),
            };
            (EC_PUBLIC_KEY, Parameters::Curve(named.arcs()), bytes)
        }
        Algorithm::Okp(curve) => {
            let bytes = match secret {
                Some(secret) => Cow::Owned(document::octets(secret)?),
                None => Cow::Borrowed(public),
            };
            (curve.arcs(), Parameters::None, bytes)
        }
        Algorithm::Lattice(lattice) => {
            let arcs = lattice.arcs()?;
            let bytes = match secret {
                Some(seed) => Cow::Owned(lattice::encoded(seed)?),
                None => Cow::Borrowed(public),
            };
            (arcs, Parameters::None, bytes)
        }
        _ => return Err(unnamed()),
    };
    let document = if secret.is_some() {
        document::private(arcs, &parameters, &bytes)?
    } else {
        document::public(arcs, &parameters, &bytes)?
    };
    Ok(call.ctx.buffer(&document)?)
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn members<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let algorithm = Algorithm::decode(call, 0)?;
    let secret = optional(call, 1)?;
    let public = call.bytes(2)?;
    let (mut fields, private): (Vec<(&CStr, String)>, &CStr) = match algorithm {
        Algorithm::Rsa { .. } => match secret {
            Some(der) => return texts(call, &rsa::members(der)?),
            None => (
                vec![
                    (c"n", base64url(public)),
                    (c"e", base64url(optional(call, 3)?.unwrap_or_default())),
                ],
                c"d",
            ),
        },
        Algorithm::Curve(named) => (curve::coordinates(named, public), c"d"),
        Algorithm::Okp(_) => (vec![(c"x", base64url(public))], c"d"),
        Algorithm::Lattice(_) => (vec![(c"pub", base64url(public))], c"priv"),
        _ => return Err(unnamed()),
    };
    fields.extend(secret.map(|secret| (private, base64url(secret))));
    texts(call, &fields)
}

pub(super) fn generate<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let key = match Algorithm::decode(call, 0)? {
        Algorithm::Rsa { .. } => rsa::generate(call),
        Algorithm::Curve(named) => curve::generate(call, named),
        Algorithm::Okp(curve) => edwards::generate(call, curve),
        Algorithm::Lattice(lattice) => lattice.generate(call),
        _ => Err(unnamed()),
    }?;
    key.answer(call)
}

pub(super) fn sign<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let algorithm = Algorithm::decode(call, 0)?;
    let (key, data) = (call.bytes(1)?, call.bytes(2)?);
    let signature = match algorithm {
        Algorithm::Rsa { pss } => {
            let hash = Hash::decode(call, 3)?;
            rsa::sign(call, pss, key, hash, data)
        }
        Algorithm::Curve(named) => {
            let hash = Hash::decode(call, 4)?;
            curve::sign(call, named, hash, key, data)
        }
        Algorithm::Hmac => Ok(Hash::decode(call, 3)?.sign(key, data)),
        Algorithm::Okp(Curve::Ed25519) => edwards::sign(key, data),
        Algorithm::Lattice(lattice) => lattice::sign(call, lattice::dsa(lattice)?, key, data),
        _ => Err(unnamed()),
    }?;
    Ok(call.ctx.buffer(&signature)?)
}

pub(super) fn verify<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let algorithm = Algorithm::decode(call, 0)?;
    let (key, data) = (call.bytes(1)?, call.bytes(2)?);
    let signature = call.bytes(5)?;
    let valid = match algorithm {
        Algorithm::Rsa { pss } => {
            let exponent = call.bytes(6)?;
            rsa::verify(
                call,
                pss,
                (key, exponent),
                Hash::decode(call, 3)?,
                signature,
                data,
            )?
        }
        Algorithm::Curve(named) => {
            curve::verify(named, Hash::decode(call, 4)?, key, signature, data)
        }
        Algorithm::Hmac => Hash::decode(call, 3)?.verify(key, data, signature),
        Algorithm::Okp(Curve::Ed25519) => edwards::verify(key, signature, data),
        Algorithm::Lattice(lattice) => {
            lattice::verify(call, lattice::dsa(lattice)?, key, data, signature)?
        }
        _ => return Err(unnamed()),
    };
    Ok(call.ctx.boolean(valid))
}

pub(super) fn derive<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let algorithm = Algorithm::decode(call, 0)?;
    let (secret, public) = (call.bytes(1)?, call.bytes(2)?);
    let shared = match algorithm {
        Algorithm::Curve(named) => curve::derive(named, secret, public),
        Algorithm::Okp(Curve::X25519) => edwards::derive(secret, public),
        _ => Err(unnamed()),
    }?;
    Ok(call.ctx.buffer(&shared)?)
}
