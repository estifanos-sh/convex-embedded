use base64::Engine as _;

use super::scoped;
use crate::arena::Arenas;
use crate::store::{FileMetadata, FileStoreInput, StorageError};

/// The bytes one digest names: their content id, size, and the bytes a chunk holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileBody {
    pub content: u64,
    pub size: u64,
    pub chunk: usize,
}
use crate::types::Walk;

scoped! { File }

/// The bytes `out` holds before a chunk [`File::read_chunk`] reads in place: the record's nonce
/// lands there while it is opened.
pub const CHUNK_ROOM: usize = crate::arena::ROOM;

impl File<'_> {
    pub fn read(&self, storage_id: &str) -> Result<Option<FileMetadata>, StorageError> {
        self.store.snapshot(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.file_read(&identity, storage_id))
        })
    }

    /// The files `page` walks.
    pub fn page(&self, page: &Walk<'_>) -> Result<Vec<FileMetadata>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.file_page(&identity, page))
        })
    }

    /// The bytes the hex digest `sha256` names: their content id, size, and the bytes a chunk
    /// holds; `None` when the store holds none.
    pub fn body(&self, sha256: &str) -> Result<Option<FileBody>, StorageError> {
        let Some(sha256) = value::Hex::array::<32>(sha256) else {
            return Ok(None);
        };
        self.store.read(|txn| {
            let chunk = crate::store::Txn::chunk_bytes();
            let content = txn.driver.keys(&mut |keys| keys.content_read(&sha256))?;
            Ok(content.map(|content| FileBody {
                content: content.id,
                size: content.size,
                chunk,
            }))
        })
    }

    /// Appends chunk `index` of `content` to `out`, read in place once its record's tag
    /// holds, after `head` has written what goes before it for its length, at least
    /// [`CHUNK_ROOM`] bytes; `false` once the bytes are gone: a body read across calls whose file
    /// was deleted between them reads as absent.
    pub fn read_chunk(
        &self,
        content: u64,
        index: u32,
        out: &mut Vec<u8>,
        head: &mut dyn FnMut(&mut Vec<u8>, usize),
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let Some((arena, at, len)) = Self::record(txn, content, index)? else {
                return Ok(false);
            };
            head(out, usize::try_from(len).unwrap_or(usize::MAX));
            txn.driver
                .arenas()
                .read_into(arena, at, len, out)
                .map_err(|error| txn.driver.failed(error))?;
            Ok(true)
        })
    }

    /// Where chunk `index` of `content` lies: its arena, its record's offset and its length.
    fn record(
        txn: &crate::store::Txn<'_>,
        content: u64,
        index: u32,
    ) -> Result<Option<(u8, u64, u64)>, StorageError> {
        let Some(body) = txn.driver.keys(&mut |keys| keys.body_read(content))? else {
            return Ok(None);
        };
        Ok(body
            .runs
            .at(index)
            .map(|at| (body.arena, at, Arenas::chunk(body.size, index))))
    }

    /// Stores the file whose bytes `stage` holds: one commit publishes them with the file's
    /// metadata, id mapping, pending upload and hold. A digest other than the one `input`
    /// expects refuses the file and drops the stage.
    pub fn write(&self, stage: u64, input: FileStoreInput) -> Result<FileMetadata, StorageError> {
        self.stored(stage, input, true)
    }

    /// [`Self::write`] with no upload, which the first call naming the file writes
    /// (docs/spec/fields/sealed.yaml, Attached).
    pub fn keep(&self, stage: u64, input: FileStoreInput) -> Result<FileMetadata, StorageError> {
        self.stored(stage, input, false)
    }

    /// Whether the file this device stored as `storage_id` waits for a call to name it.
    pub fn unnamed(&self, storage_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.file_unnamed(storage_id))
    }

    /// Writes the upload of the unnamed file `storage_id`, which a call names plain; answers
    /// whether it was unnamed.
    pub fn name(&self, storage_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                if !txn.file_unnamed(storage_id)? {
                    return Ok(false);
                }
                let identity = txn.identity_key.read();
                let metadata = txn
                    .driver
                    .keys(&mut |keys| keys.file_read(&identity, storage_id))?;
                drop(identity);
                match metadata {
                    Some(metadata) => txn.file_upload(&metadata).map(|()| true),
                    None => Ok(false),
                }
            })
        })
    }

    /// Refiles the unnamed file `storage_id` under the envelope `stage` holds, sealed from its
    /// bytes, and writes its upload, in one commit; a file named since is refused and the stage
    /// dropped.
    pub fn seal(&self, storage_id: &str, stage: u64) -> Result<FileMetadata, StorageError> {
        self.store.read(|txn| {
            let sealed = txn.atomic(|| {
                if !txn.file_unnamed(storage_id)? {
                    return Err(StorageError::InvalidArgument(format!(
                        "file {storage_id} was named before it was sealed"
                    )));
                }
                let identity = txn.identity_key.read();
                let metadata = txn
                    .driver
                    .keys(&mut |keys| keys.file_read(&identity, storage_id))?;
                drop(identity);
                let metadata = metadata.ok_or(StorageError::Ended)?;
                txn.file_reseal(stage, &metadata)
            });
            match sealed {
                Ok(sealed) => {
                    txn.stage_forget(stage);
                    Ok(sealed)
                }
                Err(error) => {
                    txn.stage_discard(stage);
                    Err(error)
                }
            }
        })
    }

    /// The first row a held page names the deployment's file `file` in.
    pub fn holder(&self, file: &str) -> Result<Option<crate::RemoteMember>, StorageError> {
        self.store.read(|txn| txn.file_holder(file))
    }

    fn stored(
        &self,
        stage: u64,
        input: FileStoreInput,
        named: bool,
    ) -> Result<FileMetadata, StorageError> {
        self.store.read(|txn| {
            let (sha256, size) = txn.stage_digest(stage)?;
            let size = i64::try_from(size).map_err(|_| {
                StorageError::InvalidArgument("the file is too large to size".to_owned())
            })?;
            if let Some(expected) = &input.sha256 {
                let actual = base64::engine::general_purpose::STANDARD.encode(sha256);
                if *expected != actual {
                    txn.stage_discard(stage);
                    return Err(StorageError::InvalidArgument(format!(
                        "Sha256 mismatch. Expected: {expected} Actual: {actual}"
                    )));
                }
            }
            let FileStoreInput {
                storage_id,
                content_type,
                source,
                sha256: _,
                created_time,
                updated_time,
            } = input;
            let metadata = FileMetadata {
                storage_id,
                sha256: value::Hex::encode(&sha256),
                size,
                content_type,
                source,
                created_time,
                updated_time,
            };
            txn.atomic(|| {
                if named {
                    txn.file_store(stage, &metadata)
                } else {
                    txn.file_keep(stage, &metadata)
                }
            })?;
            txn.stage_forget(stage);
            Ok(metadata)
        })
    }
}
