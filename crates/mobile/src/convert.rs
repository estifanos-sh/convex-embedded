use storage::{CommitOptions, StoreSchema, UploadLease, UploadLeaseWrite};

use crate::{model, BridgeError, BridgeResult};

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

pub(crate) fn commit_options(value: Option<model::CommitOptions>) -> BridgeResult<CommitOptions> {
    let Some(value) = value else {
        return Ok(CommitOptions::default());
    };
    let mut options = CommitOptions::decode(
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

pub(crate) fn upload(value: model::PendingUpload) -> BridgeResult<storage::PendingUpload> {
    let lease = UploadLease::decode(&value.state, value.owner, value.lease_until)
        .ok_or_else(|| BridgeError::Protocol(format!("invalid upload state {}", value.state)))?;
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

pub(crate) fn upload_lease(value: model::UploadLeaseWrite) -> BridgeResult<UploadLeaseWrite> {
    match (
        value.lease.as_str(),
        value.local_storage_id,
        value.lease_until,
    ) {
        ("claimed", local_storage_id, Some(lease_until)) => Ok(UploadLeaseWrite::Claimed {
            local_storage_id,
            owner: value.owner,
            now_ms: value.now_ms,
            lease_until,
        }),
        ("pending", Some(local_storage_id), None) => Ok(UploadLeaseWrite::Pending {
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
