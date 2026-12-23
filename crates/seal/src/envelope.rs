use aes_gcm_siv::AeadInOut as _;
use value::{Digest, Domain, Limits, Reader, Writer};
use zeroize::Zeroize as _;

use crate::key::KEY_ID;
use crate::layout::{Header, Link, Named};
use crate::suite::Suite;
use crate::{Entropy, Key, Message, SealError};

pub const NONCE: usize = 12;
pub const TAG: usize = 16;
/// docs/spec/sync/seal.yaml, Identified
pub const HANDLE: usize = 8;
/// docs/spec/sync/seal.yaml, Enveloped
pub const OVERHEAD: usize = 2 + HANDLE + NONCE + TAG;
/// docs/spec/sync/seal.yaml, Enveloped
pub(crate) const HEADER: usize = 10 + HANDLE + NONCE;

/// docs/spec/sync/seal.yaml, Domains, Enveloped
const VALUE: &[u8] = b"convex-embedded/seal/value\0";
const ROW: &[u8] = b"convex-embedded/seal/row\0";
const LINKED: &[u8] = b"convex-embedded/seal/linked\0";

/// docs/spec/sync/seal.yaml, Enveloped; docs/spec/fields/sealed.yaml, Envelope
pub enum Place<'a> {
    /// docs/spec/sync/seal.yaml, Enveloped
    Value,
    /// docs/spec/sync/seal.yaml, Enveloped; docs/spec/fields/merge.yaml, Named
    Row {
        row: &'a str,
        writer: &'a [u8; 16],
        counter: u64,
        frontier: &'a [u8],
    },
}

/// docs/spec/sync/seal.yaml, Enveloped; docs/spec/fields/sealed.yaml, Bound
pub struct Bound {
    digest: Digest,
}

impl Bound {
    /// docs/spec/sync/seal.yaml, Enveloped
    pub fn new(root: &Digest, table: &str, field: &str) -> Result<Self, SealError> {
        let identified = match table.rsplit_once(':') {
            Some((module, export)) => module
                .split('/')
                .chain([export])
                .all(|part| part.len() <= Limits::IDENTIFIER_LENGTH),
            None => table.len() <= Limits::IDENTIFIER_LENGTH,
        };
        if !identified {
            return Err(SealError::limit("a sealed field's table or function path"));
        }
        if field.len() > Limits::FIELD_NAME_LENGTH {
            return Err(SealError::limit("a sealed field's name"));
        }
        let mut hash = value::Hasher::new(Domain::SEAL_BOUND);
        hash.fixed(root)
            .bytes(table.as_bytes())
            .bytes(field.as_bytes());
        Ok(Self {
            digest: hash.finish(),
        })
    }

    pub(crate) const fn digest(&self) -> &Digest {
        &self.digest
    }

    fn aad(&self, place: &Place<'_>, header: &[u8]) -> Result<Message, SealError> {
        match place {
            Place::Value => Message::new(VALUE, &mut |out| {
                out.raw(&self.digest);
                out.byte(0);
                out.raw(header);
            }),
            Place::Row {
                row,
                writer,
                counter,
                frontier,
            } => {
                if row.len() > Limits::LONGEST_ID {
                    return Err(SealError::limit("a sealed row's row id"));
                }
                let frontier = Domain::SEAL_FRONTIER.hash(frontier);
                Message::new(ROW, &mut |out| {
                    out.raw(&self.digest);
                    out.str(row);
                    out.raw(*writer);
                    out.u64(*counter);
                    out.raw(&frontier);
                    out.raw(header);
                })
            }
        }
    }

    /// docs/spec/sync/seal.yaml, Enveloped; docs/spec/fields/sealed.yaml, Padded
    pub fn seal(
        &self,
        entropy: &mut Entropy,
        place: &Place<'_>,
        generation: u32,
        key: &Key,
        plaintext: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<(), SealError> {
        let mut spelled = [0; HEADER];
        let mut writer = Writer::filling(&mut spelled);
        Header {
            suite: Suite::NEWEST.number(),
            generation,
        }
        .encode(&mut writer);
        let nonce = match place {
            Place::Value => {
                let named = Named {
                    sender: handle(key),
                    nonce: entropy.bytes(),
                };
                named.encode(&mut writer);
                named.nonce
            }
            Place::Row { counter, .. } => counted(*counter),
        };
        let length = writer
            .filled()
            .map_err(|_| SealError::malformed("an envelope's header"))?;
        let padded = padded(plaintext.len());
        if padded > Limits::DOCUMENT_BYTES - length - TAG {
            return Err(SealError::limit("a sealed value"));
        }
        let aad = self.aad(place, &spelled[..length])?;
        let start = out.len();
        out.reserve(length + padded + TAG);
        out.extend_from_slice(&spelled[..length]);
        out.extend_from_slice(plaintext);
        out.resize(start + length + padded, 0);
        let sealed = key.aead().and_then(|aead| {
            aead.encrypt_inout_detached(
                &nonce.into(),
                aad.bytes(),
                (&mut out[start + length..]).into(),
            )
            .map_err(|_| SealError::limit("a sealed value"))
        });
        match sealed {
            Ok(tag) => {
                out.extend_from_slice(&tag);
                Ok(())
            }
            Err(error) => {
                out[start..].zeroize();
                out.truncate(start);
                Err(error)
            }
        }
    }

    /// docs/spec/sync/seal.yaml, Enveloped
    pub fn open<'o>(
        &self,
        place: &Place<'_>,
        key: &Key,
        envelope: &[u8],
        out: &'o mut Vec<u8>,
    ) -> Result<&'o [u8], SealError> {
        match Suite::leading(envelope)? {
            Suite::Hybrid => {}
        }
        let mut input = Reader::new(envelope);
        Header::decode(&mut input).map_err(SealError::layout)?;
        let nonce = match place {
            Place::Value => {
                let named = Named::decode(&mut input).map_err(SealError::layout)?;
                if named.sender != handle(key) {
                    return Err(SealError::malformed("an envelope under another sender"));
                }
                named.nonce
            }
            Place::Row { counter, .. } => counted(*counter),
        };
        let (spelled, body) = envelope.split_at(input.at());
        let (body, tag) = body
            .split_at_checked(body.len().saturating_sub(TAG))
            .filter(|(_, tag)| tag.len() == TAG)
            .ok_or_else(|| SealError::malformed("an envelope's tag"))?;
        let aad = self.aad(place, spelled)?;
        let tag: [u8; TAG] = tag
            .try_into()
            .map_err(|_| SealError::malformed("an envelope's tag"))?;
        let cipher = key.aead()?;
        let start = out.len();
        out.extend_from_slice(body);
        if cipher
            .decrypt_inout_detached(
                &nonce.into(),
                aad.bytes(),
                (&mut out[start..]).into(),
                &tag.into(),
            )
            .is_err()
        {
            out[start..].zeroize();
            out.truncate(start);
            return Err(SealError::forged("a sealed value"));
        }
        Ok(&out[start..])
    }
}

/// docs/spec/sync/seal.yaml, Enveloped
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Under {
    pub generation: u32,
    pub handle: [u8; HANDLE],
    pub nonce: [u8; NONCE],
}

/// docs/spec/sync/seal.yaml, Enveloped; docs/spec/fields/sealed.yaml, Suited
pub fn sealed_under(envelope: &[u8]) -> Result<Under, SealError> {
    match Suite::leading(envelope)? {
        Suite::Hybrid => {}
    }
    let mut input = Reader::new(envelope);
    let header = Header::decode(&mut input).map_err(SealError::layout)?;
    let named = Named::decode(&mut input).map_err(SealError::layout)?;
    Ok(Under {
        generation: header.generation,
        handle: named.sender,
        nonce: named.nonce,
    })
}

/// docs/spec/sync/seal.yaml, Enveloped
#[must_use]
pub fn generation(envelope: &[u8]) -> Option<u32> {
    match Suite::leading(envelope).ok()? {
        Suite::Hybrid => {}
    }
    let header = Header::decode(&mut Reader::new(envelope)).ok()?;
    Some(header.generation)
}

pub(crate) fn handle(key: &Key) -> [u8; HANDLE] {
    let mut handle = [0; HANDLE];
    handle.copy_from_slice(&key.id()[..HANDLE]);
    handle
}

/// docs/spec/sync/seal.yaml, Enveloped; docs/spec/fields/sealed.yaml, Envelope
fn counted(counter: u64) -> [u8; NONCE] {
    let mut nonce = [0; NONCE];
    nonce[..8].copy_from_slice(&counter.to_le_bytes());
    nonce
}

/// docs/spec/sync/seal.yaml, Enveloped; docs/spec/fields/sealed.yaml, Padded
pub(crate) const fn padded(length: usize) -> usize {
    if length < 2 {
        return length;
    }
    let exponent = length.ilog2();
    let significant = exponent.ilog2() + 1;
    let mask = (1usize << (exponent - significant)) - 1;
    (length + mask) & !mask
}

/// docs/spec/sync/seal.yaml, Generational
pub fn link(
    entropy: &mut Entropy,
    root: &Digest,
    newer: &Key,
    older: &Key,
) -> Result<Link, SealError> {
    let nonce: [u8; NONCE] = entropy.bytes();
    let aad = linked(root, newer, older.id())?;
    let mut sealed = [0; 48];
    sealed[..32].copy_from_slice(older.secret());
    let tag = newer
        .aead()?
        .encrypt_inout_detached(&nonce.into(), aad.bytes(), (&mut sealed[..32]).into())
        .map_err(|_| SealError::malformed("a link"))?;
    sealed[32..].copy_from_slice(&tag);
    Ok(Link { nonce, sealed })
}

/// docs/spec/sync/seal.yaml, Generational; docs/spec/sync/keys.yaml, Recipient
pub fn unlink(
    root: &Digest,
    newer: &Key,
    link: &Link,
    older: &[u8; KEY_ID],
) -> Result<Key, SealError> {
    let aad = linked(root, newer, older)?;
    let mut secret = [0; 32];
    secret.copy_from_slice(&link.sealed[..32]);
    let tag: [u8; TAG] = link.sealed[32..]
        .try_into()
        .map_err(|_| SealError::malformed("a link's tag"))?;
    newer
        .aead()?
        .decrypt_inout_detached(
            &link.nonce.into(),
            aad.bytes(),
            (&mut secret[..]).into(),
            &tag.into(),
        )
        .map_err(|_| SealError::forged("a link"))?;
    let key = Key::new(secret);
    secret.zeroize();
    let key = key?;
    if key.id() == older {
        Ok(key)
    } else {
        Err(SealError::forged("a linked key's id"))
    }
}

fn linked(root: &Digest, newer: &Key, older: &[u8; KEY_ID]) -> Result<Message, SealError> {
    Message::new(LINKED, &mut |out| {
        out.raw(root);
        out.raw(newer.id());
        out.raw(older);
    })
}
