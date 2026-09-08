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
        CrdtFieldKind::Doc => {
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
            // The native count is an exact integer sum. `as i64` would take a fractional delta by
            // truncation and an out-of-range one by saturation, either of which makes the field
            // read as a number nobody added, so both are refused here instead.
            if delta.fract() != 0.0 {
                return Err(StorageError::Unsatisfiable(
                    "count delta must be a whole number".to_owned(),
                ));
            }
            if *delta < i64::MIN as f64 || *delta > i64::MAX as f64 {
                return Err(StorageError::Unsatisfiable(
                    "count delta is outside the representable range".to_owned(),
                ));
            }
            // The sum, not just the delta: two deltas that are each representable can still leave
            // the range together, and a count that cannot be read back as a number is a field the
            // application can no longer see.
            let current = crdt_doc_value(field, CrdtFieldKind::Count)?
                .as_f64()
                .unwrap_or(0.0);
            let total = current + *delta;
            if !total.is_finite() || total < i64::MIN as f64 || total > i64::MAX as f64 {
                return Err(StorageError::Unsatisfiable(
                    "count result must be a finite number".to_owned(),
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

/// Frames as one self-describing byte string, each behind its `u32` length.
///
/// The same shape `CrdtField::checkpoint_bytes` writes and `admit` accepts beside a bare frame.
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
pub(crate) fn apply_repository_intent(
    field: &mut CrdtField,
    kind: CrdtFieldKind,
    peer_id: &str,
    intent: &CrdtRepositoryIntentKind,
) -> Result<Option<Vec<u8>>, StorageError> {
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
            if operations.is_empty() {
                return Ok(None);
            }
            field.author(kind, SEED_ACTOR, epoch, &operations).map(Some)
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
            if let CrdtOperation::DocApply { update } = operation {
                if kind != CrdtFieldKind::Doc {
                    return Err(StorageError::Unsatisfiable(
                        "crdt op does not match field kind".to_owned(),
                    ));
                }
                field.admit(update)?;
                return Ok(Some(update.clone()));
            }
            let operations = field_operations(field, kind, operation)?;
            field.author(kind, actor, epoch, &operations).map(Some)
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
            let seed_frame = if seeded.is_empty() {
                None
            } else {
                Some(field.author(kind, SEED_ACTOR, epoch, &seeded)?)
            };
            let operations = field_operations(field, kind, operation)?;
            let frame = field.author(kind, actor, epoch, &operations)?;
            // Both groups travel, seed first. The operation anchors to a scalar the seed created,
            // so a peer handed only the second frame cannot place it and reads the field as empty.
            Ok(Some(match seed_frame {
                None => frame,
                Some(seed_frame) => container(&[&seed_frame, &frame]),
            }))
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

#[cfg(test)]
mod field_tests {
    use super::*;
    use crate::types::CrdtRepositoryIntentKind;

    const PEER_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1";
    const PEER_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb2";
    /// A legacy numeric peer, whose hashed actor sorts below the reserved seed actor.
    const PEER_BELOW_SEED: &str = "7";

    fn splice(index: i64, delete: i64, insert: &str) -> CrdtOperation {
        CrdtOperation::TextSplice {
            index,
            delete,
            insert: insert.to_owned(),
        }
    }

    fn apply(
        field: &mut CrdtField,
        kind: CrdtFieldKind,
        peer: &str,
        operation: CrdtOperation,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(apply_repository_intent(
            field,
            kind,
            peer,
            &CrdtRepositoryIntentKind::Operation(operation),
        )?
        .expect("an authored operation writes a group"))
    }

    fn value(field: &CrdtField, kind: CrdtFieldKind) -> JsonValue {
        crdt_doc_value(field, kind).expect("materialize field value")
    }

    #[test]
    fn text_apply_then_materialize() {
        let mut field = CrdtField::default();
        apply(
            &mut field,
            CrdtFieldKind::Text,
            PEER_A,
            splice(0, 0, "hello"),
        )
        .expect("apply text splice");
        assert_eq!(value(&field, CrdtFieldKind::Text), JsonValue::from("hello"));
    }

    #[test]
    fn a_splice_at_index_zero_lands_before_the_text_already_there() {
        let mut field = CrdtField::default();
        apply_repository_intent(
            &mut field,
            CrdtFieldKind::Text,
            crate::crdt::SEED_PEER_TEXT,
            &CrdtRepositoryIntentKind::Initializer {
                value: JsonValue::from("history"),
            },
        )
        .expect("seed the field");
        apply(&mut field, CrdtFieldKind::Text, PEER_A, splice(0, 0, "abc"))
            .expect("splice at the front");
        assert_eq!(
            value(&field, CrdtFieldKind::Text),
            JsonValue::from("abchistory"),
            "an index-addressed splice must land where the index says"
        );
        apply(&mut field, CrdtFieldKind::Text, PEER_A, splice(0, 0, "de"))
            .expect("splice at the front again");
        assert_eq!(
            value(&field, CrdtFieldKind::Text),
            JsonValue::from("deabchistory"),
            "a second front splice must land ahead of the first"
        );
        apply(&mut field, CrdtFieldKind::Text, PEER_A, splice(0, 0, "f"))
            .expect("splice at the front a third time");
        assert_eq!(
            value(&field, CrdtFieldKind::Text),
            JsonValue::from("fdeabchistory")
        );
    }

    /// Under both peer spellings, because one of them used to pass on an actor-byte accident.
    ///
    /// The splices and the seed are ordered by causal height, so which actor sorts above the
    /// reserved seed actor decides nothing. The straddle is asserted first: without it a later
    /// change to `actor_of` could put both peers on the same side of the seed and leave this
    /// reading as one case twice.
    #[test]
    fn sixty_four_front_splices_accumulate_at_the_front() {
        assert!(
            actor_of(PEER_BELOW_SEED) < SEED_ACTOR && SEED_ACTOR < actor_of(PEER_A),
            "the two peers must straddle the seed actor for this to test both tie-breaks"
        );
        for peer in [PEER_BELOW_SEED, PEER_A] {
            let mut field = CrdtField::default();
            apply_repository_intent(
                &mut field,
                CrdtFieldKind::Text,
                crate::crdt::SEED_PEER_TEXT,
                &CrdtRepositoryIntentKind::Initializer {
                    value: JsonValue::from("history"),
                },
            )
            .expect("seed the field");
            for _ in 0..64 {
                apply(&mut field, CrdtFieldKind::Text, peer, splice(0, 0, "x"))
                    .expect("splice at the front");
            }
            assert_eq!(
                value(&field, CrdtFieldKind::Text),
                JsonValue::from(format!("{}history", "x".repeat(64))),
                "peer {peer}"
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
        let mut authored = CrdtField::default();
        let returned = apply_repository_intent(
            &mut authored,
            CrdtFieldKind::Text,
            PEER_A,
            &CrdtRepositoryIntentKind::SeededOperation {
                operation: splice(7, 0, "!"),
                seed: JsonValue::from("history"),
            },
        )
        .expect("apply the seeded operation")
        .expect("a seeded operation authors an effect");

        // What a peer receiving only the pushed bytes would hold. The seed is authored under the
        // reserved actor as its own group, so a caller handed one frame cannot reconstruct it.
        let mut received = CrdtField::default();
        received.admit(&returned).expect("admit the pushed frame");
        assert_eq!(
            value(&received, CrdtFieldKind::Text),
            value(&authored, CrdtFieldKind::Text),
            "every group a seeded operation authored has to reach the peer that replays it"
        );
    }

    #[test]
    fn counter_and_set_materialize() {
        let mut counter = CrdtField::default();
        apply(
            &mut counter,
            CrdtFieldKind::Count,
            PEER_A,
            CrdtOperation::CountAdd { delta: 3.0 },
        )
        .expect("apply count add");
        assert_eq!(value(&counter, CrdtFieldKind::Count), JsonValue::from(3.0));

        let mut set = CrdtField::default();
        apply(
            &mut set,
            CrdtFieldKind::Set,
            PEER_A,
            CrdtOperation::SetAdd {
                value_json: r#""member""#.to_owned(),
            },
        )
        .expect("apply set add");
        assert_eq!(
            value(&set, CrdtFieldKind::Set),
            serde_json::json!(["member"])
        );
    }

    #[test]
    fn counter_rejects_non_finite_delta() {
        let mut field = CrdtField::default();
        let refused = apply(
            &mut field,
            CrdtFieldKind::Count,
            PEER_A,
            CrdtOperation::CountAdd {
                delta: f64::INFINITY,
            },
        );
        assert!(matches!(refused, Err(StorageError::Unsatisfiable(_))));
    }

    #[test]
    fn a_fractional_count_delta_is_refused_rather_than_truncated() {
        let mut field = CrdtField::default();
        let refused = apply(
            &mut field,
            CrdtFieldKind::Count,
            PEER_A,
            CrdtOperation::CountAdd { delta: 2.5 },
        );
        // The native count is an exact integer sum, so a fractional delta has no representation.
        // Truncating it silently would make the field read as a number the caller never added.
        assert!(matches!(refused, Err(StorageError::Unsatisfiable(_))));
    }

    #[test]
    fn authored_operations_cannot_use_the_reserved_seed_actor() {
        let mut field = CrdtField::default();
        let refused = apply(
            &mut field,
            CrdtFieldKind::Text,
            crate::crdt::SEED_PEER_TEXT,
            splice(0, 0, "x"),
        );
        assert!(matches!(refused, Err(StorageError::Unsatisfiable(_))));
    }

    #[test]
    fn self_echo_merge_is_idempotent() {
        let mut field = CrdtField::default();
        let frame = apply(&mut field, CrdtFieldKind::Text, PEER_A, splice(0, 0, "abc"))
            .expect("apply text splice");
        let once = value(&field, CrdtFieldKind::Text);
        field.admit(&frame).expect("re-admit the field's own group");
        assert_eq!(value(&field, CrdtFieldKind::Text), once);
    }

    #[test]
    fn concurrent_text_edits_converge_by_merge() {
        let mut left = CrdtField::default();
        let mut right = CrdtField::default();
        let from_left = apply(&mut left, CrdtFieldKind::Text, PEER_A, splice(0, 0, "left"))
            .expect("author on the left");
        let from_right = apply(
            &mut right,
            CrdtFieldKind::Text,
            PEER_B,
            splice(0, 0, "right"),
        )
        .expect("author on the right");
        left.admit(&from_right).expect("merge right into left");
        right.admit(&from_left).expect("merge left into right");
        assert_eq!(
            value(&left, CrdtFieldKind::Text),
            value(&right, CrdtFieldKind::Text),
            "concurrent edits must converge whichever side merged which"
        );
    }

    #[test]
    fn merge_order_does_not_change_the_value() {
        let mut first = CrdtField::default();
        let mut second = CrdtField::default();
        let mut source = CrdtField::default();
        let one = apply(
            &mut source,
            CrdtFieldKind::Text,
            PEER_A,
            splice(0, 0, "one"),
        )
        .expect("author one");
        let two = apply(
            &mut source,
            CrdtFieldKind::Text,
            PEER_A,
            splice(3, 0, "two"),
        )
        .expect("author two");
        first.admit(&one).expect("admit one");
        first.admit(&two).expect("admit two");
        second.admit(&two).expect("admit two first");
        second.admit(&one).expect("admit one second");
        assert_eq!(
            value(&first, CrdtFieldKind::Text),
            value(&second, CrdtFieldKind::Text)
        );
    }

    #[test]
    fn a_seeded_operation_starts_from_the_supplied_value() {
        let mut field = CrdtField::default();
        apply_repository_intent(
            &mut field,
            CrdtFieldKind::Count,
            PEER_A,
            &CrdtRepositoryIntentKind::SeededOperation {
                operation: CrdtOperation::CountAdd { delta: 2.0 },
                seed: JsonValue::from(5.0),
            },
        )
        .expect("apply seeded count");
        assert_eq!(value(&field, CrdtFieldKind::Count), JsonValue::from(7.0));
    }

    #[test]
    fn an_empty_field_reads_as_its_kinds_empty_value() {
        let field = CrdtField::default();
        assert_eq!(value(&field, CrdtFieldKind::Text), JsonValue::from(""));
        assert_eq!(value(&field, CrdtFieldKind::Count), JsonValue::from(0));
        assert_eq!(value(&field, CrdtFieldKind::Set), serde_json::json!([]));
    }
}
