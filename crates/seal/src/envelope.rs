use chacha20poly1305::AeadInOut as _;
use value::{Digest, Domain, Hasher, Limits, Reader, Writer};
use zeroize::Zeroize as _;

use crate::key::KEY_ID;
use crate::layout::{Header, Link};
use crate::{Entropy, Key, Message, SealError};

/// The envelope's version: the one frozen layout of a sealed value (docs/spec/fields/sealed.yaml,
/// Frozen). A later layout is another version beside it, which every later reader also reads.
pub const VERSION: u32 = 1;
pub const NONCE: usize = 24;
pub const TAG: usize = 16;
/// The header (version, key id, nonce) and the tag: what sealing adds to a padded plaintext.
pub const OVERHEAD: usize = 1 + KEY_ID + NONCE + TAG;
const HEADER: usize = OVERHEAD - TAG;

/// What a `prev` link's additional data binds: its keyring and both keys' ids.
const LINKED: &[u8] = b"convex-embedded/seal/linked\0";

/// What a sealed value is bound to (docs/spec/fields/sealed.yaml, Bound): its keyring's root, the
/// (table, field) the validator sits at, and, per value, the row id when it is an argument. The
/// first three are one digest built once per keyring and field.
pub struct Bound {
    digest: Digest,
}

impl Bound {
    /// # Errors
    /// A table or field name past Convex's bounds, `limitExceeded`.
    pub fn new(root: &Digest, table: &str, field: &str) -> Result<Self, SealError> {
        if table.len() > Limits::IDENTIFIER_LENGTH {
            return Err(SealError::limit("a sealed field's table"));
        }
        if field.len() > Limits::FIELD_NAME_LENGTH {
            return Err(SealError::limit("a sealed field's name"));
        }
        let mut hash = Hasher::new(Domain::SEAL_BOUND);
        hash.fixed(root)
            .bytes(table.as_bytes())
            .bytes(field.as_bytes());
        Ok(Self {
            digest: hash.finish(),
        })
    }

    fn aad(&self, row: Option<&str>, header: &[u8]) -> Result<Message, SealError> {
        if row.is_some_and(|row| row.len() > Limits::LONGEST_ID) {
            return Err(SealError::limit("a sealed value's row id"));
        }
        Message::new(&self.digest, &mut |out| {
            out.option(row.as_ref(), &mut |out, row| out.str(row));
            out.raw(header);
        })
    }

    /// Seals `plaintext`, a value in the codec, under `key`: it is padded to its Padmé length
    /// (docs/spec/fields/sealed.yaml, Padded) and the envelope is appended to `out`, or nothing is.
    ///
    /// # Errors
    /// An envelope past a Convex document's bound, `limitExceeded`.
    pub fn seal(
        &self,
        entropy: &mut Entropy,
        row: Option<&str>,
        key: &Key,
        plaintext: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<(), SealError> {
        let padded = padded(plaintext.len());
        if padded > Limits::DOCUMENT_BYTES - OVERHEAD {
            return Err(SealError::limit("a sealed value"));
        }
        let header = Header {
            version: VERSION,
            key: *key.id(),
            nonce: entropy.bytes(),
        };
        let mut spelled = [0; HEADER];
        let mut writer = Writer::filling(&mut spelled);
        header.encode(&mut writer);
        let length = writer
            .filled()
            .map_err(|_| SealError::malformed("an envelope's header"))?;
        let aad = self.aad(row, &spelled[..length])?;
        let start = out.len();
        out.reserve(length + padded + TAG);
        out.extend_from_slice(&spelled[..length]);
        out.extend_from_slice(plaintext);
        out.resize(start + length + padded, 0);
        let sealed = key.aead().and_then(|aead| {
            aead.encrypt_inout_detached(
                &header.nonce.into(),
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

    /// Opens `envelope` under `key`, appending its padded plaintext to `out` and answering it; the
    /// codec value it holds is self-delimiting, so a reader stops before the padding.
    ///
    /// # Errors
    /// An envelope of another version or key, or one that does not authenticate.
    pub fn open<'o>(
        &self,
        row: Option<&str>,
        key: &Key,
        envelope: &[u8],
        out: &'o mut Vec<u8>,
    ) -> Result<&'o [u8], SealError> {
        let mut input = Reader::new(envelope);
        let header = Header::decode(&mut input).map_err(SealError::layout)?;
        if header.version != VERSION {
            return Err(SealError::malformed("an envelope of another version"));
        }
        if &header.key != key.id() {
            return Err(SealError::malformed("an envelope under another key"));
        }
        let (spelled, body) = envelope.split_at(input.at());
        let (body, tag) = body
            .split_at_checked(body.len().saturating_sub(TAG))
            .filter(|(_, tag)| tag.len() == TAG)
            .ok_or_else(|| SealError::malformed("an envelope's tag"))?;
        let aad = self.aad(row, spelled)?;
        let start = out.len();
        out.extend_from_slice(body);
        let tag: [u8; TAG] = tag
            .try_into()
            .map_err(|_| SealError::malformed("an envelope's tag"))?;
        if key
            .aead()?
            .decrypt_inout_detached(
                &header.nonce.into(),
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

/// The key id a sealed value names, read before any key is looked up.
#[must_use]
pub fn sealed_under(envelope: &[u8]) -> Option<[u8; KEY_ID]> {
    let header = Header::decode(&mut Reader::new(envelope)).ok()?;
    (header.version == VERSION).then_some(header.key)
}

/// Padmé's length for `length` bytes (docs/spec/fields/sealed.yaml, Padded): a slice's length is at
/// most `isize::MAX`, so the rounding cannot overflow.
const fn padded(length: usize) -> usize {
    if length < 2 {
        return length;
    }
    let exponent = length.ilog2();
    let significant = exponent.ilog2() + 1;
    let mask = (1usize << (exponent - significant)) - 1;
    (length + mask) & !mask
}

/// The older key sealed under the newer one, for a `Key` entry's `prev`: one wrap of the newest
/// key opens a keyring's whole history.
///
/// # Errors
/// None in practice.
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

/// The key `newer`'s link names, checked against the previous generation's id
/// (docs/spec/sync/keys.yaml, Recipient).
///
/// # Errors
/// A link that does not open under `newer`, or opens to another key.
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
