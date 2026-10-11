//! A file's bytes, kept once whatever holds them, in frozen tables outside every generation:
//!
//! - contents: `[FileContents][sha256]` → the content id its bytes lie under, their size, and
//!   how many holds name it;
//! - chunks: `[FileChunks][content][index]` → the bytes, `CHUNK` a chunk but the last;
//! - stages: `[FileStages][content]` → empty, for a content a write is still streaming in, which
//!   no content entry names yet;
//! - holds: `[FileHolds][generation][identity][storage id]` → the sha256 of the bytes a file of
//!   that generation and partition keeps;
//! - the bootstrap key `next_content` → the next content id, never reused.
//!
//! A content entry's holder count is exactly the holds naming it, and its chunks exist only while
//! its stage marker or its entry does, never both.

use super::key::Key;
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;

pub(crate) const NEXT_CONTENT_KEY: &str = "next_content";

/// What one content entry holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Content {
    pub(crate) id: u64,
    pub(crate) size: u64,
    pub(crate) holders: u64,
}

#[cold]
#[inline(never)]
fn invalid(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "an invalid stored value".to_owned(),
    }
}

impl Content {
    fn encode(self) -> Vec<u8> {
        Record::default()
            .int(self.id.cast_signed())
            .int(self.size.cast_signed())
            .int(self.holders.cast_signed())
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        Ok(Self {
            id: values.int()?.cast_unsigned(),
            size: values.int()?.cast_unsigned(),
            holders: values.int()?.cast_unsigned(),
        })
    }
}

impl Keys<'_> {
    fn content_key(&self, sha256: &[u8; 32]) -> Vec<u8> {
        self.table(Table::FileContents).fixed(sha256).into_bytes()
    }

    fn chunks_key(&self, content: u64) -> Key {
        self.table(Table::FileChunks).fixed(&content.to_be_bytes())
    }

    fn chunk_key(&self, content: u64, index: u32) -> Vec<u8> {
        self.chunks_key(content)
            .fixed(&index.to_be_bytes())
            .into_bytes()
    }

    fn stage_key(&self, content: u64) -> Vec<u8> {
        self.table(Table::FileStages)
            .fixed(&content.to_be_bytes())
            .into_bytes()
    }

    fn hold_key(
        &self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .table(Table::FileHolds)
            .int(generation)
            .ordinal(self.ordinal(Kind::Identity, identity)?)
            .text(storage_id)
            .into_bytes())
    }

    /// The length of a chunk's key: every chunk key has it.
    pub(crate) fn chunk_key_len() -> usize {
        Self::table_at(Table::FileChunks, 0)
            .fixed(&0u64.to_be_bytes())
            .fixed(&0u32.to_be_bytes())
            .as_bytes()
            .len()
    }

    pub(crate) fn content_read(
        &mut self,
        sha256: &[u8; 32],
    ) -> Result<Option<Content>, StorageError> {
        let key = self.content_key(sha256);
        let mut content = None;
        self.read_with(&key, &mut |bytes| content = Some(Content::decode(bytes)))?;
        content.transpose()
    }

    pub(crate) fn content_write(&mut self, sha256: &[u8; 32], content: Content) {
        let key = self.content_key(sha256);
        self.write(key, content.encode());
    }

    pub(crate) fn content_delete(&mut self, sha256: &[u8; 32]) {
        let key = self.content_key(sha256);
        self.delete(key);
    }

    /// Mints the next content id and marks it a stage, in the same commit.
    pub(crate) fn stage_open(&mut self) -> Result<u64, StorageError> {
        let next = self
            .bootstrap_read(NEXT_CONTENT_KEY)?
            .map(|bytes| {
                <[u8; 8]>::try_from(bytes.as_slice())
                    .map(u64::from_be_bytes)
                    .map_err(|_| invalid("next content id"))
            })
            .transpose()?
            .unwrap_or(1);
        self.bootstrap_write(NEXT_CONTENT_KEY, &(next + 1).to_be_bytes());
        self.stage_write(next);
        Ok(next)
    }

    pub(crate) fn stage_write(&mut self, content: u64) {
        let key = self.stage_key(content);
        self.write(key, Vec::new());
    }

    pub(crate) fn stage_close(&mut self, content: u64) {
        let key = self.stage_key(content);
        self.delete(key);
    }

    /// Every content a stage marker names: what store instances that ended were streaming in.
    pub(crate) fn stages(&mut self) -> Result<Vec<u64>, StorageError> {
        let prefix = self.table(Table::FileStages);
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                let id =
                    <[u8; 8]>::try_from(fields.fixed(8)?).map_err(|_| invalid("a stage id"))?;
                out.push(u64::from_be_bytes(id));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn chunk_write(&mut self, content: u64, index: u32, bytes: &[u8]) {
        let key = self.chunk_key(content, index);
        self.write(key, bytes.to_vec());
    }

    /// Hands chunk `index` of `content` to `visit`, borrowed where the engine keeps it; answers
    /// whether it exists. A file's chunks are read once and in order, so the engine's cache
    /// passes them by.
    pub(crate) fn chunk_read(
        &mut self,
        content: u64,
        index: u32,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, StorageError> {
        let key = self.chunk_key(content, index);
        self.read_as(&key, lsm::Admit::Pass, visit)
    }

    /// Drops every chunk of `content`: one range deletion, whatever its size.
    pub(crate) fn chunks_clear(&mut self, content: u64) {
        let prefix = self.chunks_key(content);
        self.clear(&prefix);
    }

    pub(crate) fn hold_read(
        &mut self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<Option<[u8; 32]>, StorageError> {
        let key = self.hold_key(generation, identity, storage_id);
        let mut held = None;
        self.read_with(&key?, &mut |bytes| held = Some(<[u8; 32]>::try_from(bytes)))?;
        held.transpose().map_err(|_| invalid("a file hold"))
    }

    pub(crate) fn hold_write(
        &mut self,
        generation: i64,
        identity: &str,
        storage_id: &str,
        sha256: &[u8; 32],
    ) -> Result<(), StorageError> {
        let key = self.hold_key(generation, identity, storage_id);
        self.write(key?, sha256.to_vec());
        Ok(())
    }

    pub(crate) fn hold_delete(
        &mut self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.hold_key(generation, identity, storage_id);
        self.delete(key?);
        Ok(())
    }

    /// The first holds under `generation`, and `identity` when it names one, up to `bytes` worth
    /// of them and at least one when any remains, each as its identity and storage id.
    pub(crate) fn holds_page(
        &mut self,
        generation: i64,
        identity: Option<&str>,
        bytes: usize,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut prefix = self.table(Table::FileHolds).int(generation);
        if let Some(identity) = identity {
            prefix = prefix.ordinal(self.ordinal(Kind::Identity, identity)?);
        }
        let named = identity.map(str::to_owned);
        let keys = &*self;
        let mut out = Vec::new();
        let mut held = 0usize;
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let identity = match &named {
                    Some(identity) => identity.clone(),
                    None => keys.identity_of(&mut fields)?,
                };
                let storage_id = fields.text()?;
                held = held.saturating_add(identity.len() + storage_id.len() + value.len());
                out.push((identity, storage_id));
                Ok(held < bytes)
            },
        )?;
        Ok(out)
    }

    /// Every generation some hold is under.
    pub(crate) fn hold_generations(&mut self) -> Result<Vec<i64>, StorageError> {
        let table = self.table(Table::FileHolds);
        let mut out: Vec<i64> = Vec::new();
        loop {
            let after = out
                .last()
                .map(|generation| table.clone().int(*generation).end());
            let mut next = None;
            self.range(
                &table,
                after.as_deref(),
                lsm::Order::Asc,
                1,
                &mut |mut fields, _| {
                    next = Some(fields.int()?);
                    Ok(false)
                },
            )?;
            match next {
                Some(generation) => out.push(generation),
                None => return Ok(out),
            }
        }
    }
}
