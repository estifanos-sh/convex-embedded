//! The binding's crate-private converters, reachable from `tests/` only through the `testkit`
//! feature.

use napi::bindgen_prelude::Uint8Array;
use remote::{RemoteError, RemoteTick};
use storage::{
    ColValue, CommitResult, CountSpec, MergeFieldManifest, MergeMaterialization, ReadSpec,
    StoreSchema, WriteBatch,
};

use crate::batch::{JsCommitResult, JsCountSpec, JsReadSpec, JsScalar, JsWriteBatch};
use crate::merge::{JsMergeManifest, JsMergeMaterialization};
use crate::remote::JsRemoteTick;
use crate::schema::JsSchema;

pub type Job = Box<dyn FnOnce(&storage::EmbeddedStore) + Send>;

/// A napi object decoded into the storage value it carries.
pub trait Decode {
    type Value;

    fn decode(self) -> napi::Result<Self::Value>;
}

impl Decode for JsScalar {
    type Value = ColValue;

    fn decode(self) -> napi::Result<ColValue> {
        JsScalar::decode(self)
    }
}

impl Decode for JsReadSpec {
    type Value = ReadSpec;

    fn decode(self) -> napi::Result<ReadSpec> {
        JsReadSpec::decode(self)
    }
}

impl Decode for JsCountSpec {
    type Value = CountSpec;

    fn decode(self) -> napi::Result<CountSpec> {
        JsCountSpec::decode(self)
    }
}

impl Decode for JsWriteBatch {
    type Value = WriteBatch;

    fn decode(self) -> napi::Result<WriteBatch> {
        JsWriteBatch::decode(self)
    }
}

impl Decode for JsSchema {
    type Value = StoreSchema;

    fn decode(self) -> napi::Result<StoreSchema> {
        JsSchema::decode(self)
    }
}

#[must_use]
pub fn commit_result(result: CommitResult, include_changes: bool) -> JsCommitResult {
    JsCommitResult::encode(result, include_changes)
}

#[must_use]
pub fn merge_manifest(value: MergeFieldManifest) -> JsMergeManifest {
    JsMergeManifest::encode(value)
}

#[must_use]
pub fn merge_materialization(value: MergeMaterialization) -> JsMergeMaterialization {
    JsMergeMaterialization::encode(value)
}

pub fn col_keys(bytes: &Uint8Array) -> napi::Result<Vec<Vec<u8>>> {
    crate::batch::decode_encoded_col_keys(bytes)
}

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn lane_store(jobs: std::sync::mpsc::Sender<Job>) -> Box<dyn remote::RemoteStore + Send> {
    Box::new(crate::remote::LaneStore::new(jobs))
}

#[must_use]
pub fn remote_error(error: RemoteError) -> napi::Error {
    crate::remote::remote_error(error)
}

#[must_use]
pub fn remote_tick(tick: RemoteTick) -> JsRemoteTick {
    JsRemoteTick::encode(tick)
}
