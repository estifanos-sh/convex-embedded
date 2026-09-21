//! The file receiver: stored file bytes and metadata.

use napi::bindgen_prelude::Uint8Array;
use napi::Env;
use napi_derive::napi;
use storage::{FileMetadata, FileStore};

use crate::lane::{Lane, Reply};

#[napi(object)]
pub struct JsFileMetadata {
    pub storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub source: Option<String>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[napi(object)]
pub struct JsFileStore {
    pub bytes: Uint8Array,
    pub metadata: JsFileMetadata,
}

#[napi]
pub struct File {
    lane: Lane,
}

impl File {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl File {
    #[napi]
    pub fn write(&self, env: Env, input: JsFileStore) -> napi::Result<Reply<()>> {
        let input = input.decode();
        self.lane.run(env, move |store| store.file().write(&input))
    }

    #[napi]
    pub fn meta_write(&self, env: Env, metadata: JsFileMetadata) -> napi::Result<Reply<()>> {
        let metadata = metadata.decode();
        self.lane
            .run(env, move |store| store.file().meta().write(&metadata))
    }

    #[napi]
    pub fn read(
        &self,
        env: Env,
        storage_id: String,
    ) -> napi::Result<Reply<Option<JsFileMetadata>>> {
        self.lane.run(env, move |store| {
            store
                .file()
                .read(&storage_id)
                .map(|metadata| metadata.map(JsFileMetadata::encode))
        })
    }

    #[napi]
    pub fn delete(&self, env: Env, storage_id: String) -> napi::Result<Reply<()>> {
        self.lane
            .run(env, move |store| store.file().delete(&storage_id))
    }
}

impl JsFileMetadata {
    pub(crate) fn decode(self) -> FileMetadata {
        FileMetadata {
            storage_id: self.storage_id,
            sha256: self.sha256,
            size: self.size,
            content_type: self.content_type,
            source: self.source,
            created_time: self.created_time,
            updated_time: self.updated_time,
        }
    }
}

impl JsFileStore {
    pub(crate) fn decode(self) -> FileStore {
        FileStore {
            bytes: self.bytes.to_vec(),
            metadata: JsFileMetadata::decode(self.metadata),
        }
    }
}

impl JsFileMetadata {
    pub(crate) fn encode(metadata: FileMetadata) -> Self {
        JsFileMetadata {
            storage_id: metadata.storage_id,
            sha256: metadata.sha256,
            size: metadata.size,
            content_type: metadata.content_type,
            source: metadata.source,
            created_time: metadata.created_time,
            updated_time: metadata.updated_time,
        }
    }
}
