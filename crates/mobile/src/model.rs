use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use storage::{StoreSchema, UploadLease};

use crate::{BridgeError, BridgeResult};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeFieldRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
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
pub(crate) struct MergeChangePageRequest {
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DispositionWrite {
    pub generation: i64,
    pub identity_key: String,
    pub kind: i64,
    pub record_key: Vec<u8>,
    pub migration_id: String,
    pub reason: String,
    pub discard: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IdMapping {
    pub table: String,
    pub local_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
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

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingUpload {
    pub local_storage_id: String,
    pub sha256: String,
    pub size: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lease_until: Option<i64>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Page {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    pub versions: BTreeMap<String, i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_fields_json: Option<String>,
}

/// Serde resolves every schema field on its own, so this is the one schema rule left for the
/// bridge to state: an index that names storage columns names exactly one per field. `crates/node`
/// makes the same check in `to_index`.
pub(crate) fn schema(value: StoreSchema) -> BridgeResult<StoreSchema> {
    for table in &value.tables {
        for index in &table.indexes {
            if index
                .columns
                .as_ref()
                .is_some_and(|columns| columns.len() != index.fields.len())
            {
                return Err(BridgeError::Protocol(format!(
                    "index {} field and storage column counts differ",
                    index.name
                )));
            }
        }
    }
    Ok(value)
}

impl CommitOptions {
    pub(crate) fn decode(value: Option<CommitOptions>) -> BridgeResult<storage::CommitOptions> {
        let Some(value) = value else {
            return Ok(storage::CommitOptions::default());
        };
        let mut options = storage::CommitOptions::decode(
            value.source.as_deref(),
            value.mutation_id,
            value.mutation_name,
            value.mutation_args,
            value.mutation_result,
            value.push_envelope_json,
            value
                .push_envelope_now_ms
                .map(|time| {
                    remote::Number::decode(time).ok_or_else(|| {
                        BridgeError::Protocol(
                            "pushEnvelopeNowMs must be integral milliseconds".to_owned(),
                        )
                    })
                })
                .transpose()?,
            value.mutation_is_fresh.unwrap_or(false),
            value.include_changes.unwrap_or(true),
        )
        .ok_or_else(|| BridgeError::Protocol("invalid exact commit metadata".to_owned()))?;
        options.commit_ts = value.commit_ts.unwrap_or(false);
        options.mutation_result_commit_ts = value.mutation_result_commit_ts.unwrap_or(false);
        if let Some(push) = &mut options.push {
            push.after_images_commit_ts = value.push_after_images_commit_ts.unwrap_or(false);
        }
        Ok(options)
    }
}

impl PendingUpload {
    pub(crate) fn decode(self) -> BridgeResult<storage::PendingUpload> {
        let value = self;
        let lease =
            UploadLease::decode(&value.state, value.owner, value.lease_until).ok_or_else(|| {
                BridgeError::Protocol(format!("invalid upload state {}", value.state))
            })?;
        Ok(storage::PendingUpload {
            local_storage_id: value.local_storage_id,
            sha256: value.sha256,
            size: value.size,
            content_type: value.content_type,
            lease,
            created_time: value.created_time,
            updated_time: value.updated_time,
        })
    }
}

impl UploadLeaseWrite {
    pub(crate) fn decode(self) -> BridgeResult<storage::UploadLeaseWrite> {
        let value = self;
        match (
            value.lease.as_str(),
            value.local_storage_id,
            value.lease_until,
        ) {
            ("claimed", local_storage_id, Some(lease_until)) => {
                Ok(storage::UploadLeaseWrite::Claimed {
                    local_storage_id,
                    owner: value.owner,
                    now_ms: value.now_ms,
                    lease_until,
                })
            }
            ("pending", Some(local_storage_id), None) => Ok(storage::UploadLeaseWrite::Pending {
                local_storage_id,
                owner: value.owner,
                now_ms: value.now_ms,
            }),
            _ => Err(BridgeError::Protocol(format!(
                "invalid upload lease {}",
                value.lease
            ))),
        }
    }
}

impl IdMapping {
    pub(crate) fn encode(value: storage::IdMapping) -> Self {
        IdMapping {
            convex_id: value.convex_id().map(str::to_owned),
            state: value.mapping.as_str().to_owned(),
            table: value.table,
            local_id: value.local_id,
            created_time: value.created_time,
            updated_time: value.updated_time,
        }
    }
}

impl PendingUpload {
    pub(crate) fn encode(value: storage::PendingUpload) -> Self {
        PendingUpload {
            local_storage_id: value.local_storage_id,
            sha256: value.sha256,
            size: value.size,
            content_type: value.content_type,
            state: value.lease.as_str().to_owned(),
            owner: value.lease.owner().map(str::to_owned),
            lease_until: value.lease.lease_until(),
            created_time: value.created_time,
            updated_time: value.updated_time,
        }
    }
}

impl ScheduledJob {
    pub(crate) fn encode(value: storage::ScheduledJob) -> Self {
        ScheduledJob {
            job_id: value.job_id,
            kind: value.kind.as_str().to_owned(),
            name: value.name,
            args: value.args,
            due_time: value.due_time,
            state: value.state.as_str().to_owned(),
            lease_until: value.state.lease_until(),
            created_time: value.created_time,
            updated_time: value.updated_time,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;
    use serde_json::Value;
    use storage::{ColValue, CountSpec, ReadSpec, StoreSchema, WriteBatch};

    use crate::BridgeResult;

    /// Both bindings decode the same files: `crates/node` builds its `Js*` objects from these
    /// payloads and `crates/mobile` deserializes them, so a golden that differs between the two
    /// sides is recorded drift rather than a formatting accident.
    const SCHEMA: &str = include_str!("../../fixtures/schema.json");
    const SCALAR: &str = include_str!("../../fixtures/scalar.json");
    const READ: &str = include_str!("../../fixtures/read.json");
    const WRITE: &str = include_str!("../../fixtures/write.json");

    #[test]
    fn resolves_every_shared_schema_fixture_case_to_its_recorded_golden() {
        compare(SCHEMA, |case| {
            outcome(decode::<StoreSchema>(&case["schema"]).and_then(convert(super::schema)))
        });
    }

    #[test]
    fn resolves_every_shared_scalar_fixture_case_to_its_recorded_golden() {
        compare(SCALAR, |case| outcome(decode::<ColValue>(&case["scalar"])));
    }

    #[test]
    fn resolves_every_shared_read_fixture_case_to_its_recorded_golden() {
        compare(READ, |case| {
            let spec = &case["spec"];
            match case["kind"].as_str().expect("case declares a shape") {
                "read" => outcome(decode::<ReadSpec>(spec)),
                _ => outcome(decode::<CountSpec>(spec)),
            }
        });
    }

    #[test]
    fn resolves_every_shared_write_fixture_case_to_its_recorded_golden() {
        compare(WRITE, |case| outcome(decode::<WriteBatch>(&case["batch"])));
    }

    fn compare(fixture: &str, resolve: impl Fn(&Value) -> (&'static str, String)) {
        let fixture: Value = serde_json::from_str(fixture).expect("fixture parses");
        let cases = fixture["cases"].as_array().expect("fixture declares cases");
        assert!(!cases.is_empty());
        // Every case is compared before anything is asserted: a differential fixture that stops at
        // its first divergence reports one drift and hides the rest.
        let mut drift = Vec::new();
        for case in cases {
            let name = case["name"].as_str().expect("case declares a name");
            let expected = &case["mobile"];
            let (key, actual) = resolve(case);
            if expected[key].as_str() != Some(actual.as_str()) {
                drift.push(format!(
                    "{name}\n  recorded {expected}\n  actual   {{\"{key}\": {actual:?}}}"
                ));
            }
        }
        assert!(drift.is_empty(), "\n{}", drift.join("\n"));
    }

    fn decode<T: DeserializeOwned>(value: &Value) -> Result<T, String> {
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())
    }

    fn convert<T, U>(step: impl Fn(T) -> BridgeResult<U>) -> impl Fn(T) -> Result<U, String> {
        move |value| step(value).map_err(|error| error.to_string())
    }

    fn outcome<T: std::fmt::Debug>(result: Result<T, String>) -> (&'static str, String) {
        match result {
            Ok(value) => ("value", format!("{value:?}")),
            Err(error) => ("error", error),
        }
    }
}

#[cfg(test)]
mod round_trip_tests {
    use serde::de::DeserializeOwned;

    /// The bridge answers a record in the shape it accepts one, so a maximal record — every
    /// optional present, every arm — must come back as itself after crossing the wire both ways.
    fn crossed<T: DeserializeOwned>(value: &impl serde::Serialize) -> T {
        let response = crate::wire::Response::value(value).expect("record serializes");
        serde_json::from_str(&response.json).expect("record deserializes")
    }

    #[test]
    fn every_id_mapping_arm_crosses_the_bridge_whole() {
        for mapping in [
            storage::IdMappingContent::Local,
            storage::IdMappingContent::Mapped {
                convex_id: "records:server".to_owned(),
            },
            storage::IdMappingContent::Deleted { convex_id: None },
            storage::IdMappingContent::Deleted {
                convex_id: Some("records:gone".to_owned()),
            },
        ] {
            let value = storage::IdMapping {
                table: "records".to_owned(),
                local_id: "records|local".to_owned(),
                mapping,
                created_time: 1,
                updated_time: 2,
            };
            let back: storage::IdMapping = crossed(&super::IdMapping::encode(value.clone()));
            assert_eq!(back, value);
        }
    }

    #[test]
    fn every_upload_lease_and_job_state_crosses_the_bridge_whole() {
        for lease in [
            storage::UploadLease::Pending,
            storage::UploadLease::Claimed {
                owner: "runner".to_owned(),
                lease_until: 99,
            },
        ] {
            let value = storage::PendingUpload {
                local_storage_id: "_storage|local".to_owned(),
                sha256: "1".repeat(64),
                size: 1 << 40,
                content_type: Some("image/png".to_owned()),
                lease,
                created_time: 3,
                updated_time: 4,
            };
            let back: super::PendingUpload = crossed(&super::PendingUpload::encode(value.clone()));
            assert_eq!(back.decode().unwrap(), value);
        }
        for state in [
            storage::ScheduledState::Pending,
            storage::ScheduledState::Running { lease_until: 7 },
            storage::ScheduledState::Complete,
            storage::ScheduledState::Canceled,
            storage::ScheduledState::Failed,
        ] {
            let value = storage::ScheduledJob {
                job_id: "_scheduled_functions|local".to_owned(),
                kind: storage::ScheduledFunctionKind::Action,
                name: "tasks:run".to_owned(),
                args: "{\"n\":1}".to_owned(),
                due_time: 100,
                state,
                created_time: 5,
                updated_time: 6,
            };
            let back: storage::ScheduledJob = crossed(&super::ScheduledJob::encode(value.clone()));
            assert_eq!(back, value);
        }
        let metadata = storage::FileMetadata {
            storage_id: "_storage|full".to_owned(),
            sha256: "f".repeat(64),
            size: 1 << 40,
            content_type: Some("text/plain".to_owned()),
            source: Some("upload".to_owned()),
            created_time: 9,
            updated_time: 10,
        };
        let back: storage::FileMetadata = crossed(&metadata);
        assert_eq!(back, metadata);
    }
}

#[cfg(test)]
mod page_tests {
    use super::Page;
    use std::collections::BTreeMap;

    #[test]
    fn empty_page_overlay_is_omitted_from_the_wire_shape() {
        let response = crate::wire::Response::value(&Page {
            text: "[]".to_owned(),
            cursor: None,
            versions: BTreeMap::new(),
            local_fields_json: None,
        })
        .expect("page should serialize");

        assert_eq!(response.json, r#"{"text":"[]","versions":{}}"#);
    }
}
