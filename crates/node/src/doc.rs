//! The document receiver: point reads, pages, counts, and the one-document commit.

use napi::bindgen_prelude::Uint8Array;
use napi::Env;
use napi_derive::napi;
use storage::{ColValue, DocWrite, Page, RowKey, StorageError, WriteBatch};

use crate::batch::{commit_options, decode_encoded_col_keys, JsCountSpec, JsReadSpec};
use crate::lane::{Lane, Reply};

/// One scan page as a single JSON text (see `storage::Page`): one string crossing and one
/// `JSON.parse` per page instead of one per document.
#[napi(object)]
pub struct JsPage {
    pub text: String,
    /// `null` when the scan is exhausted.
    pub cursor: Option<String>,
    /// Sidecar per-row adoption version (`localId -> pull seq`) for §11 D1 read-set capture; empty
    /// for key pages. Absent id => version `0`.
    pub versions: std::collections::HashMap<String, i64>,
    /// JSON object keyed by local row id, then local field name.
    pub local_fields_json: Option<String>,
}

#[napi]
pub struct Doc {
    pub(crate) lane: Lane,
}

/// The one-document fast path: encoded column keys, no change list, and only the commit
/// sequence back.
#[napi(object)]
pub struct JsDocCommit {
    pub table: String,
    pub id: String,
    pub data: String,
    pub encoded_cols: Uint8Array,
    pub creation_time: f64,
    pub source: Option<String>,
    pub mutation_id: Option<String>,
    pub mutation_name: Option<String>,
    pub mutation_args: Option<String>,
    pub mutation_result: Option<String>,
    pub fresh: Option<bool>,
    pub data_only: Option<bool>,
    pub mutation_is_fresh: Option<bool>,
}

#[napi]
impl Doc {
    #[napi]
    pub fn read(
        &self,
        env: Env,
        table: String,
        id: String,
        merge: Option<Vec<String>>,
    ) -> napi::Result<Reply<Option<String>>> {
        self.lane.run(env, move |store| {
            store.doc().read_fields(&table, &id, merge.as_deref())
        })
    }

    #[napi]
    pub fn local_fields_read(
        &self,
        env: Env,
        table: String,
        id: String,
    ) -> napi::Result<Reply<String>> {
        self.lane.run(env, move |store| {
            serde_json::to_string(&store.doc().local_fields().read(&table, &id)?).map_err(|error| {
                StorageError::Decode {
                    expected: "device fields JSON",
                    index: 0,
                    got: error.to_string(),
                }
            })
        })
    }

    #[napi]
    pub fn version_read(
        &self,
        env: Env,
        table: String,
        id: String,
    ) -> napi::Result<Reply<Option<i64>>> {
        self.lane
            .run(env, move |store| store.doc().version().read(&table, &id))
    }

    #[napi]
    pub fn page_read(&self, env: Env, spec: JsReadSpec) -> napi::Result<Reply<JsPage>> {
        let spec = spec.decode()?;
        self.lane.run(env, move |store| {
            store.doc().page().read(&spec).and_then(JsPage::encode)
        })
    }

    #[napi]
    pub fn keys_read(&self, env: Env, spec: JsReadSpec) -> napi::Result<Reply<JsPage>> {
        let spec = spec.decode()?;
        self.lane.run(env, move |store| {
            store.doc().keys().read(&spec).and_then(JsPage::encode)
        })
    }

    #[napi]
    pub fn count_read(&self, env: Env, spec: JsCountSpec) -> napi::Result<Reply<Option<i64>>> {
        let spec = spec.decode()?;
        self.lane
            .run(env, move |store| store.doc().count().read(&spec))
    }

    #[napi]
    pub fn base_read(
        &self,
        env: Env,
        table: String,
        id: String,
    ) -> napi::Result<Reply<Option<String>>> {
        self.lane.run(env, move |store| {
            store
                .remote()
                .doc()
                .read(&table, &id)
                .map(|head| head.and_then(|state| state.server_row))
        })
    }

    #[napi]
    pub fn commit(&self, env: Env, commit: JsDocCommit) -> napi::Result<Reply<i64>> {
        let cols = decode_encoded_col_keys(&commit.encoded_cols)?
            .iter()
            .map(|key| {
                ColValue::decode_key(key)
                    .map(|value| (String::new(), value))
                    .ok_or_else(|| napi::Error::from_reason("encoded column key is invalid"))
            })
            .collect::<napi::Result<Vec<_>>>()?;
        let options = commit_options(
            commit.source.as_deref(),
            commit.mutation_id,
            commit.mutation_name,
            commit.mutation_args,
            commit.mutation_result,
            None,
            None,
            commit.mutation_is_fresh,
            Some(false),
        )?;
        let row = RowKey {
            table: commit.table.clone(),
            document_id: commit.id.clone(),
        };
        let batch = WriteBatch {
            doc_writes: vec![DocWrite {
                table: commit.table,
                id: commit.id,
                data: commit.data,
                cols,
                creation_time: commit.creation_time,
            }],
            fresh_ids: commit
                .fresh
                .unwrap_or(false)
                .then(|| row.clone())
                .into_iter()
                .collect(),
            data_only_ids: commit
                .data_only
                .unwrap_or(false)
                .then_some(row)
                .into_iter()
                .collect(),
            ..WriteBatch::default()
        };
        self.lane.run(env, move |store| {
            store
                .doc()
                .commit(batch, &options)
                .map(|result| result.commit_seq)
        })
    }
}

impl JsPage {
    pub(crate) fn encode(page: Page) -> Result<Self, StorageError> {
        Ok(JsPage {
            text: page.text,
            cursor: page.cursor,
            versions: page.versions.into_iter().collect(),
            local_fields_json: (!page.local_fields.is_empty())
                .then(|| serde_json::to_string(&page.local_fields))
                .transpose()
                .map_err(|error| StorageError::Decode {
                    expected: "device fields JSON",
                    index: 0,
                    got: error.to_string(),
                })?,
        })
    }
}
