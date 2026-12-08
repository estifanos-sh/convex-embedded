//! Order-preserving keys, as in `FoundationDB`'s tuple layer: a key is a run of fields, and two keys
//! compare bytewise as their fields compare in turn. A byte string escapes `00` as `00 FF` and
//! ends with `00`, so no field is a prefix of a longer one; a small unsigned integer is one byte, or
//! a length byte and its big-endian bytes.

use super::hosted::Hosted;
use crate::error::StorageError;

const SIGN: u64 = 0x8000_0000_0000_0000;

/// The first lead byte of a multi-byte [`Key::ordinal`].
const ORDINAL: u8 = 0xF8;

/// The prefixes a packed text field ([`Key::packed`]) recognizes before a client's mutation id,
/// by tag: the id itself, and a push envelope's watermark.
const PACKED: [&str; 2] = ["", "push_envelope:"];

/// The tag of a packed text field held as its text.
const PACKED_TEXT: u8 = 0;

/// The tag of a packed text field that is a deployment's document id ([`Hosted`]), held as its
/// table number and internal id.
const PACKED_HOSTED: u8 = 3;

/// The prefixes a packed text field recognizes before a SHA-256 digest in lowercase hex, by tag
/// from [`PACKED_DIGEST`]: the digest itself (a retained result's key), and a page's
/// subscription.
const DIGESTS: [&str; 2] = ["", "page:"];
const PACKED_DIGEST: u8 = 4;

/// The bytes a key holds at most when every field of it has a fixed width, a field's place the
/// widest: its keyspace, the generation's ordinal, the table's tag, the identity's and store
/// table's ordinals, the id's tag, its table number's ordinal and sixteen bytes, and the field's
/// ordinal. A key starts with this room, so building one of them allocates once.
const ROOM: usize = 1 + 9 + 1 + 9 + 9 + 1 + 9 + 16 + 9;

/// A client's mutation id, `client:<uuid>:<n>` with its uuid in lowercase hyphenated form and
/// `n` a decimal without leading zeros: its uuid's sixteen bytes and `n`, or `None` for any
/// other text.
fn client_id(text: &str) -> Option<([u8; 16], u64)> {
    let rest = text.strip_prefix("client:")?;
    let (uuid, n) = rest.split_once(':')?;
    let parsed = uuid::Uuid::try_parse(uuid).ok()?;
    let mut buffer = uuid::Uuid::encode_buffer();
    let digits = n.bytes().all(|byte| byte.is_ascii_digit()) && (n == "0" || !n.starts_with('0'));
    if !digits || parsed.hyphenated().encode_lower(&mut buffer) != uuid {
        return None;
    }
    Some((*parsed.as_bytes(), n.parse().ok()?))
}

/// A key being built, field by field.
#[derive(Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key(Vec<u8>);

/// A copy keeps the room a key starts with, so the fields built after it fit without growing.
impl Clone for Key {
    fn clone(&self) -> Self {
        let mut bytes = Vec::with_capacity(self.0.len().max(ROOM));
        bytes.extend_from_slice(&self.0);
        Self(bytes)
    }
}

impl Key {
    /// The key past every key `prefix` starts.
    pub(crate) fn past(prefix: &[u8]) -> Vec<u8> {
        let mut out = prefix.to_vec();
        while let Some(last) = out.pop() {
            if last < 0xFF {
                out.push(last + 1);
                return out;
            }
        }
        vec![0xFF; prefix.len() + 1]
    }

    /// A key in the keyspace named by `space`.
    pub(crate) fn new(space: u8) -> Self {
        Self::within(Vec::with_capacity(ROOM), space)
    }

    /// A key in the keyspace named by `space`, built in `bytes`, a buffer a key held before.
    pub(crate) fn within(mut bytes: Vec<u8>, space: u8) -> Self {
        bytes.clear();
        bytes.reserve(ROOM);
        bytes.push(space);
        Self(bytes)
    }

    /// `key`, built in `bytes`, a buffer a key held before.
    pub(crate) fn copied(mut bytes: Vec<u8>, key: &Self) -> Self {
        bytes.clear();
        bytes.reserve(key.0.len().max(ROOM));
        bytes.extend_from_slice(&key.0);
        Self(bytes)
    }

    #[must_use]
    pub(crate) fn text(self, value: &str) -> Self {
        self.bytes(value.as_bytes())
    }

    #[must_use]
    pub(crate) fn bytes(mut self, value: &[u8]) -> Self {
        self.0.reserve(value.len() + 1);
        for &byte in value {
            self.0.push(byte);
            if byte == 0 {
                self.0.push(0xFF);
            }
        }
        self.0.push(0);
        self
    }

    /// Bytes of a field whose width every key of its keyspace shares, so it needs no terminator.
    #[must_use]
    pub(crate) fn fixed(mut self, value: &[u8]) -> Self {
        self.0.extend_from_slice(value);
        self
    }

    /// A small unsigned integer in order: one byte below `ORDINAL`, else a byte naming how many
    /// big-endian bytes follow.
    #[must_use]
    pub(crate) fn ordinal(mut self, value: u64) -> Self {
        if value < u64::from(ORDINAL) {
            self.0.push(value.to_le_bytes()[0]);
            return self;
        }
        let bytes = value.to_be_bytes();
        let skip = bytes.iter().take_while(|&&byte| byte == 0).count();
        self.0.push(ORDINAL + u8::try_from(7 - skip).unwrap_or(7));
        self.0.extend_from_slice(&bytes[skip..]);
        self
    }

    /// A signed integer in order: big-endian with its sign bit flipped.
    #[must_use]
    pub(crate) fn int(self, value: i64) -> Self {
        self.fixed(&(value.cast_unsigned() ^ SIGN).to_be_bytes())
    }

    /// A text field whose common shapes pack to bytes: a client's mutation id, alone or after a
    /// prefix [`PACKED`] names, is its uuid's sixteen bytes and its sequence; a deployment's
    /// document id its table number and sixteen bytes; a digest in lowercase hex, alone or after
    /// a prefix [`DIGESTS`] names, its thirty-two bytes; any other text is itself. Each reads back
    /// as the text it was.
    #[must_use]
    pub(crate) fn packed(self, value: &str) -> Self {
        for (at, prefix) in PACKED.iter().enumerate() {
            if let Some((uuid, n)) = value.strip_prefix(prefix).and_then(client_id) {
                let tag = u8::try_from(at + 1).unwrap_or(u8::MAX);
                return self.tag(tag).fixed(&uuid).ordinal(n);
            }
        }
        if let Some(hosted) = Hosted::decode(value) {
            return self
                .tag(PACKED_HOSTED)
                .ordinal(u64::from(hosted.table))
                .fixed(&hosted.internal);
        }
        for (at, prefix) in DIGESTS.iter().enumerate() {
            if let Some(digest) = value.strip_prefix(prefix).and_then(value::Hex::array::<32>) {
                let tag = PACKED_DIGEST + u8::try_from(at).unwrap_or(u8::MAX);
                return self.tag(tag).fixed(&digest);
            }
        }
        self.tag(PACKED_TEXT).text(value)
    }

    /// One tag byte, for a field whose values are few and fixed.
    #[must_use]
    pub(crate) fn tag(mut self, tag: u8) -> Self {
        self.0.push(tag);
        self
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Drops every field after the first `len` bytes, keeping the buffer for the next key.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    /// The first key after every key that starts with this one.
    pub(crate) fn end(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.0.len());
        end(&self.0, &mut out);
        out
    }
}

/// Writes to `out` the first key after every key that starts with `prefix`.
pub(crate) fn end(prefix: &[u8], out: &mut Vec<u8>) {
    out.clear();
    end_onto(prefix, out);
}

/// Appends to `out` the first key after every key that starts with `prefix`.
pub(crate) fn end_onto(prefix: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    out.extend_from_slice(prefix);
    while out.len() > start {
        if let Some(last) = out.pop()
            && last < 0xFF
        {
            out.push(last + 1);
            return;
        }
    }
    out.resize(start + prefix.len() + 1, 0xFF);
}

/// A key a keyspace operation reads: one its [`super::Keys`] built or a key's bytes it takes,
/// whose buffer it keeps for the next key, or bytes held elsewhere.
pub(crate) enum Spelled<'k> {
    Built(Key),
    Owned(Vec<u8>),
    Bytes(&'k [u8]),
}

impl Spelled<'_> {
    pub(crate) fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Built(key) => key.as_bytes(),
            Self::Owned(bytes) => bytes,
            Self::Bytes(bytes) => bytes,
        }
    }
}

impl From<Vec<u8>> for Spelled<'_> {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Owned(bytes)
    }
}

impl From<Key> for Spelled<'_> {
    fn from(key: Key) -> Self {
        Self::Built(key)
    }
}

impl<'k> From<&'k [u8]> for Spelled<'k> {
    fn from(bytes: &'k [u8]) -> Self {
        Self::Bytes(bytes)
    }
}

impl<'k> From<&'k Key> for Spelled<'k> {
    fn from(key: &'k Key) -> Self {
        Self::Bytes(key.as_bytes())
    }
}

impl<'k> From<&'k Vec<u8>> for Spelled<'k> {
    fn from(bytes: &'k Vec<u8>) -> Self {
        Self::Bytes(bytes)
    }
}

/// The fields of a stored key, read in order.
pub(crate) struct Fields<'a>(&'a [u8]);

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "a malformed key".to_owned(),
    }
}

impl<'a> Fields<'a> {
    /// The fields of `key` after its first `skip` bytes.
    pub(crate) fn new(key: &'a [u8], skip: usize) -> Self {
        Self(key.get(skip..).unwrap_or_default())
    }

    /// The next `width` bytes, a field [`Key::fixed`] wrote.
    pub(crate) fn fixed(&mut self, width: usize) -> Result<&'a [u8], StorageError> {
        let field = self
            .0
            .get(..width)
            .ok_or_else(|| corrupt("a fixed key field"))?;
        self.0 = &self.0[width..];
        Ok(field)
    }

    /// A field [`Key::ordinal`] wrote.
    pub(crate) fn ordinal(&mut self) -> Result<u64, StorageError> {
        let lead = self.tag()?;
        if lead < ORDINAL {
            return Ok(u64::from(lead));
        }
        let width = usize::from(lead - ORDINAL) + 1;
        let mut bytes = [0u8; 8];
        bytes[8 - width..].copy_from_slice(self.fixed(width)?);
        Ok(u64::from_be_bytes(bytes))
    }

    /// A field [`Key::int`] wrote.
    pub(crate) fn int(&mut self) -> Result<i64, StorageError> {
        Ok((self.word()? ^ SIGN).cast_signed())
    }

    fn word(&mut self) -> Result<u64, StorageError> {
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(self.fixed(8)?);
        Ok(u64::from_be_bytes(bytes))
    }

    /// A text field [`Key::text`] wrote.
    pub(crate) fn text(&mut self) -> Result<String, StorageError> {
        String::from_utf8(self.bytes()?).map_err(|_| corrupt("a text key field"))
    }

    /// A field [`Key::packed`] wrote, as its text.
    pub(crate) fn packed(&mut self) -> Result<String, StorageError> {
        let tag = self.tag()?;
        if tag == PACKED_TEXT {
            return self.text();
        }
        if tag == PACKED_HOSTED {
            let table = u32::try_from(self.ordinal()?).map_err(|_| corrupt("a hosted id"))?;
            let internal = self
                .fixed(16)?
                .try_into()
                .map_err(|_| corrupt("a hosted id"))?;
            return Ok(Hosted { table, internal }.text());
        }
        if let Some(prefix) = tag
            .checked_sub(PACKED_DIGEST)
            .and_then(|at| DIGESTS.get(usize::from(at)))
        {
            return Ok(format!("{prefix}{}", value::Hex::encode(self.fixed(32)?)));
        }
        let prefix = PACKED
            .get(usize::from(tag) - 1)
            .ok_or_else(|| corrupt("a packed key field"))?;
        let uuid =
            uuid::Uuid::from_slice(self.fixed(16)?).map_err(|_| corrupt("a packed key field"))?;
        let n = self.ordinal()?;
        Ok(format!("{prefix}client:{}:{n}", uuid.hyphenated()))
    }

    /// The bytes not read yet.
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.0
    }

    pub(crate) fn tag(&mut self) -> Result<u8, StorageError> {
        Ok(self.fixed(1)?[0])
    }

    /// A text field [`Key::text`] wrote, appended to `out`.
    pub(crate) fn text_into(&mut self, out: &mut String) -> Result<(), StorageError> {
        let (field, escapes) = self.field()?;
        if escapes == 0 {
            out.push_str(std::str::from_utf8(field).map_err(|_| corrupt("a text key field"))?);
            return Ok(());
        }
        let mut bytes = Vec::with_capacity(field.len() - escapes);
        let mut at = 0;
        while at < field.len() {
            bytes.push(field[at]);
            at += if field[at] == 0 { 2 } else { 1 };
        }
        out.push_str(&String::from_utf8(bytes).map_err(|_| corrupt("a text key field"))?);
        Ok(())
    }

    /// A field [`Key::bytes`] wrote, appended to `out`.
    pub(crate) fn bytes_into(&mut self, out: &mut Vec<u8>) -> Result<(), StorageError> {
        let (field, escapes) = self.field()?;
        out.reserve(field.len() - escapes);
        let mut at = 0;
        while at < field.len() {
            out.push(field[at]);
            at += if field[at] == 0 { 2 } else { 1 };
        }
        Ok(())
    }

    pub(crate) fn bytes(&mut self) -> Result<Vec<u8>, StorageError> {
        let (field, escapes) = self.field()?;
        let mut out = Vec::with_capacity(field.len() - escapes);
        let mut at = 0;
        while at < field.len() {
            out.push(field[at]);
            at += if field[at] == 0 { 2 } else { 1 };
        }
        Ok(out)
    }

    /// Steps past a field [`Key::bytes`] wrote.
    pub(crate) fn skip(&mut self) -> Result<(), StorageError> {
        self.field().map(drop)
    }

    /// A field [`Key::bytes`] wrote, as it is stored, and how many of its bytes are escapes.
    fn field(&mut self) -> Result<(&'a [u8], usize), StorageError> {
        let (mut end, mut escapes) = (0, 0);
        loop {
            match self.0.get(end) {
                None => return Err(corrupt("a terminated key field")),
                Some(0) if self.0.get(end + 1) == Some(&0xFF) => {
                    escapes += 1;
                    end += 2;
                }
                Some(0) => break,
                Some(_) => end += 1,
            }
        }
        let (field, rest) = self.0.split_at(end);
        self.0 = &rest[1..];
        Ok((field, escapes))
    }
}
