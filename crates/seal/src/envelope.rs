use aes_gcm_siv::AeadInOut as _;
use value::{Digest, Domain, Limits, Reader, Writer};
use zeroize::Zeroize as _;

use crate::key::KEY_ID;
use crate::layout::{Header, Link, Named};
use crate::{Entropy, Key, Message, SealError};

/// The envelope's version: the one frozen layout of a sealed value or row
/// (docs/spec/fields/sealed.yaml, Frozen). A later layout is another version beside it, which
/// every later reader also reads.
pub const VERSION: u32 = 1;
pub const NONCE: usize = 12;
pub const TAG: usize = 16;
/// The bytes of a sender key's id a value's envelope names it by: a lookup, never an
/// authenticator, since only the key's own tag opens it.
pub const HANDLE: usize = 8;
/// What sealing adds to a padded value below a keyring's 128th generation: the version, the
/// generation, the sender's handle, the nonce and the tag. A row adds the first two and the tag.
pub const OVERHEAD: usize = 2 + HANDLE + NONCE + TAG;
/// The longest header a value's envelope spells: a version and a generation of five varint bytes
/// each, the handle and the nonce.
pub(crate) const HEADER: usize = 10 + HANDLE + NONCE;

/// What each kind of additional data is built under, so no envelope opens in another's place.
const VALUE: &[u8] = b"convex-embedded/seal/value\0";
const ROW: &[u8] = b"convex-embedded/seal/row\0";
const LINKED: &[u8] = b"convex-embedded/seal/linked\0";

/// Where a sealed plaintext sits, which decides what its envelope carries and binds
/// (docs/spec/fields/sealed.yaml, Envelope and Bound).
pub enum Place<'a> {
    /// A field's value, with the row id when the call names one as an argument: its envelope
    /// names its sender and carries a drawn nonce.
    Value(Option<&'a str>),
    /// A row of a sealed field's log: its sender is its writer's, its nonce its counter, and its
    /// additional data binds its dot and `frontier`, its frontier's canonical spelling (every
    /// writer but its own, in writer order, with its counter), which its author and every reader
    /// of its named spelling spell alike (docs/spec/fields/merge.yaml, Named).
    Row {
        row: &'a str,
        writer: &'a [u8; 16],
        counter: u64,
        frontier: &'a [u8],
    },
}

/// What a sealed value is bound to (docs/spec/fields/sealed.yaml, Bound): its keyring's root, the
/// (table, field) the validator sits at, and, per envelope, its place. The first three are one
/// digest built once per keyring and field.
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
            Place::Value(row) => {
                if row.is_some_and(|row| row.len() > Limits::LONGEST_ID) {
                    return Err(SealError::limit("a sealed value's row id"));
                }
                Message::new(VALUE, &mut |out| {
                    out.raw(&self.digest);
                    out.option(row.as_ref(), &mut |out, row| out.str(row));
                    out.raw(header);
                })
            }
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

    /// Seals `plaintext`, a value in the codec or a row's ops, under `key`, a sender key of the
    /// keyring's generation `generation`: it is padded to its Padmé length
    /// (docs/spec/fields/sealed.yaml, Padded) and the envelope is appended to `out`, or nothing is.
    ///
    /// # Errors
    /// An envelope past a Convex document's bound, `limitExceeded`.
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
            version: VERSION,
            generation,
        }
        .encode(&mut writer);
        let nonce = match place {
            Place::Value(_) => {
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

    /// Opens `envelope`, sealed at `place`, under `key`, appending its padded plaintext to `out`
    /// and answering it; the codec value it holds is self-delimiting, so a reader stops before the
    /// padding.
    ///
    /// # Errors
    /// An envelope of another version or sender, or one that does not authenticate.
    pub fn open<'o>(
        &self,
        place: &Place<'_>,
        key: &Key,
        envelope: &[u8],
        out: &'o mut Vec<u8>,
    ) -> Result<&'o [u8], SealError> {
        let mut input = Reader::new(envelope);
        let header = Header::decode(&mut input).map_err(SealError::layout)?;
        if header.version != VERSION {
            return Err(SealError::malformed("an envelope of another version"));
        }
        let nonce = match place {
            Place::Value(_) => {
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

/// The generation and sender handle a value's envelope names, read before any key is looked up:
/// the opener tries each admitted sender of that generation whose id begins with the handle.
#[must_use]
pub fn sealed_under(envelope: &[u8]) -> Option<(u32, [u8; HANDLE])> {
    let mut input = Reader::new(envelope);
    let header = Header::decode(&mut input).ok()?;
    let named = Named::decode(&mut input).ok()?;
    (header.version == VERSION).then_some((header.generation, named.sender))
}

/// The generation a row's envelope names; its sender is its writer's under that generation.
#[must_use]
pub fn generation(envelope: &[u8]) -> Option<u32> {
    let header = Header::decode(&mut Reader::new(envelope)).ok()?;
    (header.version == VERSION).then_some(header.generation)
}

pub(crate) fn handle(key: &Key) -> [u8; HANDLE] {
    let mut handle = [0; HANDLE];
    handle.copy_from_slice(&key.id()[..HANDLE]);
    handle
}

/// A row's nonce: its counter, which never repeats under its writer's sender key but after a
/// restore from a backup, where AES-GCM-SIV leaks only equality (docs/spec/fields/sealed.yaml,
/// Envelope).
fn counted(counter: u64) -> [u8; NONCE] {
    let mut nonce = [0; NONCE];
    nonce[..8].copy_from_slice(&counter.to_le_bytes());
    nonce
}

/// Padmé's length for `length` bytes (docs/spec/fields/sealed.yaml, Padded): a slice's length is at
/// most `isize::MAX`, so the rounding cannot overflow.
pub(crate) const fn padded(length: usize) -> usize {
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
