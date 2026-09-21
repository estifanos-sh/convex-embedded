//! The debug receiver: what the devtools read about dirty heads and remote membership.

use napi::Env;
use napi_derive::napi;
use storage::{DirtyHeadDebug, RowHead, StorageError};

use crate::lane::{Lane, Reply};

#[napi(object)]
pub struct JsDirtyHeadDebug {
    pub table: String,
    pub id: String,
    pub op: String,
    pub first_commit_seq: i64,
    pub updated_commit_seq: i64,
    pub created_time: i64,
    pub updated_time: i64,
    pub server_document_id: Option<String>,
    pub base_projection_hash: Option<String>,
    pub base_root_id: Option<String>,
    pub base_node_id: Option<String>,
    pub logical_clock: f64,
}

#[napi(object)]
pub struct JsRemoteDocDebug {
    pub table: String,
    pub local_document_id: String,
    pub current_rev_id: String,
    pub server_document_id: String,
    pub projection_hash: String,
    pub current_root_id: Option<String>,
    pub current_node_id: Option<String>,
    pub server_base: Option<String>,
    pub logical_clock: f64,
    pub updated_time: i64,
}

#[napi]
pub struct Debug {
    lane: Lane,
}

impl Debug {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl Debug {
    #[napi]
    pub fn heads_read(&self, env: Env) -> napi::Result<Reply<Vec<JsDirtyHeadDebug>>> {
        self.lane.run(env, |store| {
            store
                .probe()
                .dirty_heads()
                .map(|rows| rows.into_iter().map(JsDirtyHeadDebug::encode).collect())
        })
    }

    #[napi]
    pub fn doc_read(
        &self,
        env: Env,
        table: String,
        local_id: String,
    ) -> napi::Result<Reply<Option<JsRemoteDocDebug>>> {
        self.lane.run(env, move |store| {
            store
                .remote()
                .doc()
                .read(&table, &local_id)
                .map(|row| row.map(JsRemoteDocDebug::encode))
        })
    }

    #[napi]
    pub fn cursor_read(
        &self,
        env: Env,
        subscription: String,
    ) -> napi::Result<Reply<Option<String>>> {
        self.lane.run(env, move |store| {
            store.remote().cursor().read(&subscription)
        })
    }

    #[napi]
    pub fn member_read(&self, env: Env, subscription: String) -> napi::Result<Reply<String>> {
        self.lane.run(env, move |store| {
            let members = store.remote().member().list(&subscription)?;
            serde_json::to_string(
                &members
                    .iter()
                    .map(|member| {
                        serde_json::json!({
                            "table": member.table,
                            "serverDocumentId": member.server_document_id,
                        })
                    })
                    .collect::<Vec<_>>(),
            )
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
        })
    }
}

impl JsDirtyHeadDebug {
    pub(crate) fn encode(head: DirtyHeadDebug) -> Self {
        JsDirtyHeadDebug {
            table: head.row.table,
            id: head.row.document_id,
            op: head.op.as_str().to_owned(),
            first_commit_seq: head.first_commit_seq,
            updated_commit_seq: head.updated_commit_seq,
            created_time: head.created_time,
            updated_time: head.updated_time,
            server_document_id: head.server_document_id,
            base_projection_hash: head.base_projection_hash,
            base_root_id: head.base_root_id,
            base_node_id: head.base_node_id,
            logical_clock: head.logical_clock,
        }
    }
}

impl JsRemoteDocDebug {
    pub(crate) fn encode(state: RowHead) -> Self {
        JsRemoteDocDebug {
            table: state.table,
            local_document_id: state.local_document_id,
            current_rev_id: state.current_rev_id,
            server_document_id: state.server_document_id,
            projection_hash: state.projection_hash,
            current_root_id: state.current_root_id,
            current_node_id: state.current_node_id,
            server_base: state.server_base,
            logical_clock: state.logical_clock,
            updated_time: state.updated_time,
        }
    }
}
