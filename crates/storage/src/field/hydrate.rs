//! Hydrating, authoring, and reading one merge field through the Convex-native engine.
//!
//! The durable representation is canonical group frames. Every effect payload is one
//! group; a checkpoint is the groups it folds, carried verbatim. That is what lets a peer check
//! what it received: there is one encoding of a group, and the bytes a device hashed are the bytes
//! every other device merges.

use std::fmt::Write as _;

use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};

use crate::error::StorageError;
use crate::field::state::{actor_id_bytes, empty_value, scalar_bytes, MergeField, SEED_ACTOR};
use crate::types::{
    MergeCheckpoint, MergeEffectRecord, MergeEffectStatus, MergeFieldKind, MergeFieldManifest,
    MergeOperation, MergeRepositoryIntentKind,
};
use merge::{protocol::CanonicalValue, AuthoredOperation};

/// Rebuild a field from its checkpoint and the effects after it.
///
/// The effect metadata is checked before any of it is merged: a payload whose hash disagrees with
/// its record is not this effect, and merging it would put a group into the field under an identity
/// that names different bytes everywhere else.
pub(crate) fn hydrate_field(
    manifest: &MergeFieldManifest,
    checkpoint: Option<&MergeCheckpoint>,
    effects: &[MergeEffectRecord],
    max_effects: usize,
    max_bytes: usize,
) -> Result<MergeField, StorageError> {
    if effects.len() > max_effects {
        return Err(StorageError::Unsatisfiable(
            "merge hydration exceeds its effect bound".to_owned(),
        ));
    }
    let mut bytes = 0usize;
    let mut field = MergeField::default();
    if let Some(checkpoint) = checkpoint {
        if digest_hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash {
            return Err(StorageError::Unsatisfiable(
                "merge checkpoint hash mismatch".to_owned(),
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
                "merge hydration effect metadata is invalid".to_owned(),
            ));
        }
        match effect.status {
            MergeEffectStatus::Applied => {
                let cursor = effect.append_cursor.as_deref().ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "applied merge effect has no append cursor".to_owned(),
                    )
                })?;
                if imported_pending || prior_applied_cursor.is_some_and(|prior| cursor <= prior) {
                    return Err(StorageError::Unsatisfiable(
                        "applied merge effects are not strictly append-cursor ordered".to_owned(),
                    ));
                }
                prior_applied_cursor = Some(cursor);
            }
            MergeEffectStatus::Pending | MergeEffectStatus::Accepted => {
                if effect.append_cursor.is_some() {
                    return Err(StorageError::Unsatisfiable(
                        "pending merge effect has an append cursor".to_owned(),
                    ));
                }
                imported_pending = true;
            }
            MergeEffectStatus::Rejected => {
                return Err(StorageError::Unsatisfiable(
                    "rejected merge effect cannot be hydrated".to_owned(),
                ));
            }
        }
        bytes = bytes.saturating_add(effect.payload.len());
        if bytes > max_bytes {
            return Err(StorageError::Unsatisfiable(
                "merge hydration exceeds its byte bound".to_owned(),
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
                .map(|(key, value)| merge::protocol::ObjectEntry {
                    key: key.clone(),
                    value: canonical(value),
                })
                .collect(),
        },
    }
}

/// The operations that seed a field with the plain value it held before it became collaborative.
fn seed_operations(
    kind: MergeFieldKind,
    seed: &JsonValue,
) -> Result<Vec<AuthoredOperation>, StorageError> {
    Ok(match kind {
        MergeFieldKind::Text => match seed.as_str().filter(|text| !text.is_empty()) {
            None => Vec::new(),
            Some(text) => vec![AuthoredOperation::TextInsert {
                container: None,
                after: None,
                text: text.to_owned(),
            }],
        },
        MergeFieldKind::Count => match seed.as_f64().filter(|value| *value != 0.0) {
            None => Vec::new(),
            Some(value) => vec![AuthoredOperation::CountAdd {
                container: None,
                delta: format!("{}", whole(value, "count seed")?),
            }],
        },
        MergeFieldKind::Set => seed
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
        MergeFieldKind::Doc => {
            let JsonValue::Object(entries) = seed else {
                return Err(StorageError::Unsatisfiable(
                    "doc initial value must be a JSON object".to_owned(),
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
    field: &MergeField,
    kind: MergeFieldKind,
    op: &MergeOperation,
) -> Result<Vec<AuthoredOperation>, StorageError> {
    match (kind, op) {
        (MergeFieldKind::Count, MergeOperation::CountAdd { delta }) => {
            if !delta.is_finite() {
                return Err(StorageError::Unsatisfiable(
                    "count delta must be finite".to_owned(),
                ));
            }
            // The native count is an exact integer sum. `as i64` would take a fractional delta by
            // truncation and an out-of-range one by saturation, either of which makes the field
            // read as a number nobody added, so both are refused here instead.
            let delta = whole(*delta, "count delta")?;
            // The sum, not just the delta: two deltas that are each representable can still leave
            // the range together, and a count that cannot be read back as a number is a field the
            // application can no longer see.
            let current = merge_doc_value(field, MergeFieldKind::Count)?
                .as_f64()
                .unwrap_or(0.0);
            whole(current + crate::clock::float(delta), "count result")?;
            Ok(vec![AuthoredOperation::CountAdd {
                container: None,
                delta: format!("{delta}"),
            }])
        }
        (MergeFieldKind::Set, MergeOperation::SetAdd { value_json }) => {
            Ok(vec![AuthoredOperation::SetAdd {
                container: None,
                value: canonical(&parse_json(value_json)?),
            }])
        }
        (MergeFieldKind::Set, MergeOperation::SetDelete { value_json }) => {
            Ok(vec![AuthoredOperation::SetRetract {
                container: None,
                value: canonical(&parse_json(value_json)?),
            }])
        }
        (
            MergeFieldKind::Text,
            MergeOperation::TextSplice {
                index,
                delete,
                insert,
            },
        ) => text_splice(field, *index, *delete, insert),
        (kind, _) => Err(StorageError::Unsatisfiable(format!(
            "merge op does not match field kind {}",
            kind.as_wire()
        ))),
    }
}

fn text_splice(
    field: &MergeField,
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

/// Frames as one self-describing byte string, each behind its `u32` length.
///
/// The same shape `MergeField::checkpoint_bytes` writes and `admit` accepts beside a bare frame.
fn container(frames: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for frame in frames {
        let length = u32::try_from(frame.len()).unwrap_or(0);
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(frame);
    }
    out
}

fn parse_json(text: &str) -> Result<JsonValue, StorageError> {
    serde_json::from_str(text).map_err(|error| StorageError::Unsatisfiable(error.to_string()))
}

/// Author one canonical intent into the field, returning the group it wrote.
///
/// `None` is an intent that authored nothing. An initializer whose seed is already the kind's
/// empty value contributes no operations, and a group with no operations has no encoding — the
/// empty field is what that seed means, so there is nothing to record.
fn author_operations(
    field: &mut MergeField,
    kind: MergeFieldKind,
    actor: [u8; 16],
    counter: Option<u64>,
    epoch: u64,
    operations: &[AuthoredOperation],
) -> Result<Vec<u8>, StorageError> {
    match counter {
        Some(counter) => field.author_reserved(kind, actor, counter, epoch, operations),
        None => field.author(kind, actor, epoch, operations),
    }
}

pub(crate) fn apply_repository_intent(
    field: &mut MergeField,
    kind: MergeFieldKind,
    actor_id: &str,
    epoch: u64,
    reserved_counter: Option<u64>,
    intent: &MergeRepositoryIntentKind,
) -> Result<Option<Vec<u8>>, StorageError> {
    let actor = actor_id_bytes(actor_id).ok_or_else(|| {
        StorageError::Unsatisfiable(
            "merge actor ID must be a nonzero lowercase 32-hex string".to_owned(),
        )
    })?;
    match intent {
        MergeRepositoryIntentKind::Initializer { value } => {
            if actor != SEED_ACTOR || !field.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "merge initializer requires the empty document and reserved seed actor"
                        .to_owned(),
                ));
            }
            let operations = seed_operations(kind, value)?;
            if operations.is_empty() {
                return Ok(None);
            }
            field.author(kind, SEED_ACTOR, epoch, &operations).map(Some)
        }
        MergeRepositoryIntentKind::Operation(operation) => {
            if actor == SEED_ACTOR {
                return Err(StorageError::Unsatisfiable(
                    "merge operation cannot use the reserved seed actor".to_owned(),
                ));
            }
            // A structural update arrives already authored, by an application-owned field rather
            // than by this store. It is admitted as it stands: re-authoring it would mint a second
            // identity for operations that already have one, which is the divergence no merge heals.
            if let MergeOperation::FieldMerge { update } = operation {
                field.validate_update(kind, update)?;
                field.admit(update)?;
                return Ok(Some(update.clone()));
            }
            let operations = field_operations(field, kind, operation)?;
            author_operations(field, kind, actor, reserved_counter, epoch, &operations).map(Some)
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
                Some(field.author(kind, SEED_ACTOR, epoch, &seeded)?)
            };
            let operations = field_operations(field, kind, operation)?;
            let frame =
                author_operations(field, kind, actor, reserved_counter, epoch, &operations)?;
            // Both groups travel, seed first. The operation anchors to a scalar the seed created,
            // so a peer handed only the second frame cannot place it and reads the field as empty.
            Ok(Some(match seed_frame {
                None => frame,
                Some(seed_frame) => container(&[&seed_frame, &frame]),
            }))
        }
    }
}

/// The actor that authored one structural update.
///
/// A group names exactly one author, and that author is the group's own identity rather than
/// whichever device relayed it: attributing a relayed group to the relay would let two devices mint
/// operations under one `(actor, counter)` and diverge permanently.
///
/// The update is a bare frame or a container of them, the same two shapes [`MergeField::admit`]
/// already takes, because one authored edit is one group but a re-offer is however many groups
/// durable state is missing — and two groups cannot be merged into one without changing their
/// identities. Every frame in a container must name the same author, since the effect is attributed
/// to one and a container spanning two would attribute half of itself to the wrong peer.
pub(crate) fn update_actor(update: &[u8]) -> Result<String, StorageError> {
    let mut actor: Option<String> = None;
    for frame in update_frames(update)? {
        let group = merge::decode_group(frame).map_err(|error| {
            StorageError::Unsatisfiable(format!("merge group is not canonical: {error:?}"))
        })?;
        if group.actor_id == crate::field::state::hex(&SEED_ACTOR) {
            return Err(StorageError::Unsatisfiable(
                "an authored group cannot use the reserved seed actor".to_owned(),
            ));
        }
        match &actor {
            None => actor = Some(group.actor_id),
            Some(held) if *held == group.actor_id => {}
            Some(_) => {
                return Err(StorageError::Unsatisfiable(
                    "a merge update cannot carry groups from more than one actor".to_owned(),
                ));
            }
        }
    }
    actor.ok_or_else(|| {
        StorageError::Unsatisfiable("a merge update must carry at least one group".to_owned())
    })
}

pub(crate) fn update_change_origin(
    update: &[u8],
    source: merge::change::OriginSource,
) -> Result<merge::change::ChangeOrigin, StorageError> {
    let group = update_frames(update)?
        .into_iter()
        .next_back()
        .ok_or_else(|| {
            StorageError::Unsatisfiable("a merge update must carry at least one group".to_owned())
        })
        .and_then(|frame| {
            merge::decode_group(frame).map_err(|error| {
                StorageError::Unsatisfiable(format!("merge group is not canonical: {error:?}"))
            })
        })?;
    match group.operations.as_slice() {
        [merge::protocol::Operation::GroupVisibilityAssign {
            group_id, visible, ..
        }] => Ok(merge::change::ChangeOrigin::Visibility(
            merge::change::VisibilityOrigin {
                source,
                group_kind: merge::change::VisibilityKindTag::Visibility,
                group_id: group.id,
                target_group_id: group_id.clone(),
                visible: *visible,
            },
        )),
        operations
            if operations.iter().all(|operation| {
                !matches!(
                    operation,
                    merge::protocol::Operation::GroupVisibilityAssign { .. }
                )
            }) =>
        {
            Ok(merge::change::ChangeOrigin::Ordinary(
                merge::change::OrdinaryOrigin {
                    source,
                    group_kind: merge::change::OrdinaryKindTag::Ordinary,
                    group_id: group.id,
                },
            ))
        }
        _ => Err(StorageError::Unsatisfiable(
            "a merge visibility update must contain one visibility assignment".to_owned(),
        )),
    }
}

/// The frames one update carries: itself, or each frame a length-prefixed container holds.
///
/// A complete group is structurally distinct from a length-delimited container.
pub(crate) fn update_frames(update: &[u8]) -> Result<Vec<&[u8]>, StorageError> {
    if merge::decode_group_id(update).is_ok() {
        return Ok(vec![update]);
    }
    let mut frames = Vec::new();
    let mut at = 0usize;
    while at < update.len() {
        if at + 4 > update.len() {
            return Err(StorageError::Unsatisfiable(
                "merge update is truncated".to_owned(),
            ));
        }
        let length =
            u32::from_be_bytes([update[at], update[at + 1], update[at + 2], update[at + 3]])
                as usize;
        at += 4;
        let end = at.checked_add(length).ok_or_else(|| {
            StorageError::Unsatisfiable("merge update length overflows".to_owned())
        })?;
        if end > update.len() {
            return Err(StorageError::Unsatisfiable(
                "merge update frame runs past its end".to_owned(),
            ));
        }
        frames.push(&update[at..end]);
        at = end;
    }
    Ok(frames)
}

pub(crate) fn merge_doc_value(
    field: &MergeField,
    kind: MergeFieldKind,
) -> Result<JsonValue, StorageError> {
    if field.is_empty() {
        return Ok(empty_value(kind));
    }
    field.value_json(kind)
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

#[cfg(test)]
mod field_tests {
    use super::*;
    use crate::types::MergeRepositoryIntentKind;

    const ACTOR_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1";
    const ACTOR_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb2";
    const ACTOR_BELOW_SEED: &str = "00000000000000000000000000000001";

    fn splice(index: i64, delete: i64, insert: &str) -> MergeOperation {
        MergeOperation::TextSplice {
            index,
            delete,
            insert: insert.to_owned(),
        }
    }

    fn apply(
        field: &mut MergeField,
        kind: MergeFieldKind,
        actor_id: &str,
        operation: MergeOperation,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(apply_repository_intent(
            field,
            kind,
            actor_id,
            0,
            None,
            &MergeRepositoryIntentKind::Operation(operation),
        )?
        .expect("an authored operation writes a group"))
    }

    fn value(field: &MergeField, kind: MergeFieldKind) -> JsonValue {
        merge_doc_value(field, kind).expect("materialize field value")
    }

    #[test]
    fn text_apply_then_materialize() {
        let mut field = MergeField::default();
        apply(
            &mut field,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(0, 0, "hello"),
        )
        .expect("apply text splice");
        assert_eq!(
            value(&field, MergeFieldKind::Text),
            JsonValue::from("hello")
        );
    }

    #[test]
    fn a_splice_at_index_zero_lands_before_the_text_already_there() {
        let mut field = MergeField::default();
        apply_repository_intent(
            &mut field,
            MergeFieldKind::Text,
            crate::field::SEED_ACTOR_ID,
            0,
            None,
            &MergeRepositoryIntentKind::Initializer {
                value: JsonValue::from("history"),
            },
        )
        .expect("seed the field");
        apply(
            &mut field,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(0, 0, "abc"),
        )
        .expect("splice at the front");
        assert_eq!(
            value(&field, MergeFieldKind::Text),
            JsonValue::from("abchistory"),
            "an index-addressed splice must land where the index says"
        );
        apply(
            &mut field,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(0, 0, "de"),
        )
        .expect("splice at the front again");
        assert_eq!(
            value(&field, MergeFieldKind::Text),
            JsonValue::from("deabchistory"),
            "a second front splice must land ahead of the first"
        );
        apply(&mut field, MergeFieldKind::Text, ACTOR_A, splice(0, 0, "f"))
            .expect("splice at the front a third time");
        assert_eq!(
            value(&field, MergeFieldKind::Text),
            JsonValue::from("fdeabchistory")
        );
    }

    #[test]
    fn sixty_four_front_splices_accumulate_at_the_front() {
        assert!(
            actor_id_bytes(ACTOR_BELOW_SEED).unwrap() < SEED_ACTOR
                && SEED_ACTOR < actor_id_bytes(ACTOR_A).unwrap()
        );
        for actor_id in [ACTOR_BELOW_SEED, ACTOR_A] {
            let mut field = MergeField::default();
            apply_repository_intent(
                &mut field,
                MergeFieldKind::Text,
                crate::field::SEED_ACTOR_ID,
                0,
                None,
                &MergeRepositoryIntentKind::Initializer {
                    value: JsonValue::from("history"),
                },
            )
            .expect("seed the field");
            for _ in 0..64 {
                apply(
                    &mut field,
                    MergeFieldKind::Text,
                    actor_id,
                    splice(0, 0, "x"),
                )
                .expect("splice at the front");
            }
            assert_eq!(
                value(&field, MergeFieldKind::Text),
                JsonValue::from(format!("{}history", "x".repeat(64))),
                "actor {actor_id}"
            );
        }
    }

    /// A seeded operation authors two groups, and both have to travel.
    ///
    /// The seed is its own group under the reserved actor so that two devices seeding the same
    /// plain value write identical bytes and the merge keeps one. Returning only the group that
    /// follows lost more than the seed: that group anchors to a scalar the seed created, so a peer
    /// replaying the push could not place it either and read the field as empty rather than
    /// unseeded.
    #[test]
    fn a_seeded_operation_pushes_every_group_it_authored() {
        let mut authored = MergeField::default();
        let returned = apply_repository_intent(
            &mut authored,
            MergeFieldKind::Text,
            ACTOR_A,
            0,
            None,
            &MergeRepositoryIntentKind::SeededOperation {
                operation: splice(7, 0, "!"),
                seed: JsonValue::from("history"),
            },
        )
        .expect("apply the seeded operation")
        .expect("a seeded operation authors an effect");

        // What a peer receiving only the pushed bytes would hold. The seed is authored under the
        // reserved actor as its own group, so a caller handed one frame cannot reconstruct it.
        let mut received = MergeField::default();
        received.admit(&returned).expect("admit the pushed frame");
        assert_eq!(
            value(&received, MergeFieldKind::Text),
            value(&authored, MergeFieldKind::Text),
            "every group a seeded operation authored has to reach the peer that replays it"
        );
    }

    #[test]
    fn counter_and_set_materialize() {
        let mut counter = MergeField::default();
        apply(
            &mut counter,
            MergeFieldKind::Count,
            ACTOR_A,
            MergeOperation::CountAdd { delta: 3.0 },
        )
        .expect("apply count add");
        assert_eq!(value(&counter, MergeFieldKind::Count), JsonValue::from(3.0));

        let mut set = MergeField::default();
        apply(
            &mut set,
            MergeFieldKind::Set,
            ACTOR_A,
            MergeOperation::SetAdd {
                value_json: r#""member""#.to_owned(),
            },
        )
        .expect("apply set add");
        assert_eq!(
            value(&set, MergeFieldKind::Set),
            serde_json::json!(["member"])
        );
    }

    #[test]
    fn counter_rejects_non_finite_delta() {
        let mut field = MergeField::default();
        let refused = apply(
            &mut field,
            MergeFieldKind::Count,
            ACTOR_A,
            MergeOperation::CountAdd {
                delta: f64::INFINITY,
            },
        );
        assert!(matches!(refused, Err(StorageError::Unsatisfiable(_))));
    }

    #[test]
    fn a_fractional_count_delta_is_refused_rather_than_truncated() {
        let mut field = MergeField::default();
        let refused = apply(
            &mut field,
            MergeFieldKind::Count,
            ACTOR_A,
            MergeOperation::CountAdd { delta: 2.5 },
        );
        // The native count is an exact integer sum, so a fractional delta has no representation.
        // Truncating it silently would make the field read as a number the caller never added.
        assert!(matches!(refused, Err(StorageError::Unsatisfiable(_))));
    }

    #[test]
    fn authored_operations_cannot_use_the_reserved_seed_actor() {
        let mut field = MergeField::default();
        let refused = apply(
            &mut field,
            MergeFieldKind::Text,
            crate::field::SEED_ACTOR_ID,
            splice(0, 0, "x"),
        );
        assert!(matches!(refused, Err(StorageError::Unsatisfiable(_))));
    }

    #[test]
    fn self_echo_merge_is_idempotent() {
        let mut field = MergeField::default();
        let frame = apply(
            &mut field,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(0, 0, "abc"),
        )
        .expect("apply text splice");
        let once = value(&field, MergeFieldKind::Text);
        field.admit(&frame).expect("re-admit the field's own group");
        assert_eq!(value(&field, MergeFieldKind::Text), once);
    }

    #[test]
    fn a_field_rejects_a_group_from_a_different_wire_epoch() {
        let mut field = MergeField::default();
        apply(
            &mut field,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(0, 0, "local"),
        )
        .expect("author local group");

        let mut foreign = MergeField::default();
        let frame = apply_repository_intent(
            &mut foreign,
            MergeFieldKind::Text,
            ACTOR_B,
            1,
            None,
            &MergeRepositoryIntentKind::Operation(splice(0, 0, "foreign")),
        )
        .expect("author foreign group")
        .expect("foreign operation writes a group");

        assert!(field.admit(&frame).is_err());
        assert_eq!(
            value(&field, MergeFieldKind::Text),
            JsonValue::from("local")
        );
    }

    #[test]
    fn concurrent_text_edits_converge_by_merge() {
        let mut left = MergeField::default();
        let mut right = MergeField::default();
        let from_left = apply(
            &mut left,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(0, 0, "left"),
        )
        .expect("author on the left");
        let from_right = apply(
            &mut right,
            MergeFieldKind::Text,
            ACTOR_B,
            splice(0, 0, "right"),
        )
        .expect("author on the right");
        left.admit(&from_right).expect("merge right into left");
        right.admit(&from_left).expect("merge left into right");
        assert_eq!(
            value(&left, MergeFieldKind::Text),
            value(&right, MergeFieldKind::Text),
            "concurrent edits must converge whichever side merged which"
        );
    }

    #[test]
    fn merge_order_does_not_change_the_value() {
        let mut first = MergeField::default();
        let mut second = MergeField::default();
        let mut source = MergeField::default();
        let one = apply(
            &mut source,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(0, 0, "one"),
        )
        .expect("author one");
        let two = apply(
            &mut source,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(3, 0, "two"),
        )
        .expect("author two");
        first.admit(&one).expect("admit one");
        first.admit(&two).expect("admit two");
        second.admit(&two).expect("admit two first");
        second.admit(&one).expect("admit one second");
        assert_eq!(
            value(&first, MergeFieldKind::Text),
            value(&second, MergeFieldKind::Text)
        );
    }

    #[test]
    fn a_seeded_operation_starts_from_the_supplied_value() {
        let mut field = MergeField::default();
        apply_repository_intent(
            &mut field,
            MergeFieldKind::Count,
            ACTOR_A,
            0,
            None,
            &MergeRepositoryIntentKind::SeededOperation {
                operation: MergeOperation::CountAdd { delta: 2.0 },
                seed: JsonValue::from(5.0),
            },
        )
        .expect("apply seeded count");
        assert_eq!(value(&field, MergeFieldKind::Count), JsonValue::from(7.0));
    }

    #[test]
    fn an_empty_field_reads_as_its_kinds_empty_value() {
        let field = MergeField::default();
        assert_eq!(value(&field, MergeFieldKind::Text), JsonValue::from(""));
        assert_eq!(value(&field, MergeFieldKind::Count), JsonValue::from(0));
        assert_eq!(value(&field, MergeFieldKind::Set), serde_json::json!([]));
    }

    /// A re-offer carries however many groups durable state is missing, and they cannot be merged
    /// into one without changing their identities, so the update it offers is a container.
    #[test]
    fn an_update_carrying_several_groups_is_attributed_to_their_one_author() {
        let mut source = MergeField::default();
        let one = apply(
            &mut source,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(0, 0, "one"),
        )
        .expect("author one");
        let two = apply(
            &mut source,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(3, 0, "two"),
        )
        .expect("author two");
        let actor = update_actor(&container(&[&one, &two])).expect("attribute the container");
        assert_eq!(actor, update_actor(&one).expect("attribute one frame"));
    }

    #[test]
    fn an_update_spanning_two_authors_is_refused() {
        let mut source = MergeField::default();
        let mine = apply(
            &mut source,
            MergeFieldKind::Text,
            ACTOR_A,
            splice(0, 0, "mine"),
        )
        .expect("author mine");
        let theirs = apply(
            &mut source,
            MergeFieldKind::Text,
            ACTOR_B,
            splice(4, 0, "theirs"),
        )
        .expect("author theirs");
        let error = update_actor(&container(&[&mine, &theirs])).expect_err("refuse two authors");
        assert!(format!("{error:?}").contains("more than one actor"));
    }

    #[test]
    fn an_update_carrying_no_group_is_refused() {
        update_actor(&[]).expect_err("refuse an empty update");
    }
}
