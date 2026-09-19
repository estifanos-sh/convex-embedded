use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeFieldRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeCheckpointRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub epoch: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeEffectRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub effect_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeEffectPageRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub epoch: i64,
    pub cursor: Option<MergeEffectCursor>,
    pub limit: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeRefusalRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub id: storage::MergeToken,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeFieldPageRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub limit: usize,
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeEffectCursor {
    pub created_time: i64,
    pub effect_id: String,
    pub cursor: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IdMapping {
    pub table: String,
    pub local_id: String,
    pub convex_id: Option<String>,
    pub state: String,
    pub created_time: i64,
    pub updated_time: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommitOptions {
    pub commit_ts: Option<bool>,
    pub source: Option<String>,
    pub mutation_id: Option<String>,
    pub mutation_name: Option<String>,
    pub mutation_args: Option<String>,
    pub mutation_result: Option<String>,
    pub mutation_result_commit_ts: Option<bool>,
    pub push_envelope_json: Option<String>,
    pub push_envelope_now_ms: Option<f64>,
    pub push_after_images_commit_ts: Option<bool>,
    pub mutation_is_fresh: Option<bool>,
    pub include_changes: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MutationCall {
    pub args: String,
    pub mutation_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResultEntry {
    pub key: String,
    pub function: String,
    pub args: String,
    pub schema_hash: String,
    pub module_hash: String,
    pub skeleton: Vec<u8>,
    pub paths: Vec<u8>,
    pub skeleton_hash: String,
    pub clock: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileMetadata {
    pub storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub source: Option<String>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct FileStore {
    pub bytes: Vec<u8>,
    pub metadata: FileMetadata,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingUpload {
    pub local_storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub state: String,
    pub owner: Option<String>,
    pub lease_until: Option<i64>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UploadLeaseWrite {
    pub lease: String,
    pub local_storage_id: Option<String>,
    pub owner: String,
    pub now_ms: i64,
    pub lease_until: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScheduledJob {
    pub job_id: String,
    pub kind: String,
    pub name: String,
    pub args: String,
    pub due_time: i64,
    pub state: String,
    pub lease_until: Option<i64>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Page {
    pub text: String,
    pub cursor: Option<String>,
    pub versions: BTreeMap<String, i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_fields_json: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::Page;
    use std::collections::BTreeMap;

    #[test]
    fn empty_page_overlay_is_omitted_from_the_wire_shape() {
        let value = serde_json::to_value(Page {
            text: "[]".to_owned(),
            cursor: None,
            versions: BTreeMap::new(),
            local_fields_json: None,
        })
        .expect("page should serialize");

        assert!(value.get("localFieldsJson").is_none());
    }
}
