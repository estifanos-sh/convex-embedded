//! Hydrating, authoring, and reading one merge field through the Convex-native engine.
//!
//! The durable representation is canonical group frames. Every effect payload is one
//! group; a checkpoint is the groups it folds, carried verbatim. That is what lets a peer check
//! what it received: there is one encoding of a group, and the bytes a device hashed are the bytes
//! every other device merges.

use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};

use crate::error::StorageError;
use crate::field::state::{actor_id_bytes, empty_shaped, hex, MergeField, SEED_ACTOR};
use crate::field::MergeAuthorPlan;
use crate::types::{
    MergeCheckpoint, MergeEffectRecord, MergeEffectStatus, MergeFieldKind, MergeFieldManifest,
    MergeOperation, MergeRepositoryIntentKind,
};
use merge::{checkpoint::Checkpoint, protocol::CanonicalValue, AuthoredOperation};

/// Rebuild a field from its checkpoint and the effects after it.
///
/// The effect metadata is checked before any of it is merged: a payload whose hash disagrees with
/// its record is not this effect, and merging it would put a group into the field under an identity
/// that names different bytes everywhere else.
pub(crate) fn hydrate_field(
    manifest: &MergeFieldManifest,
    lineage: [u8; 32],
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
    let mut field = MergeField::default().scoped(lineage);
    if let Some(checkpoint) = checkpoint {
        if hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash {
            return Err(StorageError::Unsatisfiable(
                "merge checkpoint hash mismatch".to_owned(),
            ));
        }
        bytes = checkpoint.bytes.len();
        if !checkpoint.bytes.is_empty() {
            field.admit_hydrated(manifest.kind, &checkpoint.bytes)?;
        }
        if !checkpoint.learned.is_empty() {
            field.learn_encoded(manifest.kind, &checkpoint.learned)?;
        }
    }

    let mut imported_pending = false;
    let mut prior_applied_cursor = checkpoint.and_then(|value| value.through_cursor.as_deref());
    for effect in effects {
        if effect.kind != manifest.kind
            || effect.epoch != manifest.epoch
            || hex(&Sha256::digest(&effect.payload)) != effect.hash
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
                if imported_pending || prior_applied_cursor.is_some_and(|prior| cursor < prior) {
                    return Err(StorageError::Unsatisfiable(
                        "applied merge effects are not append-cursor ordered".to_owned(),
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
        field.admit_hydrated(manifest.kind, &effect.payload)?;
    }
    Ok(field)
}

/// One canonical JSON value as the engine's value model.
fn canonical(value: &JsonValue) -> CanonicalValue {
    match value {
        JsonValue::Null => CanonicalValue::Null,
        JsonValue::Bool(value) => CanonicalValue::Boolean { value: *value },
        JsonValue::String(value) => CanonicalValue::String {
            value: value.clone(),
        },
        // A JSON number is a Convex float64, integral or not: an int64 is spelled `$integer`. It
        // keeps its bits, because a decimal rendering of a float round-trips differently on a
        // different platform and these bytes are compared across replicas.
        JsonValue::Number(number) => CanonicalValue::Float {
            bits: format!("{:016x}", number.as_f64().unwrap_or(0.0).to_bits()),
        },
        JsonValue::Object(entries) if entries.len() == 1 => {
            match entries
                .iter()
                .next()
                .map(|(key, value)| (key.as_str(), value.as_str()))
            {
                Some(("$integer", Some(encoded))) => {
                    tagged(encoded).map_or(CanonicalValue::Null, |bytes| CanonicalValue::Integer {
                        value: i64::from_le_bytes(bytes).to_string(),
                    })
                }
                Some(("$float", Some(encoded))) => {
                    tagged(encoded).map_or(CanonicalValue::Null, |bytes| CanonicalValue::Float {
                        bits: format!("{:016x}", f64::from_le_bytes(bytes).to_bits()),
                    })
                }
                Some(("$bytes", Some(encoded))) => CanonicalValue::Bytes {
                    base64: encoded.to_owned(),
                },
                _ => object(entries),
            }
        }
        JsonValue::Array(items) => CanonicalValue::Array {
            items: items.iter().map(canonical).collect(),
        },
        JsonValue::Object(entries) => object(entries),
    }
}

fn object(entries: &serde_json::Map<String, JsonValue>) -> CanonicalValue {
    CanonicalValue::Object {
        entries: entries
            .iter()
            .map(|(key, value)| merge::protocol::ObjectEntry {
                key: key.clone(),
                value: canonical(value),
            })
            .collect(),
    }
}

/// The eight little-endian bytes a Convex `$integer` or `$float` spells in base64.
fn tagged(encoded: &str) -> Option<[u8; 8]> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?
        .try_into()
        .ok()
}

/// The scalars one insertion may hold: its last scalar's offset is a `u16` of at most 32,767.
const MAX_INSERTED_SCALARS: usize = 65_536;

/// A text seed as consecutive insertions of the seed group, each anchored after the last scalar of
/// the one before, so a text longer than one insertion may hold is still one canonical seed.
fn text_seed(text: &str) -> Vec<AuthoredOperation> {
    let scalars: Vec<char> = text.chars().collect();
    let mut operations = Vec::new();
    let mut after = None;
    for (ordinal, run) in scalars.chunks(MAX_INSERTED_SCALARS).enumerate() {
        operations.push(AuthoredOperation::TextInsert {
            container: None,
            after,
            text: run.iter().collect(),
        });
        let mut last = [0_u8; 28];
        last[..16].copy_from_slice(&SEED_ACTOR);
        last[24..26].copy_from_slice(&u16::try_from(ordinal).unwrap_or(u16::MAX).to_be_bytes());
        last[26..].copy_from_slice(
            &u16::try_from(run.len() - 1)
                .unwrap_or(u16::MAX)
                .to_be_bytes(),
        );
        after = Some(last);
    }
    operations
}

/// The operations that seed a field with the plain value it held before it became collaborative.
fn seed_operations(
    kind: MergeFieldKind,
    seed: &JsonValue,
) -> Result<Vec<AuthoredOperation>, StorageError> {
    Ok(match kind {
        MergeFieldKind::Text => seed
            .as_str()
            .or_else(|| seed.get("text").and_then(JsonValue::as_str))
            .map_or_else(Vec::new, text_seed),
        MergeFieldKind::Count => match seed.as_f64().filter(|value| *value != 0.0) {
            None => Vec::new(),
            Some(value) => vec![AuthoredOperation::CountAdd {
                container: None,
                delta: format!("{}", whole(value, "count seed")?),
            }],
        },
        MergeFieldKind::Set => seed.as_array().map_or_default(|members| {
            members
                .iter()
                .map(|member| AuthoredOperation::SetAdd {
                    container: None,
                    value: canonical(member),
                })
                .collect()
        }),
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

/// The group a store-authored operation writes: a mutation's plan, executed whole.
fn authored_operation(
    field: &mut MergeField,
    kind: MergeFieldKind,
    actor: [u8; 16],
    counter: Option<u64>,
    epoch: u64,
    operation: &MergeOperation,
) -> Result<Vec<u8>, StorageError> {
    match operation {
        MergeOperation::Plan { plan, .. } => {
            let frame = field.author_plan(
                kind,
                actor,
                counter,
                epoch,
                MergeAuthorPlan::from_json(plan)?,
            )?;
            // A count that cannot be read back as a number is a field the application can no
            // longer see, so the sum an edit reaches must stay inside i64.
            if kind == MergeFieldKind::Count && i64::try_from(field.count()?).is_err() {
                return Err(StorageError::Unsatisfiable(
                    "count result is outside the representable range".to_owned(),
                ));
            }
            Ok(frame)
        }
        // An update authored elsewhere is admitted as it stands: re-authoring it would mint a
        // second identity for operations that already have one, which no merge heals.
        MergeOperation::FieldMerge { update } => {
            field.admit(kind, update)?;
            Ok(update.clone())
        }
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
        MergeRepositoryIntentKind::Initializer { value, plan } => {
            if actor != SEED_ACTOR || !field.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "merge initializer requires the empty document and reserved seed actor"
                        .to_owned(),
                ));
            }
            if let Some(plan) = plan {
                return field
                    .author_plan(
                        kind,
                        SEED_ACTOR,
                        None,
                        epoch,
                        MergeAuthorPlan::from_json(plan)?,
                    )
                    .map(Some);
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
            authored_operation(field, kind, actor, reserved_counter, epoch, operation).map(Some)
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
            let frame = authored_operation(field, kind, actor, reserved_counter, epoch, operation)?;
            // Both groups travel, seed first. The operation anchors to a scalar the seed created,
            // so a peer handed only the second frame cannot place it and reads the field as empty.
            Ok(Some(match seed_frame {
                None => frame,
                Some(seed_frame) => Checkpoint::new(vec![&seed_frame, &frame]).encode(),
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
/// Every non-seed actor an update's groups name, each once.
pub(crate) fn update_actors(update: &[u8]) -> Result<Vec<String>, StorageError> {
    let mut actors = Vec::new();
    for frame in update_frames(update)? {
        let group = merge::decode_group(frame).map_err(|error| {
            StorageError::Unsatisfiable(format!("merge group is not canonical: {error:?}"))
        })?;
        if group.actor_id != hex(&SEED_ACTOR) && !actors.contains(&group.actor_id) {
            actors.push(group.actor_id);
        }
    }
    Ok(actors)
}

pub(crate) fn update_actor(update: &[u8]) -> Result<String, StorageError> {
    let mut actor: Option<String> = None;
    for frame in update_frames(update)? {
        let group = merge::decode_group(frame).map_err(|error| {
            StorageError::Unsatisfiable(format!("merge group is not canonical: {error:?}"))
        })?;
        if group.actor_id == hex(&SEED_ACTOR) {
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
    Ok(merge::change::ChangeOrigin::Ordinary(
        merge::change::OrdinaryOrigin {
            source,
            group_kind: merge::change::OrdinaryKindTag::Ordinary,
            group_id: group.id,
        },
    ))
}

/// The frames one update carries: itself, or each frame a length-prefixed container holds.
///
/// A complete group is structurally distinct from a length-delimited container.
pub(crate) fn update_frames(update: &[u8]) -> Result<Vec<&[u8]>, StorageError> {
    Ok(merge::Update::decode(update)
        .map_err(|error| StorageError::Inadmissible(error.refusal()))?
        .frames())
}

/// Each group id an update's `frames` carry, at the position of its last frame; a frame that does
/// not decode names none.
pub(crate) fn update_positions(frames: &[&[u8]]) -> merge::hash::HashMap<String, usize> {
    frames
        .iter()
        .enumerate()
        .filter_map(|(at, frame)| Some((merge::decode_group(frame).ok()?.id, at)))
        .collect()
}

pub(crate) fn merge_doc_value(
    field: &MergeField,
    kind: MergeFieldKind,
    shape: Option<&JsonValue>,
) -> Result<JsonValue, StorageError> {
    if field.is_empty() {
        return Ok(empty_shaped(kind, shape));
    }
    field.value_json_shaped(kind, shape)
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

    fn plan(commands: &JsonValue) -> MergeOperation {
        MergeOperation::Plan {
            plan: serde_json::json!({"commands": commands, "result": {"type": "null"}}).to_string(),
            group: None,
        }
    }

    /// Text inserted at one end of the root.
    fn insert(at: &str, text: &str) -> MergeOperation {
        plan(&serde_json::json!([{
            "type": "textInsert", "slot": 0, "target": {"type": "root"},
            "anchor": {"type": at}, "text": text,
        }]))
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
        merge_doc_value(field, kind, None).expect("materialize field value")
    }

    #[test]
    fn a_text_seed_longer_than_one_insertion_seeds_the_whole_text() {
        let text: String = "é".repeat(70_000) + "end";
        let mut field = MergeField::default();
        let update = apply_repository_intent(
            &mut field,
            MergeFieldKind::Text,
            &hex(&SEED_ACTOR),
            0,
            None,
            &MergeRepositoryIntentKind::Initializer {
                value: JsonValue::from(text.clone()),
                plan: None,
            },
        )
        .expect("seed a long text")
        .expect("a seed writes a group");
        assert_eq!(
            value(&field, MergeFieldKind::Text),
            JsonValue::from(text.clone())
        );
        let mut peer = MergeField::default();
        peer.admit(MergeFieldKind::Text, &update)
            .expect("a peer admits the seed");
        assert_eq!(value(&peer, MergeFieldKind::Text), JsonValue::from(text));
    }

    #[test]
    fn text_apply_then_materialize() {
        let mut field = MergeField::default();
        apply(
            &mut field,
            MergeFieldKind::Text,
            ACTOR_A,
            insert("start", "hello"),
        )
        .expect("apply text insert");
        assert_eq!(
            value(&field, MergeFieldKind::Text),
            JsonValue::from("hello")
        );
    }

    #[test]
    fn an_insert_at_the_start_lands_before_the_text_already_there() {
        let mut field = MergeField::default();
        apply_repository_intent(
            &mut field,
            MergeFieldKind::Text,
            crate::field::SEED_ACTOR_ID,
            0,
            None,
            &MergeRepositoryIntentKind::Initializer {
                value: JsonValue::from("history"),
                plan: None,
            },
        )
        .expect("seed the field");
        apply(
            &mut field,
            MergeFieldKind::Text,
            ACTOR_A,
            insert("start", "abc"),
        )
        .expect("insert at the start");
        assert_eq!(
            value(&field, MergeFieldKind::Text),
            JsonValue::from("abchistory"),
            "an insert at the start must land before the text there"
        );
        apply(
            &mut field,
            MergeFieldKind::Text,
            ACTOR_A,
            insert("start", "de"),
        )
        .expect("insert at the start again");
        assert_eq!(
            value(&field, MergeFieldKind::Text),
            JsonValue::from("deabchistory"),
            "a second insert at the start must land ahead of the first"
        );
        apply(
            &mut field,
            MergeFieldKind::Text,
            ACTOR_A,
            insert("start", "f"),
        )
        .expect("insert at the start a third time");
        assert_eq!(
            value(&field, MergeFieldKind::Text),
            JsonValue::from("fdeabchistory")
        );
    }

    #[test]
    fn sixty_four_inserts_at_the_start_accumulate_at_the_front() {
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
                    plan: None,
                },
            )
            .expect("seed the field");
            for _ in 0..64 {
                apply(
                    &mut field,
                    MergeFieldKind::Text,
                    actor_id,
                    insert("start", "x"),
                )
                .expect("insert at the start");
            }
            assert_eq!(
                value(&field, MergeFieldKind::Text),
                JsonValue::from(format!("{}history", "x".repeat(64))),
                "actor {actor_id}"
            );
        }
    }

    /// A forwarded update reaching a field this replica has never held arrives with the row's
    /// plain value as its seed. The update is already authored: it is admitted over the seed, never
    /// refused for not being an operation this store can author.
    #[test]
    fn a_forwarded_update_is_admitted_over_an_empty_seed() {
        let mut authored = MergeField::default();
        let update = apply_repository_intent(
            &mut authored,
            MergeFieldKind::Text,
            ACTOR_A,
            0,
            None,
            &MergeRepositoryIntentKind::Operation(insert("start", "title")),
        )
        .expect("author on the leader")
        .expect("an authored update");
        let mut follower = MergeField::default();
        let returned = apply_repository_intent(
            &mut follower,
            MergeFieldKind::Text,
            ACTOR_B,
            0,
            None,
            &MergeRepositoryIntentKind::SeededOperation {
                operation: MergeOperation::FieldMerge {
                    update: update.clone(),
                },
                seed: JsonValue::from(""),
            },
        )
        .expect("admit the forwarded update")
        .expect("the forwarded update travels");
        assert_eq!(returned, update);
        assert_eq!(
            value(&follower, MergeFieldKind::Text),
            JsonValue::from("title")
        );
    }

    /// A seeded operation may anchor on a scalar of its own seed: the seed group is what a read
    /// of the unseeded field located.
    #[test]
    fn a_seeded_operation_anchors_on_its_seed() {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&[0; 40]);
        bytes.extend_from_slice(&SEED_ACTOR);
        bytes.extend_from_slice(&[0; 10]);
        let token = crate::field::MergeToken {
            key: merge::token::IdentityTokenValue::key(&bytes),
            bytes,
        };
        let operation = plan(&serde_json::json!([{
            "type": "textInsert", "slot": 0, "target": {"type": "root"},
            "anchor": {"type": "after", "ref": {"type": "externalScalar", "selector": {
                "operationId": {"bytes": token.bytes, "key": token.key}, "scalarOffset": 6,
            }}},
            "text": "!",
        }]));
        let mut authored = MergeField::default();
        apply_repository_intent(
            &mut authored,
            MergeFieldKind::Text,
            ACTOR_A,
            0,
            Some(0),
            &MergeRepositoryIntentKind::SeededOperation {
                operation,
                seed: JsonValue::from("history"),
            },
        )
        .expect("apply the seeded operation");
        assert_eq!(
            value(&authored, MergeFieldKind::Text),
            JsonValue::from("history!")
        );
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
                operation: insert("end", "!"),
                seed: JsonValue::from("history"),
            },
        )
        .expect("apply the seeded operation")
        .expect("a seeded operation authors an effect");

        // What a peer receiving only the pushed bytes would hold. The seed is authored under the
        // reserved actor as its own group, so a caller handed one frame cannot reconstruct it.
        let mut received = MergeField::default();
        received
            .admit(MergeFieldKind::Text, &returned)
            .expect("admit the pushed frame");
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
            plan(&serde_json::json!([{
                "type": "countAdd", "slot": 0, "target": {"type": "root"}, "delta": "3",
            }])),
        )
        .expect("apply count add");
        assert_eq!(value(&counter, MergeFieldKind::Count), JsonValue::from(3.0));

        let mut set = MergeField::default();
        apply(
            &mut set,
            MergeFieldKind::Set,
            ACTOR_A,
            plan(&serde_json::json!([{
                "type": "setAdd", "slot": 0, "target": {"type": "root"},
                "value": {"type": "string", "value": "member"},
            }])),
        )
        .expect("apply set add");
        assert_eq!(
            value(&set, MergeFieldKind::Set),
            serde_json::json!(["member"])
        );
    }

    #[test]
    fn authored_operations_cannot_use_the_reserved_seed_actor() {
        let mut field = MergeField::default();
        let refused = apply(
            &mut field,
            MergeFieldKind::Text,
            crate::field::SEED_ACTOR_ID,
            insert("start", "x"),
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
            insert("start", "abc"),
        )
        .expect("apply text insert");
        let once = value(&field, MergeFieldKind::Text);
        field
            .admit(MergeFieldKind::Text, &frame)
            .expect("re-admit the field's own group");
        assert_eq!(value(&field, MergeFieldKind::Text), once);
    }

    #[test]
    fn a_field_rejects_a_group_from_a_different_wire_epoch() {
        let mut field = MergeField::default();
        apply(
            &mut field,
            MergeFieldKind::Text,
            ACTOR_A,
            insert("start", "local"),
        )
        .expect("author local group");

        let mut foreign = MergeField::default();
        let frame = apply_repository_intent(
            &mut foreign,
            MergeFieldKind::Text,
            ACTOR_B,
            1,
            None,
            &MergeRepositoryIntentKind::Operation(insert("start", "foreign")),
        )
        .expect("author foreign group")
        .expect("foreign operation writes a group");

        assert!(field.admit(MergeFieldKind::Text, &frame).is_err());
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
            insert("start", "left"),
        )
        .expect("author on the left");
        let from_right = apply(
            &mut right,
            MergeFieldKind::Text,
            ACTOR_B,
            insert("start", "right"),
        )
        .expect("author on the right");
        left.admit(MergeFieldKind::Text, &from_right)
            .expect("merge right into left");
        right
            .admit(MergeFieldKind::Text, &from_left)
            .expect("merge left into right");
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
            insert("start", "one"),
        )
        .expect("author one");
        let two = apply(
            &mut source,
            MergeFieldKind::Text,
            ACTOR_A,
            insert("end", "two"),
        )
        .expect("author two");
        first.admit(MergeFieldKind::Text, &one).expect("admit one");
        first.admit(MergeFieldKind::Text, &two).expect("admit two");
        second
            .admit(MergeFieldKind::Text, &two)
            .expect("admit two first");
        second
            .admit(MergeFieldKind::Text, &one)
            .expect("admit one second");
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
                operation: plan(&serde_json::json!([{
                    "type": "countAdd", "slot": 0, "target": {"type": "root"}, "delta": "2",
                }])),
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
            insert("start", "one"),
        )
        .expect("author one");
        let two = apply(
            &mut source,
            MergeFieldKind::Text,
            ACTOR_A,
            insert("end", "two"),
        )
        .expect("author two");
        let actor = update_actor(&Checkpoint::new(vec![&one, &two]).encode())
            .expect("attribute the container");
        assert_eq!(actor, update_actor(&one).expect("attribute one frame"));
    }

    #[test]
    fn an_update_spanning_two_authors_is_refused() {
        let mut source = MergeField::default();
        let mine = apply(
            &mut source,
            MergeFieldKind::Text,
            ACTOR_A,
            insert("start", "mine"),
        )
        .expect("author mine");
        let theirs = apply(
            &mut source,
            MergeFieldKind::Text,
            ACTOR_B,
            insert("end", "theirs"),
        )
        .expect("author theirs");
        let error = update_actor(&Checkpoint::new(vec![&mine, &theirs]).encode())
            .expect_err("refuse two authors");
        assert!(format!("{error:?}").contains("more than one actor"));
    }

    #[test]
    fn an_update_carrying_no_group_is_refused() {
        update_actor(&[]).expect_err("refuse an empty update");
    }
}
