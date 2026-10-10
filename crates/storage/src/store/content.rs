//! A file's bytes: streamed into a stage a chunk per commit, published by one small commit, and
//! held per generation and partition until the last hold lets go of them.

use sha2::{Digest as _, Sha256};

use super::{StorageError, Txn};
use crate::keyspace::content::Content;

/// A content a write is streaming in: the hash and size of the pieces so far, the chunks
/// committed, and the bytes of the chunk not yet whole. It lives in the store instance that
/// opened it; an instance that ends leaves only its marker, which the next open collects.
pub(super) struct Stage {
    hash: Sha256,
    size: u64,
    next: u32,
    tail: Vec<u8>,
}

impl Txn<'_> {
    /// The bytes a file chunk holds: the longest value a one-write commit under a chunk's key
    /// fits the log's window with, so every chunk is one frame the log neither splits nor grows
    /// its window for.
    pub(crate) fn chunk_bytes() -> usize {
        lsm::room(crate::keyspace::Keys::chunk_key_len())
    }

    /// Opens a stage: its id minted and marked in one commit, before any chunk exists.
    pub(crate) fn stage_open(&self) -> Result<u64, StorageError> {
        let chunk = Self::chunk_bytes();
        let content = self.atomic(|| self.driver.keys(&mut |keys| keys.stage_open()))?;
        self.store().stages.lock().insert(
            content,
            Stage {
                hash: Sha256::new(),
                size: 0,
                next: 0,
                tail: Vec::with_capacity(chunk),
            },
        );
        Ok(content)
    }

    /// Appends `piece` to the stage `content`: each chunk it completes commits alone.
    pub(crate) fn stage_append(&self, content: u64, mut piece: &[u8]) -> Result<(), StorageError> {
        let chunk = Self::chunk_bytes();
        let mut stages = self.store().stages.lock();
        let stage = stages.get_mut(&content).ok_or(StorageError::Ended)?;
        stage.hash.update(piece);
        stage.size += piece.len() as u64;
        while !piece.is_empty() {
            let taken = (chunk - stage.tail.len()).min(piece.len());
            stage.tail.extend_from_slice(&piece[..taken]);
            piece = &piece[taken..];
            if stage.tail.len() == chunk {
                let (index, tail) = (stage.next, &stage.tail);
                self.atomic(|| {
                    self.driver.keys(&mut |keys| {
                        keys.chunk_write(content, index, tail);
                        Ok(())
                    })
                })?;
                stage.next += 1;
                stage.tail.clear();
            }
        }
        Ok(())
    }

    /// Drops the stage `content` and its chunks. A stage this instance does not hold is already
    /// gone.
    pub(crate) fn stage_discard(&self, content: u64) -> Result<(), StorageError> {
        self.store().stages.lock().remove(&content);
        self.atomic(|| {
            self.driver.keys(&mut |keys| {
                keys.chunks_clear(content);
                keys.stage_close(content);
                Ok(())
            })
        })
    }

    /// The digest and size of what the stage `content` holds so far, which a caller checks against
    /// what it expects before it publishes.
    pub(crate) fn stage_digest(&self, content: u64) -> Result<([u8; 32], u64), StorageError> {
        let stages = self.store().stages.lock();
        let stage = stages.get(&content).ok_or(StorageError::Ended)?;
        Ok((stage.hash.clone().finalize().into(), stage.size))
    }

    /// Publishes the stage `content` inside the caller's commit: its last chunk written and its
    /// bytes named by their digest, or, when another content already holds the same bytes, its
    /// chunks dropped for that one. Answers the digest and size.
    pub(crate) fn stage_publish(&self, content: u64) -> Result<([u8; 32], u64), StorageError> {
        let stage = self
            .store()
            .stages
            .lock()
            .remove(&content)
            .ok_or(StorageError::Ended)?;
        let sha256: [u8; 32] = stage.hash.finalize().into();
        let size = stage.size;
        self.driver.keys(&mut |keys| {
            if keys.content_read(&sha256)?.is_some() {
                keys.chunks_clear(content);
            } else {
                if !stage.tail.is_empty() {
                    keys.chunk_write(content, stage.next, &stage.tail);
                }
                keys.content_write(
                    &sha256,
                    Content {
                        id: content,
                        size,
                        holders: 0,
                    },
                );
            }
            keys.stage_close(content);
            Ok(())
        })?;
        Ok((sha256, size))
    }

    /// Holds the bytes `sha256` names for `storage_id` of `generation`'s partition `identity`;
    /// a hold already there is kept.
    pub(crate) fn file_hold(
        &self,
        generation: i64,
        identity: &str,
        storage_id: &str,
        sha256: &[u8; 32],
    ) -> Result<(), StorageError> {
        let held = self
            .driver
            .keys(&mut |keys| keys.hold_read(generation, identity, storage_id))?;
        match held {
            Some(held) if held == *sha256 => return Ok(()),
            Some(_) => self.file_release(generation, identity, storage_id)?,
            None => {}
        }
        self.driver.keys(&mut |keys| {
            let mut content = keys.content_read(sha256)?.ok_or_else(|| {
                StorageError::Unsatisfiable("a file holds bytes the store does not".to_owned())
            })?;
            content.holders += 1;
            keys.content_write(sha256, content);
            keys.hold_write(generation, identity, storage_id, sha256);
            Ok(())
        })
    }

    /// Lets go of what `storage_id` of `generation`'s partition `identity` holds; the last hold
    /// on some bytes drops them, one range deletion whatever their size.
    pub(crate) fn file_release(
        &self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            let Some(sha256) = keys.hold_read(generation, identity, storage_id)? else {
                return Ok(());
            };
            keys.hold_delete(generation, identity, storage_id);
            if let Some(mut content) = keys.content_read(&sha256)? {
                content.holders = content.holders.saturating_sub(1);
                if content.holders == 0 {
                    keys.content_delete(&sha256);
                    keys.chunks_clear(content.id);
                } else {
                    keys.content_write(&sha256, content);
                }
            }
            Ok(())
        })
    }

    /// Holds `storage_id`'s bytes in the active generation and partition.
    pub(crate) fn file_hold_here(
        &self,
        storage_id: &str,
        sha256: &[u8; 32],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.file_hold(self.driver.generation(), &identity, storage_id, sha256)
    }

    /// Releases `storage_id`'s bytes in the active generation and partition.
    pub(crate) fn file_release_here(&self, storage_id: &str) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.file_release(self.driver.generation(), &identity, storage_id)
    }

    /// The bytes `storage_id` holds in the active generation and partition, read whole: the
    /// whole-buffer reads the binding still makes until it reads a chunk at a time.
    pub(crate) fn file_bytes(&self, storage_id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let identity = self.identity_key.read();
        let generation = self.driver.generation();
        self.driver.keys(&mut |keys| {
            let Some(sha256) = keys.hold_read(generation, &identity, storage_id)? else {
                return Ok(None);
            };
            let Some(content) = keys.content_read(&sha256)? else {
                return Ok(None);
            };
            let mut bytes = Vec::with_capacity(usize::try_from(content.size).unwrap_or(0));
            let mut index = 0u32;
            while keys.chunk_read(content.id, index, &mut |chunk| {
                bytes.extend_from_slice(chunk);
            })? {
                index += 1;
            }
            Ok(Some(bytes))
        })
    }

    /// Stages `bytes` whole, a chunk per commit, for the caller to publish: the whole-buffer
    /// writes the binding still makes, through the one write path.
    pub(crate) fn stage_bytes(&self, bytes: &[u8]) -> Result<u64, StorageError> {
        let content = self.stage_open()?;
        if let Err(error) = self.stage_append(content, bytes) {
            self.stage_discard(content)?;
            return Err(error);
        }
        Ok(content)
    }

    /// Collects every stage a store instance that ended left, a stage per commit.
    pub(crate) fn stages_collect(&self) -> Result<(), StorageError> {
        let stages = self.driver.keys(&mut |keys| keys.stages())?;
        for content in stages {
            self.atomic(|| {
                self.driver.keys(&mut |keys| {
                    keys.chunks_clear(content);
                    keys.stage_close(content);
                    Ok(())
                })
            })?;
        }
        Ok(())
    }

    /// Releases every hold of `generation`, a step's bytes of them at a time; answers how many
    /// it released and whether any remain.
    pub(crate) fn holds_release_step(
        &self,
        generation: i64,
    ) -> Result<(usize, bool), StorageError> {
        let budget = self.driver.step_bytes();
        let page = self
            .driver
            .keys(&mut |keys| keys.holds_page(generation, None, budget))?;
        let count = page.len();
        for (identity, storage_id) in &page {
            self.file_release(generation, identity, storage_id)?;
        }
        Ok((count, count > 0))
    }

    /// Releases every hold `identity` has in every generation: a reset partition keeps no bytes.
    pub(crate) fn holds_release_identity(&self, identity: &str) -> Result<(), StorageError> {
        let budget = self.driver.step_bytes();
        let generations = self.driver.keys(&mut |keys| keys.hold_generations())?;
        for generation in generations {
            loop {
                let page = self
                    .driver
                    .keys(&mut |keys| keys.holds_page(generation, Some(identity), budget))?;
                if page.is_empty() {
                    break;
                }
                for (_, storage_id) in &page {
                    self.file_release(generation, identity, storage_id)?;
                }
            }
        }
        Ok(())
    }
}

/// A lowercase hex digest as its 32 bytes.
pub(crate) fn sha256_hex_decode(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (at, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
        let digit = |byte: u8| match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            _ => None,
        };
        out[at] = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(out)
}
