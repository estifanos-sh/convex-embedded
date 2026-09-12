//! Schema, commit-source, and CRDT record validation.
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

/// Replace the public Convex JSON representation of `db.vars.commitTs` with the ordinary int64
/// representation before any durable document, extracted column, or mutation result is written.
/// This runs only after the typed `CommitOptions::commit_ts` fast-path bit was set by the JS
/// normalizer; ordinary commits do no JSON parse or recursive walk here.
pub(super) fn validate_store_schema(schema: &StoreSchema) -> Result<(), StorageError> {
    if schema.hash.len() != 64 || !schema.hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(StorageError::Unsatisfiable(
            "store schema hash must be a 64-character hexadecimal SHA-256 digest".to_owned(),
        ));
    }
    let mut tables = FxHashSet::default();
    for table in &schema.tables {
        validate_ident(&table.name)?;
        if !tables.insert(table.name.as_str()) {
            return Err(StorageError::Unsatisfiable(format!(
                "duplicate table definition {}",
                table.name
            )));
        }
        let mut columns = FxHashSet::default();
        for column in &table.columns {
            validate_ident(&column.name)?;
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
        let mut crdt_fields = FxHashSet::default();
        for field in &table.crdt_fields {
            if field.field.is_empty() || !crdt_fields.insert(field.field.as_str()) {
                return Err(StorageError::Unsatisfiable(format!(
                    "invalid or duplicate CRDT field definition {}.{}",
                    table.name, field.field
                )));
            }
        }
        let mut local_fields = FxHashSet::default();
        for field in &table.local_fields {
            if table.placement != TablePlacement::Replicated
                || field.field.is_empty()
                || !local_fields.insert(field.field.as_str())
                || crdt_fields.contains(field.field.as_str())
            {
                return Err(StorageError::Unsatisfiable(format!(
                    "invalid, duplicate, or conflicting device field definition {}.{}",
                    table.name, field.field
                )));
            }
        }
        if table.placement == TablePlacement::Device
            && (!table.crdt_fields.is_empty() || !table.local_fields.is_empty())
        {
            return Err(StorageError::Unsatisfiable(format!(
                "device table {} cannot declare replicated CRDT or overlay fields",
                table.name
            )));
        }
        let mut indexes = FxHashSet::default();
        for index in &table.indexes {
            validate_ident(&index.name)?;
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
                validate_ident(column)?;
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

pub(super) fn validate_crdt_manifest(
    manifest: &crate::types::CrdtFieldManifest,
) -> Result<(), StorageError> {
    validate_crdt_repository_key(&manifest.table, &manifest.row_id, &manifest.field)?;
    if manifest.epoch < 0 || manifest.version < 1 {
        return Err(StorageError::Unsatisfiable(
            "CRDT manifest epoch must be nonnegative and version must be positive".to_owned(),
        ));
    }
    if manifest
        .accepted_cursor
        .as_deref()
        .is_some_and(str::is_empty)
        || manifest.checkpoint.as_ref().is_some_and(|reference| {
            !is_sha256_hex(&reference.hash)
                || reference
                    .through_cursor
                    .as_deref()
                    .is_some_and(str::is_empty)
        })
    {
        return Err(StorageError::Unsatisfiable(
            "CRDT manifest has an invalid checkpoint or accepted cursor".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn validate_crdt_repository_intent(
    request: &crate::types::CrdtRepositoryIntent,
) -> Result<(), StorageError> {
    validate_crdt_repository_key(&request.table, &request.row_id, &request.field)?;
    if request.effect_id.is_empty() || request.created_time < 0 {
        return Err(StorageError::Unsatisfiable(
            "CRDT repository effect id and creation time are invalid".to_owned(),
        ));
    }
    let actor_id = request.actor_id.as_str();
    if crate::crdt::actor_id_bytes(actor_id).is_none() {
        return Err(StorageError::Unsatisfiable(
            "CRDT actor ID must be a nonzero lowercase 32-hex string".to_owned(),
        ));
    }
    match &request.intent {
        crate::types::CrdtRepositoryIntentKind::Initializer { .. }
            if actor_id != crate::crdt::SEED_ACTOR_ID =>
        {
            Err(StorageError::Unsatisfiable(
                "CRDT initializer must use the reserved seed actor".to_owned(),
            ))
        }
        crate::types::CrdtRepositoryIntentKind::Operation(_)
        | crate::types::CrdtRepositoryIntentKind::SeededOperation { .. }
            if actor_id == crate::crdt::SEED_ACTOR_ID =>
        {
            Err(StorageError::Unsatisfiable(
                "CRDT operation cannot use the reserved seed actor".to_owned(),
            ))
        }
        _ => Ok(()),
    }
}

pub(super) fn validate_crdt_checkpoint(
    checkpoint: &crate::types::CrdtCheckpoint,
) -> Result<(), StorageError> {
    validate_crdt_repository_key(&checkpoint.table, &checkpoint.row_id, &checkpoint.field)?;
    // Empty bytes are a checkpoint of a field that held nothing, which a revision taken right
    // after an empty seed legitimately is. The hash below is what checks integrity; emptiness on
    // its own says only that there were no groups to fold.
    if checkpoint.epoch < 0
        || checkpoint.created_time < 0
        || !is_sha256_hex(&checkpoint.hash)
        || checkpoint
            .through_cursor
            .as_deref()
            .is_some_and(str::is_empty)
        || hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash
    {
        return Err(StorageError::Unsatisfiable(
            "CRDT checkpoint identity, hash, or cursor is invalid".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn validate_crdt_effect(
    effect: &crate::types::CrdtEffectRecord,
) -> Result<(), StorageError> {
    validate_crdt_repository_key(&effect.table, &effect.row_id, &effect.field)?;
    if effect.epoch < 0
        || effect.effect_id.is_empty()
        || effect.created_time < 0
        || effect.payload.is_empty()
        || !is_sha256_hex(&effect.hash)
        || effect.append_cursor.as_deref().is_some_and(str::is_empty)
        || hex(&Sha256::digest(&effect.payload)) != effect.hash
        || matches!(effect.status, crate::types::CrdtEffectStatus::Applied)
            != effect.append_cursor.is_some()
    {
        return Err(StorageError::Unsatisfiable(
            "CRDT effect identity or causal payload hash is invalid".to_owned(),
        ));
    }
    let local_metadata = effect
        .actor_id
        .as_deref()
        .is_some_and(|actor_id| crate::crdt::actor_id_bytes(actor_id).is_some())
        && effect.intent.is_some();
    let missing_metadata = effect.actor_id.is_none() && effect.intent.is_none();
    let valid_metadata = match effect.status {
        crate::types::CrdtEffectStatus::Pending | crate::types::CrdtEffectStatus::Rejected => {
            local_metadata
        }
        crate::types::CrdtEffectStatus::Applied => local_metadata || missing_metadata,
    };
    if !valid_metadata {
        return Err(StorageError::Unsatisfiable(
            "CRDT effect metadata does not match its status".to_owned(),
        ));
    }
    Ok(())
}

/// Two checkpoints name the same fold when their kind, cursor, and bytes agree. Install time is
/// deliberately excluded so a repeated install is idempotent rather than a rewrite.
pub(super) fn crdt_checkpoint_content_matches(
    existing: &crate::types::CrdtCheckpoint,
    incoming: &crate::types::CrdtCheckpoint,
) -> bool {
    existing.kind == incoming.kind
        && existing.through_cursor == incoming.through_cursor
        && existing.hash == incoming.hash
        && existing.bytes == incoming.bytes
}

/// A fold advances when it covers strictly more of the append log than the checkpoint it replaces.
/// A checkpoint with no cursor covers nothing, so any cursor advances it; nothing advances past a
/// cursor to no cursor.
pub(super) fn crdt_checkpoint_fold_advances(
    existing: Option<&str>,
    incoming: Option<&str>,
) -> bool {
    match (existing, incoming) {
        (None, Some(_)) => true,
        (Some(existing), Some(incoming)) => incoming > existing,
        (_, None) => false,
    }
}

pub(super) fn validate_crdt_repository_key(
    table: &str,
    row_id: &str,
    field: &str,
) -> Result<(), StorageError> {
    if table.is_empty() || row_id.is_empty() || field.is_empty() {
        return Err(StorageError::Unsatisfiable(
            "CRDT repository key cannot contain an empty component".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}
