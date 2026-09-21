#![allow(clippy::wildcard_imports)]

use super::*;

pub(super) fn validate_table_commit_source(
    table: &TableDef,
    options: &CommitOptions,
) -> Result<(), StorageError> {
    let valid = match table.placement {
        TablePlacement::Replicated => !options.is_device(),
        TablePlacement::Device => options.is_device(),
    };
    if valid {
        Ok(())
    } else {
        Err(StorageError::Unsatisfiable(format!(
            "{:?} commit cannot write {:?} table {}",
            options.source, table.placement, table.name
        )))
    }
}

pub(super) fn require_doc_base_columns(
    table: &str,
    columns: &FxHashSet<String>,
) -> Result<(), StorageError> {
    for expected in ["id", "identity_key", "creation_time_ms", "data"] {
        if !columns.contains(expected) {
            return Err(StorageError::IncompatibleStore(format!(
                "the physical table for {table} is missing column {expected}; the store was preserved"
            )));
        }
    }
    Ok(())
}

pub(super) fn expected_doc_indexes(table: &TableDef) -> FxHashMap<String, Vec<String>> {
    let mut indexes = FxHashMap::default();
    indexes.insert(
        "by_id".to_owned(),
        vec!["identity_key".to_owned(), "id".to_owned()],
    );
    for index in &table.indexes {
        let columns = index.columns.as_ref().unwrap_or(&index.fields);
        if is_built_in_index(&index.name, columns) {
            continue;
        }
        let mut physical = vec!["identity_key".to_owned()];
        physical.extend(physical_index_columns(columns));
        indexes.insert(index.name.to_ascii_lowercase(), physical);
    }
    indexes
}

pub(super) fn validate_replicated_doc_data(
    table: &TableDef,
    data: &str,
) -> Result<(), StorageError> {
    if table.placement != TablePlacement::Replicated || table.local_fields.is_empty() {
        return Ok(());
    }
    let data = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(data).map_err(
        |error| StorageError::Decode {
            expected: "replicated document JSON object",
            index: 0,
            got: error.to_string(),
        },
    )?;
    if let Some(field) = table
        .local_fields
        .iter()
        .find(|field| data.contains_key(&field.field))
    {
        return Err(StorageError::Unsatisfiable(format!(
            "replicated document write contains device-only field {}.{}",
            table.name, field.field
        )));
    }
    Ok(())
}

pub(super) fn validate_store_schema(schema: &StoreSchema) -> Result<(), StorageError> {
    if schema.hash.len() != 64 || !schema.hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(StorageError::Unsatisfiable(
            "store schema hash must be a 64-character hexadecimal SHA-256 digest".to_owned(),
        ));
    }
    let mut tables = FxHashSet::default();
    for table in &schema.tables {
        Ident::decode(&table.name)?;
        if !tables.insert(table.name.as_str()) {
            return Err(StorageError::Unsatisfiable(format!(
                "duplicate table definition {}",
                table.name
            )));
        }
        let mut columns = FxHashSet::default();
        for column in &table.columns {
            Ident::decode(&column.name)?;
            if sql::documents::RESERVED.contains(&column.name.as_str()) {
                return Err(StorageError::ReservedColumn(column.name.clone()));
            }
            if !columns.insert(column.name.as_str()) {
                return Err(StorageError::Unsatisfiable(format!(
                    "duplicate column definition {}.{}",
                    table.name, column.name
                )));
            }
        }
        let mut merge_fields = FxHashSet::default();
        for field in &table.merge_fields {
            if field.field.is_empty() || !merge_fields.insert(field.field.as_str()) {
                return Err(StorageError::Unsatisfiable(format!(
                    "invalid or duplicate merge field definition {}.{}",
                    table.name, field.field
                )));
            }
        }
        let mut local_fields = FxHashSet::default();
        for field in &table.local_fields {
            if table.placement != TablePlacement::Replicated
                || field.field.is_empty()
                || !local_fields.insert(field.field.as_str())
                || merge_fields.contains(field.field.as_str())
            {
                return Err(StorageError::Unsatisfiable(format!(
                    "invalid, duplicate, or conflicting device field definition {}.{}",
                    table.name, field.field
                )));
            }
        }
        if table.placement == TablePlacement::Device
            && (!table.merge_fields.is_empty() || !table.local_fields.is_empty())
        {
            return Err(StorageError::Unsatisfiable(format!(
                "device table {} cannot declare replicated merge or overlay fields",
                table.name
            )));
        }
        let mut indexes = FxHashSet::default();
        for index in &table.indexes {
            Ident::decode(&index.name)?;
            if !indexes.insert(index.name.as_str()) {
                return Err(StorageError::Unsatisfiable(format!(
                    "duplicate index definition {}.{}",
                    table.name, index.name
                )));
            }
            let index_columns = index.columns.as_ref().unwrap_or(&index.fields);
            if index_columns.is_empty() {
                return Err(StorageError::Unsatisfiable(format!(
                    "index {}.{} has no columns",
                    table.name, index.name
                )));
            }
            if index.name == "by_id" && !is_built_in_index(&index.name, index_columns) {
                return Err(StorageError::Unsatisfiable(format!(
                    "index {}.by_id must target only id",
                    table.name
                )));
            }
            for column in index_columns {
                Ident::decode(column)?;
                if !matches!(column.as_str(), "id" | "creation_time_ms")
                    && !columns.contains(column.as_str())
                {
                    return Err(StorageError::Unsatisfiable(format!(
                        "index {}.{} references unknown column {column}",
                        table.name, index.name
                    )));
                }
            }
        }
    }
    Ok(())
}

pub(super) fn validate_merge_manifest(
    manifest: &crate::types::MergeFieldManifest,
) -> Result<(), StorageError> {
    validate_merge_repository_key(&manifest.table, &manifest.row_id, &manifest.field)?;
    if manifest.epoch < 0 || manifest.version < 1 {
        return Err(StorageError::Unsatisfiable(
            "merge manifest epoch must be nonnegative and version must be positive".to_owned(),
        ));
    }
    if manifest
        .accepted_cursor
        .as_deref()
        .is_some_and(str::is_empty)
        || manifest.checkpoint.as_ref().is_some_and(|reference| {
            Sha256Hex::decode(&reference.hash).is_none()
                || reference
                    .through_cursor
                    .as_deref()
                    .is_some_and(str::is_empty)
        })
    {
        return Err(StorageError::Unsatisfiable(
            "merge manifest has an invalid checkpoint or accepted cursor".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn validate_merge_repository_intent(
    request: &crate::types::MergeRepositoryIntent,
) -> Result<(), StorageError> {
    validate_merge_repository_key(&request.table, &request.row_id, &request.field)?;
    if request.effect_id.is_empty() || request.created_time < 0 {
        return Err(StorageError::Unsatisfiable(
            "merge repository effect id and creation time are invalid".to_owned(),
        ));
    }
    let actor_id = request.actor_id.as_str();
    if crate::field::actor_id_bytes(actor_id).is_none() {
        return Err(StorageError::Unsatisfiable(
            "merge actor ID must be a nonzero lowercase 32-hex string".to_owned(),
        ));
    }
    match &request.intent {
        crate::types::MergeRepositoryIntentKind::Initializer { .. }
            if actor_id != crate::field::SEED_ACTOR_ID =>
        {
            Err(StorageError::Unsatisfiable(
                "merge initializer must use the reserved seed actor".to_owned(),
            ))
        }
        crate::types::MergeRepositoryIntentKind::Operation(_)
        | crate::types::MergeRepositoryIntentKind::SeededOperation { .. }
            if actor_id == crate::field::SEED_ACTOR_ID =>
        {
            Err(StorageError::Unsatisfiable(
                "merge operation cannot use the reserved seed actor".to_owned(),
            ))
        }
        _ => Ok(()),
    }
}

pub(super) fn validate_merge_checkpoint(
    checkpoint: &crate::types::MergeCheckpoint,
) -> Result<(), StorageError> {
    validate_merge_repository_key(&checkpoint.table, &checkpoint.row_id, &checkpoint.field)?;
    if checkpoint.epoch < 0
        || checkpoint.created_time < 0
        || Sha256Hex::decode(&checkpoint.hash).is_none()
        || checkpoint
            .through_cursor
            .as_deref()
            .is_some_and(str::is_empty)
        || hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash
    {
        return Err(StorageError::Unsatisfiable(
            "merge checkpoint identity, hash, or cursor is invalid".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn validate_merge_effect(
    effect: &crate::types::MergeEffectRecord,
) -> Result<(), StorageError> {
    validate_merge_repository_key(&effect.table, &effect.row_id, &effect.field)?;
    if effect.epoch < 0
        || effect.effect_id.is_empty()
        || effect.created_time < 0
        || effect.payload.is_empty()
        || Sha256Hex::decode(&effect.hash).is_none()
        || effect.append_cursor.as_deref().is_some_and(str::is_empty)
        || hex(&Sha256::digest(&effect.payload)) != effect.hash
        || matches!(effect.status, crate::types::MergeEffectStatus::Applied)
            != effect.append_cursor.is_some()
    {
        return Err(StorageError::Unsatisfiable(
            "merge effect identity or causal payload hash is invalid".to_owned(),
        ));
    }
    let local_metadata = effect
        .actor_id
        .as_deref()
        .is_some_and(|actor_id| crate::field::actor_id_bytes(actor_id).is_some())
        && effect.intent.is_some();
    let missing_metadata = effect.actor_id.is_none() && effect.intent.is_none();
    let valid_metadata = match effect.status {
        crate::types::MergeEffectStatus::Pending
        | crate::types::MergeEffectStatus::Accepted
        | crate::types::MergeEffectStatus::Rejected => local_metadata,
        crate::types::MergeEffectStatus::Applied => local_metadata || missing_metadata,
    };
    if !valid_metadata {
        return Err(StorageError::Unsatisfiable(
            "merge effect metadata does not match its status".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn merge_checkpoint_content_matches(
    existing: &crate::types::MergeCheckpoint,
    incoming: &crate::types::MergeCheckpoint,
) -> bool {
    existing.kind == incoming.kind
        && existing.through_cursor == incoming.through_cursor
        && existing.hash == incoming.hash
        && existing.bytes == incoming.bytes
}

pub(super) fn merge_checkpoint_fold_advances(
    existing: Option<&str>,
    incoming: Option<&str>,
) -> bool {
    match (existing, incoming) {
        (None, Some(_)) => true,
        (Some(existing), Some(incoming)) => incoming > existing,
        (_, None) => false,
    }
}

pub(super) fn validate_merge_repository_key(
    table: &str,
    row_id: &str,
    field: &str,
) -> Result<(), StorageError> {
    if table.is_empty() || row_id.is_empty() || field.is_empty() {
        return Err(StorageError::Unsatisfiable(
            "merge repository key cannot contain an empty component".to_owned(),
        ));
    }
    Ok(())
}

/// A lowercase hex SHA-256 digest as the wire carries it.
#[derive(Clone, Copy)]
pub(super) struct Sha256Hex<'a>(&'a str);

impl std::ops::Deref for Sha256Hex<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl<'a> Sha256Hex<'a> {
    pub(super) fn decode(value: &'a str) -> Option<Self> {
        (value.len() == 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')))
        .then_some(Self(value))
    }
}
