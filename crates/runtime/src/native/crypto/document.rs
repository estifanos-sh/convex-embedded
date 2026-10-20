//! The key documents the natives write, encoded as OpenSSL encodes them: the key documents
//! Convex's exports answer are byte for byte these.

use der::asn1::{AnyRef, BitStringRef, ObjectIdentifier, OctetStringRef};
use der::{Encode, Tag};
use pkcs8::PrivateKeyInfo;
use spki::{AlgorithmIdentifierRef, SubjectPublicKeyInfo};

use super::failed;
use crate::native::Fault;

/// How a document's `AlgorithmIdentifier` carries its parameters.
pub(super) enum Parameters<'a> {
    None,
    Null,
    Curve(&'a [u8]),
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

/// A `PrivateKeyInfo` holding `key` as its private key's octets.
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

/// A `SubjectPublicKeyInfo` holding `key` as its bits.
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

/// The DER of `OCTET STRING key`.
pub(super) fn octets(key: &[u8]) -> Result<Vec<u8>, Fault> {
    OctetStringRef::new(key)
        .and_then(|key| key.to_der())
        .map_err(refused)
}
