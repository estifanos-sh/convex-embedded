//! docs/spec/runtime/engine.yaml, Crypto

use der::asn1::{AnyRef, BitStringRef, ObjectIdentifier, OctetStringRef};
use der::{Encode, Tag};
use pkcs8::PrivateKeyInfo;
use spki::{AlgorithmIdentifierRef, SubjectPublicKeyInfo};

use super::failed;
use crate::native::Fault;

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) enum Parameters<'a> {
    None,
    Null,
    Curve(&'a [u8]),
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Refusals {
    pub(super) refuse: fn(&str) -> Fault,
    pub(super) algorithm: &'static str,
    pub(super) parameters: &'static str,
}

macro_rules! refusals {
    ($refuse:expr, $document:literal, $algorithm:expr) => {
        $crate::native::crypto::document::Refusals {
            refuse: $refuse,
            algorithm: concat!($document, " algorithm ", $algorithm),
            parameters: concat!($document, " parameters must not be present"),
        }
    };
}
pub(super) use refusals;

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn identified(
    found: &AlgorithmIdentifierRef<'_>,
    arcs: &[u8],
    refuse: fn(&str) -> Fault,
    message: &str,
) -> Result<(), Fault> {
    if found.oid.as_bytes() != arcs {
        return Err(refuse(message));
    }
    Ok(())
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn checked(
    found: &AlgorithmIdentifierRef<'_>,
    arcs: &[u8],
    refusals: &Refusals,
) -> Result<(), Fault> {
    identified(found, arcs, refusals.refuse, refusals.algorithm)?;
    if found.parameters.is_some() {
        return Err((refusals.refuse)(refusals.parameters));
    }
    Ok(())
}

pub(super) fn refused<E>(_: E) -> Fault {
    failed("OperationError", "the key does not encode")
}

fn algorithm<'a>(
    arcs: &[u8],
    parameters: &Parameters<'a>,
) -> Result<AlgorithmIdentifierRef<'a>, Fault> {
    Ok(AlgorithmIdentifierRef {
        oid: ObjectIdentifier::from_bytes(arcs).map_err(refused)?,
        parameters: match parameters {
            Parameters::None => None,
            Parameters::Null => Some(AnyRef::NULL),
            Parameters::Curve(arcs) => {
                Some(AnyRef::new(Tag::ObjectIdentifier, arcs).map_err(refused)?)
            }
        },
    })
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn private(
    arcs: &[u8],
    parameters: &Parameters<'_>,
    key: &[u8],
) -> Result<Vec<u8>, Fault> {
    PrivateKeyInfo::<_, _, BitStringRef<'_>>::new(
        algorithm(arcs, parameters)?,
        OctetStringRef::new(key).map_err(refused)?,
    )
    .to_der()
    .map_err(refused)
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn public(
    arcs: &[u8],
    parameters: &Parameters<'_>,
    key: &[u8],
) -> Result<Vec<u8>, Fault> {
    SubjectPublicKeyInfo {
        algorithm: algorithm(arcs, parameters)?,
        subject_public_key: BitStringRef::from_bytes(key).map_err(refused)?,
    }
    .to_der()
    .map_err(refused)
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) fn octets(key: &[u8]) -> Result<Vec<u8>, Fault> {
    OctetStringRef::new(key)
        .and_then(|key| key.to_der())
        .map_err(refused)
}
