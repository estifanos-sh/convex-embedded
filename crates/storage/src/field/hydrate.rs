//! Hydrating, authoring, and reading one merge field through the Convex-native engine.
//!
//! The durable representation is canonical group frames. Every effect payload is one
//! group; a checkpoint is the groups it folds, carried verbatim. That is what lets a peer check
//! what it received: there is one encoding of a group, and the bytes a device hashed are the bytes
//! every other device merges.

use crate::error::StorageError;
use crate::field::state::{empty_shaped, Authored, MergeField, SEED_ACTOR};
use crate::field::MergeAuthorPlan;
use crate::types::{MergeFieldKind, MergeFieldManifest, MergeOperation, MergeRepositoryIntentKind};
use merge::{checkpoint::Checkpoint, protocol::CanonicalValue, AuthoredOperation};

/// A field standing on its checkpoint and what it learned beside it, before the effects past it are replayed with
/// [`MergeField::admit_hydrated`]: applied effects by append cursor, then unplaced ones.
///
/// Every byte here is one this store checked when it first held it, its kind against the field's
/// as it was read, so nothing is digested or checked again: hydration costs the history it replays.
pub(crate) fn hydrate_field(
    manifest: &MergeFieldManifest,
    lineage: [u8; 32],
    image: Option<merge::image::Image>,
    learned: Option<&[u8]>,
) -> Result<MergeField, StorageError> {
    let mut field = MergeField::default().scoped(lineage);
    if let Some(image) = image {
        field.install_image(manifest.kind, image)?;
    }
    if let Some(learned) = learned {
        field.learn_encoded(manifest.kind, learned)?;
    }
    Ok(field)
}

/// One Convex value as the engine's value model. A float keeps its bits, because a decimal
/// rendering of a float round-trips differently on a different platform and these bytes are
/// compared across replicas.
pub(crate) fn canonical(value: &value::Value) -> CanonicalValue {
    use base64::Engine as _;
    match value {
        value::Value::Null | value::Value::CommitTs => CanonicalValue::Null,
        value::Value::Boolean(value) => CanonicalValue::Boolean { value: *value },
        value::Value::String(value) => CanonicalValue::String {
            value: value.clone(),
        },
        value::Value::Int64(value) => CanonicalValue::Integer {
            value: value.to_string(),
        },
        value::Value::Float64(value) => CanonicalValue::Float {
            bits: format!("{:016x}", value.to_bits()),
        },
        value::Value::Bytes(bytes) => CanonicalValue::Bytes {
            base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        },
        value::Value::Array(items) => CanonicalValue::Array {
            items: items.iter().map(canonical).collect(),
        },
        value::Value::Object(entries) => CanonicalValue::Object {
            entries: entries
                .iter()
                .map(|(key, value)| merge::protocol::ObjectEntry {
                    key: key.to_owned(),
                    value: canonical(value),
                })
                .collect(),
        },
    }
}

/// The scalars one insertion may hold: its last scalar's offset is a `u16` of at most 65,535.
const MAX_INSERTED_SCALARS: usize = 65_536;

/// A text seed as consecutive insertions of the seed group, each anchored after the last scalar of
/// the one before, so a text longer than one insertion may hold is still one canonical seed.
fn text_seed(text: &str) -> Vec<AuthoredOperation> {
    let mut operations = Vec::new();
    let mut after = None;
    let mut rest = text;
    let mut ordinal = 0_usize;
    while !rest.is_empty() {
        // The text is cut where the next insertion's first scalar starts, never decoded whole.
        let end = rest
            .char_indices()
            .nth(MAX_INSERTED_SCALARS)
            .map_or(rest.len(), |(at, _)| at);
        let (run, tail) = rest.split_at(end);
        rest = tail;
        let scalars = run.chars().count();
        operations.push(AuthoredOperation::TextInsert {
            container: None,
            after,
            text: run.to_owned(),
        });
        let mut last = [0_u8; 28];
        last[..16].copy_from_slice(&SEED_ACTOR);
        last[24..26].copy_from_slice(&u16::try_from(ordinal).unwrap_or(u16::MAX).to_be_bytes());
        last[26..].copy_from_slice(&u16::try_from(scalars - 1).unwrap_or(u16::MAX).to_be_bytes());
        after = Some(last);
        ordinal += 1;
    }
    operations
}

/// The operations that seed a field with the plain value it held before it became collaborative.
fn seed_operations(
    kind: MergeFieldKind,
    seed: &value::Value,
) -> Result<Vec<AuthoredOperation>, StorageError> {
    Ok(match kind {
        MergeFieldKind::Text => seed
            .as_str()
            .or_else(|| seed.get("text").and_then(value::Value::as_str))
            .map_or_else(Vec::new, text_seed),
        MergeFieldKind::Count => match seed {
            value::Value::Float64(value) if *value != 0.0 => vec![AuthoredOperation::CountAdd {
                container: None,
                delta: merge::integer::Integer::from(whole(*value, "count seed")?),
            }],
            value::Value::Int64(value) if *value != 0 => vec![AuthoredOperation::CountAdd {
                container: None,
                delta: merge::integer::Integer::from(*value),
            }],
            _ => Vec::new(),
        },
        MergeFieldKind::Set => match seed {
            value::Value::Array(members) => members
                .iter()
                .map(|member| AuthoredOperation::SetAdd {
                    container: None,
                    value: canonical(member),
                })
                .collect(),
            _ => Vec::new(),
        },
        MergeFieldKind::Doc => {
            let value::Value::Object(entries) = seed else {
                return Err(StorageError::Unsatisfiable(
                    "doc initial value must be a JSON object".to_owned(),
                ));
            };
            entries
                .iter()
                .map(|(key, value)| AuthoredOperation::MapAssign {
                    container: None,
                    key: key.to_owned(),
                    value: canonical(value),
                })
                .collect()
        }
    })
}

/// The group a store-authored operation writes: a mutation's plan, executed whole.
fn authored_operation(
    field: &mut MergeField,
    kind: MergeFieldKind,
    shape: Option<&value::Value>,
    actor: [u8; 16],
    counter: Option<u64>,
    operation: &MergeOperation,
) -> Result<Option<Authored>, StorageError> {
    match operation {
        MergeOperation::Value { value, .. } => {
            let authored = field.author_write(kind, shape, actor, counter, value)?;
            // A count that cannot be read back as a number is a field the application can no
            // longer see, so the sum an edit reaches must stay inside i64.
            if authored.is_some()
                && kind == MergeFieldKind::Count
                && i64::try_from(field.count()?).is_err()
            {
                return Err(StorageError::Unsatisfiable(
                    "count result is outside the representable range".to_owned(),
                ));
            }
            Ok(authored)
        }
    }
}

pub(crate) fn apply_repository_intent(
    field: &mut MergeField,
    kind: MergeFieldKind,
    shape: Option<&value::Value>,
    actor: [u8; 16],
    reserved_counter: Option<u64>,
    intent: &MergeRepositoryIntentKind,
) -> Result<Option<Authored>, StorageError> {
    let seeding = |frame: Vec<u8>| Authored {
        frame,
        assigned: Vec::new(),
    };
    match intent {
        MergeRepositoryIntentKind::Initializer { value, plan } => {
            if actor != SEED_ACTOR || !field.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "merge initializer requires the empty document and reserved seed actor"
                        .to_owned(),
                ));
            }
            if let Some(plan) = plan {
                return field
                    .author_plan(kind, SEED_ACTOR, None, MergeAuthorPlan::decode(plan)?)
                    .map(|frame| Some(seeding(frame)));
            }
            let operations = seed_operations(kind, value)?;
            if operations.is_empty() {
                return Ok(None);
            }
            field
                .author(kind, SEED_ACTOR, &operations)
                .map(|frame| Some(seeding(frame)))
        }
        MergeRepositoryIntentKind::Operation(operation) => {
            if actor == SEED_ACTOR {
                return Err(StorageError::Unsatisfiable(
                    "merge operation cannot use the reserved seed actor".to_owned(),
                ));
            }
            authored_operation(field, kind, shape, actor, reserved_counter, operation)
        }
        MergeRepositoryIntentKind::SeededOperation { operation, seed } => {
            if actor == SEED_ACTOR {
                return Err(StorageError::Unsatisfiable(
                    "merge operation cannot use the reserved seed actor".to_owned(),
                ));
            }
            if !field.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "merge seeded operation requires the empty document".to_owned(),
                ));
            }
            // The seed is its own group under the reserved actor, so every device that seeds the
            // same plain value writes the same bytes and the merge keeps one of them.
            let seeded = seed_operations(kind, seed)?;
            let seed_frame = if seeded.is_empty() {
                None
            } else {
                Some(field.author(kind, SEED_ACTOR, &seeded)?)
            };
            let authored =
                authored_operation(field, kind, shape, actor, reserved_counter, operation)?;
            // Both groups travel, seed first. The operation anchors to a scalar the seed created,
            // so a peer handed only the second frame cannot place it and reads the field as empty.
            Ok(match (seed_frame, authored) {
                (None, authored) => authored,
                (Some(seed_frame), None) => Some(seeding(seed_frame)),
                (Some(seed_frame), Some(authored)) => Some(Authored {
                    frame: Checkpoint::new(vec![&seed_frame, &authored.frame]).encode(),
                    assigned: authored.assigned,
                }),
            })
        }
    }
}

/// The frames one update carries: itself, or each frame a length-prefixed container holds.
///
/// A complete group is structurally distinct from a length-delimited container.
pub(crate) fn update_frames(update: &[u8]) -> Result<Vec<&[u8]>, StorageError> {
    Ok(merge::Update::decode(update)
        .map_err(|error| StorageError::Inadmissible(error.refusal()))?
        .frames())
}

pub(crate) fn merge_doc_value(
    field: &MergeField,
    kind: MergeFieldKind,
    shape: Option<&value::Value>,
) -> Result<value::Value, StorageError> {
    if field.is_empty() {
        return Ok(empty_shaped(kind, shape));
    }
    field.value_shaped(kind, shape)
}

// 2^63: the first magnitude i64 cannot hold, and the bound f64 can state exactly.
const I64_EDGE: f64 = 9_223_372_036_854_775_808.0;

/// A finite whole number within i64 as that integer; `what` names the refused value.
#[expect(
    clippy::cast_possible_truncation,
    reason = "checked finite, whole, and inside i64 above"
)]
fn whole(value: f64, what: &str) -> Result<i64, StorageError> {
    if !value.is_finite() || value.fract() != 0.0 {
        return Err(StorageError::Unsatisfiable(format!(
            "{what} must be a whole number"
        )));
    }
    if value < -I64_EDGE || value >= I64_EDGE {
        return Err(StorageError::Unsatisfiable(format!(
            "{what} is outside the representable range"
        )));
    }
    Ok(value as i64)
}
