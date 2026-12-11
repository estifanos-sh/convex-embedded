use aes_gcm_siv::{AeadInOut as _, Aes256GcmSiv};
use value::{Object, Reader, Value, Writer};
use zeroize::Zeroize as _;

use crate::envelope::{HEADER, NONCE, TAG, VERSION, handle, padded};
use crate::layout::{Header, Named};
use crate::{Bound, Entropy, Key, Message, SealError};

/// docs/spec/sync/seal.yaml, Domains, Streamed
const FILE: &[u8] = b"convex-embedded/seal/file\0";

/// docs/spec/sync/seal.yaml, Streamed; docs/spec/fields/sealed.yaml, File
pub struct Stream {
    cipher: Aes256GcmSiv,
    aad: Message,
    nonce: [u8; NONCE],
    header: [u8; HEADER],
    length: usize,
}

impl Stream {
    /// docs/spec/sync/seal.yaml, Streamed
    pub const CHUNK: usize = 64 * 1024;
    /// docs/spec/sync/seal.yaml, Streamed
    pub const SEALED: usize = Self::CHUNK + TAG;

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn seal(
        bound: &Bound,
        entropy: &mut Entropy,
        generation: u32,
        key: &Key,
    ) -> Result<Self, SealError> {
        let named = Named {
            sender: handle(key),
            nonce: entropy.bytes(),
        };
        let mut header = [0; HEADER];
        let mut writer = Writer::filling(&mut header);
        Header {
            version: VERSION,
            generation,
        }
        .encode(&mut writer);
        named.encode(&mut writer);
        let length = writer
            .filled()
            .map_err(|_| SealError::malformed("a file's header"))?;
        Self::new(bound, key, named.nonce, header, length)
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn open(bound: &Bound, key: &Key, prefix: &[u8]) -> Result<Self, SealError> {
        let mut input = Reader::new(prefix);
        let read = Header::decode(&mut input).map_err(SealError::layout)?;
        if read.version != VERSION {
            return Err(SealError::malformed("a file of another version"));
        }
        let named = Named::decode(&mut input).map_err(SealError::layout)?;
        if named.sender != handle(key) {
            return Err(SealError::malformed("a file under another sender"));
        }
        let length = input.at();
        let mut header = [0; HEADER];
        header[..length].copy_from_slice(&prefix[..length]);
        Self::new(bound, key, named.nonce, header, length)
    }

    fn new(
        bound: &Bound,
        key: &Key,
        nonce: [u8; NONCE],
        header: [u8; HEADER],
        length: usize,
    ) -> Result<Self, SealError> {
        let aad = Message::new(FILE, &mut |out| {
            out.raw(bound.digest());
            out.raw(&header[..length]);
        })?;
        Ok(Self {
            cipher: key.aead()?,
            aad,
            nonce,
            header,
            length,
        })
    }

    /// docs/spec/sync/seal.yaml, Streamed
    #[must_use]
    pub fn header(&self) -> &[u8] {
        &self.header[..self.length]
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn chunks(size: u64) -> Result<u32, SealError> {
        u32::try_from(size.div_ceil(Self::CHUNK as u64))
            .map_err(|_| SealError::limit("a sealed file"))
    }

    /// docs/spec/sync/seal.yaml, Streamed
    #[must_use]
    pub fn offset(&self, index: u32) -> u64 {
        self.length as u64 + u64::from(index) * Self::SEALED as u64
    }

    fn nonce(&self, index: u32, last: bool) -> [u8; NONCE] {
        let mut nonce = self.nonce;
        for (byte, counted) in nonce[7..11].iter_mut().zip(index.to_be_bytes()) {
            *byte ^= counted;
        }
        nonce[11] ^= u8::from(last);
        nonce
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn chunk(&self, index: u32, plaintext: &[u8], out: &mut Vec<u8>) -> Result<(), SealError> {
        if plaintext.len() > Self::CHUNK {
            return Err(SealError::limit("a sealed file's chunk"));
        }
        let start = out.len();
        out.extend_from_slice(plaintext);
        out.resize(start + Self::CHUNK, 0);
        self.sealed(self.nonce(index, false), start, out)
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn last(
        &self,
        chunks: u32,
        size: u64,
        content_type: Option<&str>,
        out: &mut Vec<u8>,
    ) -> Result<(), SealError> {
        let mut described = Object::with_capacity(2);
        described.insert(
            "size",
            Value::Int64(i64::try_from(size).map_err(|_| SealError::limit("a sealed file"))?),
        );
        if let Some(content_type) = content_type {
            described.insert("contentType", Value::String(content_type.to_owned()));
        }
        let plaintext = Value::Object(described).encode();
        let start = out.len();
        out.extend_from_slice(&plaintext);
        out.resize(start + padded(plaintext.len()), 0);
        self.sealed(self.nonce(chunks, true), start, out)
    }

    fn sealed(&self, nonce: [u8; NONCE], start: usize, out: &mut Vec<u8>) -> Result<(), SealError> {
        if let Ok(tag) = self.cipher.encrypt_inout_detached(
            &nonce.into(),
            self.aad.bytes(),
            (&mut out[start..]).into(),
        ) {
            out.extend_from_slice(&tag);
            Ok(())
        } else {
            out[start..].zeroize();
            out.truncate(start);
            Err(SealError::limit("a sealed file's chunk"))
        }
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn opened(&self, index: u32, sealed: &[u8], out: &mut Vec<u8>) -> Result<(), SealError> {
        if sealed.len() != Self::SEALED {
            return Err(SealError::malformed("a sealed file's chunk"));
        }
        self.unsealed(self.nonce(index, false), sealed, out)
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn described(
        &self,
        chunks: u32,
        sealed: &[u8],
    ) -> Result<(u64, Option<String>), SealError> {
        let mut out = Vec::new();
        self.unsealed(self.nonce(chunks, true), sealed, &mut out)?;
        let described = Value::read(&mut Reader::new(&out));
        out.zeroize();
        let Ok(Value::Object(described)) = described else {
            return Err(SealError::malformed("a sealed file's description"));
        };
        let size = match described.get("size") {
            Some(Value::Int64(size)) => u64::try_from(*size).ok(),
            _ => None,
        }
        .ok_or_else(|| SealError::malformed("a sealed file's size"))?;
        let content_type = match described.get("contentType") {
            Some(Value::String(content_type)) => Some(content_type.clone()),
            None => None,
            Some(_) => return Err(SealError::malformed("a sealed file's content type")),
        };
        if Self::chunks(size)? != chunks {
            return Err(SealError::forged("a sealed file's size"));
        }
        Ok((size, content_type))
    }

    fn unsealed(
        &self,
        nonce: [u8; NONCE],
        sealed: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<(), SealError> {
        let (body, tag) = sealed
            .split_at_checked(sealed.len().saturating_sub(TAG))
            .filter(|(_, tag)| tag.len() == TAG)
            .ok_or_else(|| SealError::malformed("a sealed file's tag"))?;
        let tag: [u8; TAG] = tag
            .try_into()
            .map_err(|_| SealError::malformed("a sealed file's tag"))?;
        let start = out.len();
        out.extend_from_slice(body);
        if self
            .cipher
            .decrypt_inout_detached(
                &nonce.into(),
                self.aad.bytes(),
                (&mut out[start..]).into(),
                &tag.into(),
            )
            .is_err()
        {
            out[start..].zeroize();
            out.truncate(start);
            return Err(SealError::forged("a sealed file"));
        }
        Ok(())
    }
}
