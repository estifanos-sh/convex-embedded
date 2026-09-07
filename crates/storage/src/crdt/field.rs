//! Hydrating, authoring, and reading one CRDT field through the Convex-native engine.
//!
//! The durable representation is canonical `CGRP/v1` group frames. Every effect payload is one
//! group; a checkpoint is the groups it folds, carried verbatim. That is what lets a peer check
//! what it received: there is one encoding of a group, and the bytes a device hashed are the bytes
//! every other device merges.

use std::fmt::Write as _;

use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};

use crate::crdt::kernel::{actor_of, empty_value, scalar_bytes, CrdtField, SEED_ACTOR};
use crate::error::StorageError;
use crate::types::{
    CrdtCheckpoint, CrdtEffectRecord, CrdtEffectStatus, CrdtFieldKind, CrdtFieldManifest,
    CrdtOperation, CrdtRepositoryIntentKind,
};
use convex_crdt::{protocol::CanonicalValue, AuthoredOperation};

/// Rebuild a field from its checkpoint and the effects after it.
///
/// The effect metadata is checked before any of it is merged: a payload whose hash disagrees with
/// its record is not this effect, and merging it would put a group into the field under an identity
/// that names different bytes everywhere else.
pub(crate) fn hydrate_field(
    manifest: &CrdtFieldManifest,
    checkpoint: Option<&CrdtCheckpoint>,
    effects: &[CrdtEffectRecord],
    max_effects: usize,
    max_bytes: usize,
) -> Result<CrdtField, StorageError> {
    if effects.len() > max_effects {
        return Err(StorageError::Unsatisfiable(
            "CRDT hydration exceeds its effect bound".to_owned(),
        ));
    }
    let mut bytes = 0usize;
    let mut field = CrdtField::default();
    if let Some(checkpoint) = checkpoint {
        if digest_hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash {
            return Err(StorageError::Unsatisfiable(
                "CRDT checkpoint hash mismatch".to_owned(),
            ));
        }
        bytes = checkpoint.bytes.len();
        field.admit_checkpoint(&checkpoint.bytes)?;
    }

    let mut imported_pending = false;
    let mut prior_applied_cursor = checkpoint.and_then(|value| value.through_cursor.as_deref());
    for effect in effects {
        if effect.kind != manifest.kind
            || effect.epoch != manifest.epoch
            || digest_hex(&Sha256::digest(&effect.payload)) != effect.hash
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT hydration effect metadata is invalid".to_owned(),
            ));
        }
        match effect.status {
            CrdtEffectStatus::Applied => {
                let cursor = effect.append_cursor.as_deref().ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "applied CRDT effect has no append cursor".to_owned(),
                    )
                })?;
                if imported_pending || prior_applied_cursor.is_some_and(|prior| cursor <= prior) {
                    return Err(StorageError::Unsatisfiable(
                        "applied CRDT effects are not strictly append-cursor ordered".to_owned(),
                    ));
                }
                prior_applied_cursor = Some(cursor);
            }
            CrdtEffectStatus::Pending => {
                if effect.append_cursor.is_some() {
                    return Err(StorageError::Unsatisfiable(
                        "pending CRDT effect has an append cursor".to_owned(),
                    ));
                }
                imported_pending = true;
            }
            CrdtEffectStatus::Rejected => {
                return Err(StorageError::Unsatisfiable(
                    "rejected CRDT effect cannot be hydrated".to_owned(),
                ));
            }
        }
        bytes = bytes.saturating_add(effect.payload.len());
        if bytes > max_bytes {
            return Err(StorageError::Unsatisfiable(
                "CRDT hydration exceeds its byte bound".to_owned(),
            ));
        }
        field.admit(&effect.payload)?;
    }
    Ok(field)
}

fn digest_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("writing to String cannot fail");
    }
    out
}

/// One canonical JSON value as the engine's value model.
fn canonical(value: &JsonValue) -> CanonicalValue {
    match value {
        JsonValue::Null => CanonicalValue::Null,
        JsonValue::Bool(value) => CanonicalValue::Boolean { value: *value },
        JsonValue::String(value) => CanonicalValue::String {
            value: value.clone(),
        },
        JsonValue::Number(number) => {
            // An integer stays exact; anything else keeps its bits, because a decimal rendering of
            // a float round-trips differently on a different platform and these bytes are compared
            // across replicas.
            number.as_i64().map_or_else(
                || CanonicalValue::Float {
                    bits: format!("{:016x}", number.as_f64().unwrap_or(0.0).to_bits()),
                },
                |exact| CanonicalValue::Integer {
                    value: exact.to_string(),
                },
            )
        }
        JsonValue::Array(items) => CanonicalValue::Array {
            items: items.iter().map(canonical).collect(),
        },
        JsonValue::Object(entries) => CanonicalValue::Object {
            entries: entries
                .iter()
                .map(|(key, value)| convex_crdt::protocol::ObjectEntry {
                    key: key.clone(),
                    value: canonical(value),
                })
                .collect(),
        },
    }
}

/// The operations that seed a field with the plain value it held before it became collaborative.
fn seed_operations(
    kind: CrdtFieldKind,
    seed: &JsonValue,
) -> Result<Vec<AuthoredOperation>, StorageError> {
    Ok(match kind {
        CrdtFieldKind::Text => match seed.as_str().filter(|text| !text.is_empty()) {
            None => Vec::new(),
            Some(text) => vec![AuthoredOperation::TextInsert {
                container: None,
                after: None,
                text: text.to_owned(),
            }],
        },
        CrdtFieldKind::Count => match seed.as_f64().filter(|value| *value != 0.0) {
            None => Vec::new(),
            Some(value) => vec![AuthoredOperation::CountAdd {
                container: None,
                delta: format!("{}", value as i64),
            }],
        },
        CrdtFieldKind::Set => seed
            .as_array()
            .map(|members| {
                members
                    .iter()
                    .map(|member| AuthoredOperation::SetAdd {
                        container: None,
                        value: canonical(member),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        CrdtFieldKind::Loro => {
            let JsonValue::Object(entries) = seed else {
                return Err(StorageError::Unsatisfiable(
                    "loro initial value must be a JSON object".to_owned(),
                ));
            };
            entries
                .iter()
                .map(|(key, value)| AuthoredOperation::MapAssign {
                    container: None,
                    key: key.clone(),
                    value: canonical(value),
                })
                .collect()
        }
    })
}

/// The operations one intent authors against the field's current state.
///
/// A text splice is where an index becomes a causal anchor. The index is resolved against the text
/// as this replica currently reads it, and what gets authored is "after this scalar" and "retract
/// these scalars" — which is what makes the edit mean the same thing on a peer whose indexes have
/// since moved.
fn field_operations(
    field: &CrdtField,
    kind: CrdtFieldKind,
    op: &CrdtOperation,
) -> Result<Vec<AuthoredOperation>, StorageError> {
    match (kind, op) {
        (CrdtFieldKind::Count, CrdtOperation::CountAdd { delta }) => {
            if !delta.is_finite() {
                return Err(StorageError::Unsatisfiable(
                    "count delta must be finite".to_owned(),
                ));
            }
            Ok(vec![AuthoredOperation::CountAdd {
                container: None,
                delta: format!("{}", *delta as i64),
            }])
        }
        (CrdtFieldKind::Set, CrdtOperation::SetAdd { value_json }) => {
            Ok(vec![AuthoredOperation::SetAdd {
                container: None,
                value: canonical(&parse_json(value_json)?),
            }])
        }
        (CrdtFieldKind::Set, CrdtOperation::SetDelete { value_json }) => {
            Ok(vec![AuthoredOperation::SetRetract {
                container: None,
                value: canonical(&parse_json(value_json)?),
            }])
        }
        (
            CrdtFieldKind::Text,
            CrdtOperation::TextSplice {
                index,
                delete,
                insert,
            },
        ) => text_splice(field, *index, *delete, insert),
        (kind, _) => Err(StorageError::Unsatisfiable(format!(
            "crdt op does not match field kind {}",
            kind.as_wire()
        ))),
    }
}

fn text_splice(
    field: &CrdtField,
    index: i64,
    delete: i64,
    insert: &str,
) -> Result<Vec<AuthoredOperation>, StorageError> {
    let scalars = field.text_scalars();
    let index = usize::try_from(index).map_err(|_| StorageError::Decode {
        expected: "nonnegative text splice index",
        index: 0,
        got: index.to_string(),
    })?;
    let delete = usize::try_from(delete).map_err(|_| StorageError::Decode {
        expected: "nonnegative text splice delete",
        index: 0,
        got: delete.to_string(),
    })?;
    if index > scalars.len() || index.saturating_add(delete) > scalars.len() {
        return Err(StorageError::Unsatisfiable(
            "text splice runs past the end of the field".to_owned(),
        ));
    }

    let mut operations = Vec::new();
    if delete > 0 {
        let retracted = scalars[index..index + delete]
            .iter()
            .filter_map(|scalar| scalar_bytes(scalar))
            .collect::<Vec<_>>();
        if retracted.len() != delete {
            return Err(StorageError::Unsatisfiable(
                "text splice names a scalar this field does not hold".to_owned(),
            ));
        }
        operations.push(AuthoredOperation::TextRetract {
            container: None,
            scalars: retracted,
        });
    }
    if !insert.is_empty() {
        // Anchored to the scalar the insertion follows, so concurrent edits elsewhere in the text
        // cannot move where this one lands.
        let after = index
            .checked_sub(1)
            .and_then(|at| scalars.get(at))
            .and_then(|scalar| scalar_bytes(scalar));
        operations.push(AuthoredOperation::TextInsert {
            container: None,
            after,
            text: insert.to_owned(),
        });
    }
    Ok(operations)
}

fn parse_json(text: &str) -> Result<JsonValue, StorageError> {
    serde_json::from_str(text).map_err(|error| StorageError::Unsatisfiable(error.to_string()))
}

/// Author one canonical intent into the field, returning the group it wrote.
pub(crate) fn apply_repository_intent(
    field: &mut CrdtField,
    kind: CrdtFieldKind,
    peer_id: &str,
    intent: &CrdtRepositoryIntentKind,
) -> Result<Vec<u8>, StorageError> {
    let actor = actor_of(peer_id);
    let epoch = 0u64;
    match intent {
        CrdtRepositoryIntentKind::Initializer { value } => {
            if actor != SEED_ACTOR || !field.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "CRDT initializer requires the empty document and reserved seed peer"
                        .to_owned(),
                ));
            }
            let operations = seed_operations(kind, value)?;
            field.author(SEED_ACTOR, epoch, &operations)
        }
        CrdtRepositoryIntentKind::Operation(operation) => {
            if actor == SEED_ACTOR {
                return Err(StorageError::Unsatisfiable(
                    "CRDT operation cannot use the reserved seed peer".to_owned(),
                ));
            }
            // A structural update arrives already authored, by an application-owned field rather
            // than by this store. It is admitted as it stands: re-authoring it would mint a second
            // identity for operations that already have one, which is the divergence no merge heals.
            if let CrdtOperation::LoroApply { update } = operation {
                if kind != CrdtFieldKind::Loro {
                    return Err(StorageError::Unsatisfiable(
                        "crdt op does not match field kind".to_owned(),
                    ));
                }
                field.admit(update)?;
                return Ok(update.clone());
            }
            let operations = field_operations(field, kind, operation)?;
            field.author(actor, epoch, &operations)
        }
        CrdtRepositoryIntentKind::SeededOperation { operation, seed } => {
            if actor == SEED_ACTOR {
                return Err(StorageError::Unsatisfiable(
                    "CRDT operation cannot use the reserved seed peer".to_owned(),
                ));
            }
            if !field.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "CRDT seeded operation requires the empty document".to_owned(),
                ));
            }
            // The seed is its own group under the reserved actor, so every device that seeds the
            // same plain value writes the same bytes and the merge keeps one of them.
            let seeded = seed_operations(kind, seed)?;
            if !seeded.is_empty() {
                field.author(SEED_ACTOR, epoch, &seeded)?;
            }
            let operations = field_operations(field, kind, operation)?;
            field.author(actor, epoch, &operations)
        }
    }
}

/// The actor that authored one group frame.
///
/// A group names exactly one author, and that author is the group's own identity rather than
/// whichever device relayed it: attributing a relayed group to the relay would let two devices mint
/// operations under one `(actor, counter)` and diverge permanently.
pub(crate) fn update_actor(update: &[u8]) -> Result<String, StorageError> {
    let group = convex_crdt::decode_group(update).map_err(|error| {
        StorageError::Unsatisfiable(format!("CRDT group is not canonical: {error:?}"))
    })?;
    if group.actor_id == crate::crdt::kernel::hex(&SEED_ACTOR) {
        return Err(StorageError::Unsatisfiable(
            "an authored group cannot use the reserved seed actor".to_owned(),
        ));
    }
    Ok(group.actor_id)
}

pub(crate) fn crdt_doc_value(
    field: &CrdtField,
    kind: CrdtFieldKind,
) -> Result<JsonValue, StorageError> {
    if field.is_empty() {
        return Ok(empty_value(kind));
    }
    field.value(kind)
}
