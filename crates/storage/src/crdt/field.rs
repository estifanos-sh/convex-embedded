use std::fmt::Write;

use convex_loro::layout::FIELD_VALUE;
/// Reserved Loro peer for the deterministic plain-value SEED op (§8-A). A CRDT field can hold an
/// initial PLAIN value (e.g. `ctx.db.insert` set `body:"MID"`) that never entered Loro; the first
/// local CRDT edit must seed that base so a splice at index > 0 lands. Every client seeds the SAME
/// plain value under this SAME fixed peer, so the seed ops are byte-identical and Loro dedups them
/// on merge — the base is never duplicated. `create_peer_id` is carved to never return this value,
/// so a real client peer can never collide with the seed peer.
pub(crate) use convex_loro::layout::SEED_PEER;
use loro::{Container, ExportMode, LoroCounter, LoroDoc};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};

use super::{
    ensure_mergeable_counter, ensure_mergeable_set, ensure_mergeable_text, json_to_loro_field,
    loro_error, loro_value_to_json, parse_json_value, set_member_key, ROOT,
};
use crate::error::StorageError;
use crate::types::{
    CrdtCheckpoint, CrdtEffectRecord, CrdtEffectStatus, CrdtFieldKind, CrdtFieldManifest,
    CrdtOperation, CrdtRepositoryIntentKind,
};

pub(crate) fn hydrate_field(
    manifest: &CrdtFieldManifest,
    checkpoint: Option<&CrdtCheckpoint>,
    effects: &[CrdtEffectRecord],
    max_effects: usize,
    max_bytes: usize,
) -> Result<LoroDoc, StorageError> {
    if effects.len() > max_effects {
        return Err(StorageError::Unsatisfiable(
            "CRDT hydration exceeds its effect bound".to_owned(),
        ));
    }
    let mut bytes = 0usize;
    let doc = LoroDoc::new();
    if let Some(checkpoint) = checkpoint {
        if digest_hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash {
            return Err(StorageError::Unsatisfiable(
                "CRDT checkpoint hash mismatch".to_owned(),
            ));
        }
        bytes = checkpoint.bytes.len();
        doc.import(&checkpoint.bytes).map_err(loro_error)?;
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
        doc.import(&effect.payload).map_err(loro_error)?;
    }
    Ok(doc)
}

fn digest_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("writing to String cannot fail");
    }
    out
}

/// Seed a fresh field doc with its initial plain value under [`SEED_PEER`] (text → insert at 0,
/// counter → the plain number, set → each member). Deterministic across clients.
fn apply_seed(doc: &LoroDoc, kind: CrdtFieldKind, seed: &JsonValue) -> Result<(), StorageError> {
    let root = doc.get_map(ROOT);
    match kind {
        CrdtFieldKind::Loro => {
            let JsonValue::Object(entries) = seed else {
                return Err(StorageError::Unsatisfiable(
                    "loro initial value must be a JSON object".to_owned(),
                ));
            };
            for (key, value) in entries {
                root.insert(key, json_to_loro_field(value)?)
                    .map_err(loro_error)?;
            }
        }
        CrdtFieldKind::Text => {
            if let Some(text) = seed.as_str().filter(|text| !text.is_empty()) {
                ensure_mergeable_text(&root, FIELD_VALUE)?
                    .insert(0, text)
                    .map_err(loro_error)?;
            }
        }
        CrdtFieldKind::Count => {
            if let Some(value) = seed.as_f64() {
                let counter = ensure_mergeable_counter(&root, FIELD_VALUE)?;
                apply_counter_delta(&counter, value)?;
            }
        }
        CrdtFieldKind::Set => {
            if let JsonValue::Array(members) = seed {
                let set = ensure_mergeable_set(&root, FIELD_VALUE)?;
                for member in members {
                    set.insert(&set_member_key(member)?, json_to_loro_field(member)?)
                        .map_err(loro_error)?;
                }
            }
        }
    }
    Ok(())
}

/// Apply a signed counter delta, rejecting a non-finite delta or a result that overflowed to a
/// non-finite value so a poison operation is refused rather than silently dropped.
fn apply_counter_delta(counter: &LoroCounter, delta: f64) -> Result<(), StorageError> {
    if !delta.is_finite() {
        return Err(StorageError::Unsatisfiable(format!(
            "CRDT count delta must be finite, got {delta}"
        )));
    }
    if delta > 0.0 {
        counter.increment(delta).map_err(loro_error)?;
    } else if delta < 0.0 {
        counter.decrement(-delta).map_err(loro_error)?;
    }
    if !counter.get().is_finite() {
        return Err(StorageError::Unsatisfiable(format!(
            "CRDT count overflowed to a non-finite value: {}",
            counter.get()
        )));
    }
    Ok(())
}

fn apply_field_op(
    doc: &LoroDoc,
    kind: CrdtFieldKind,
    op: &CrdtOperation,
) -> Result<(), StorageError> {
    let root = doc.get_map(ROOT);
    match (kind, op) {
        (CrdtFieldKind::Loro, CrdtOperation::LoroApply { update }) => {
            doc.import(update).map_err(loro_error)?;
        }
        (CrdtFieldKind::Count, CrdtOperation::CountAdd { delta }) => {
            let counter = ensure_mergeable_counter(&root, FIELD_VALUE)?;
            apply_counter_delta(&counter, *delta)?;
        }
        (CrdtFieldKind::Set, CrdtOperation::SetAdd { value_json }) => {
            let value = parse_json_value(value_json)?;
            let set = ensure_mergeable_set(&root, FIELD_VALUE)?;
            set.insert(&set_member_key(&value)?, json_to_loro_field(&value)?)
                .map_err(loro_error)?;
        }
        (CrdtFieldKind::Set, CrdtOperation::SetDelete { value_json }) => {
            let value = parse_json_value(value_json)?;
            let set = ensure_mergeable_set(&root, FIELD_VALUE)?;
            set.delete(&set_member_key(&value)?).map_err(loro_error)?;
        }
        (
            CrdtFieldKind::Text,
            CrdtOperation::TextSplice {
                index,
                delete,
                insert,
            },
        ) => {
            let text = ensure_mergeable_text(&root, FIELD_VALUE)?;
            let index = usize::try_from(*index).map_err(|_| StorageError::Decode {
                expected: "nonnegative text splice index",
                index: 0,
                got: index.to_string(),
            })?;
            let delete = usize::try_from(*delete).map_err(|_| StorageError::Decode {
                expected: "nonnegative text splice delete",
                index: 0,
                got: delete.to_string(),
            })?;
            if delete > 0 {
                text.delete(index, delete).map_err(loro_error)?;
            }
            if !insert.is_empty() {
                text.insert(index, insert).map_err(loro_error)?;
            }
        }
        (kind, _) => {
            return Err(StorageError::Unsatisfiable(format!(
                "crdt op does not match field kind {}",
                kind.as_wire()
            )));
        }
    }
    Ok(())
}

pub(crate) fn apply_repository_intent(
    doc: &LoroDoc,
    kind: CrdtFieldKind,
    peer_id: u64,
    intent: &CrdtRepositoryIntentKind,
) -> Result<Vec<u8>, StorageError> {
    match intent {
        CrdtRepositoryIntentKind::Initializer { value } => {
            if peer_id != SEED_PEER || !doc.oplog_vv().is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "CRDT initializer requires the empty document and reserved seed peer"
                        .to_owned(),
                ));
            }
            let base = doc.oplog_vv();
            doc.set_peer_id(SEED_PEER).map_err(loro_error)?;
            apply_seed(doc, kind, value)?;
            doc.commit();
            doc.export(ExportMode::updates(&base)).map_err(loro_error)
        }
        CrdtRepositoryIntentKind::Operation(operation) => {
            if peer_id == SEED_PEER {
                return Err(StorageError::Unsatisfiable(
                    "CRDT operation cannot use the reserved seed peer".to_owned(),
                ));
            }
            if let CrdtOperation::LoroApply { update } = operation {
                if kind != CrdtFieldKind::Loro {
                    return Err(StorageError::Unsatisfiable(
                        "crdt op does not match field kind".to_owned(),
                    ));
                }
                doc.import(update).map_err(loro_error)?;
                doc.commit();
                return Ok(update.clone());
            }
            let base = doc.oplog_vv();
            doc.set_peer_id(peer_id).map_err(loro_error)?;
            apply_field_op(doc, kind, operation)?;
            doc.commit();
            doc.export(ExportMode::updates(&base)).map_err(loro_error)
        }
        CrdtRepositoryIntentKind::SeededOperation { operation, seed } => {
            if peer_id == SEED_PEER {
                return Err(StorageError::Unsatisfiable(
                    "CRDT operation cannot use the reserved seed peer".to_owned(),
                ));
            }
            if kind == CrdtFieldKind::Loro {
                return Err(StorageError::Unsatisfiable(
                    "loro operations cannot carry a deterministic seed".to_owned(),
                ));
            }
            if !doc.oplog_vv().is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "CRDT seeded operation requires the empty document".to_owned(),
                ));
            }
            let base = doc.oplog_vv();
            doc.set_peer_id(SEED_PEER).map_err(loro_error)?;
            apply_seed(doc, kind, seed)?;
            doc.commit();
            doc.set_peer_id(peer_id).map_err(loro_error)?;
            apply_field_op(doc, kind, operation)?;
            doc.commit();
            doc.export(ExportMode::updates(&base)).map_err(loro_error)
        }
    }
}

/// The peer that authored one structural Loro update.
///
/// An application-owned `LoroDoc` is an independent Loro session, not the device store's single
/// `operation_lock`-serialized actor: two live documents on one device (two tabs, two handles, or
/// a document rebuilt after a rewind) would mint conflicting ops under the same `(peer, counter)`
/// if they shared the device peer, and replicas that imported different versions would diverge
/// permanently. So a structural effect is attributed to the peer its own bytes name, and that
/// peer must be exactly one non-seed author — the invariant the hosted verifier re-checks.
///
/// `base` is the field's hydrated document. Every update after a session's first names operations
/// that live only in that history, so reading the span in isolation resolves nothing and would
/// reject every write but the first; the span is resolved against a fork of `base` instead, and the
/// fork is discarded so attribution never mutates the field.
pub(crate) fn loro_update_peer(base: &LoroDoc, update: &[u8]) -> Result<u64, StorageError> {
    let probe = base.fork();
    let before = probe.oplog_vv();
    let status = probe.import(update).map_err(loro_error)?;
    if status.pending.is_some() {
        return Err(StorageError::Unsatisfiable(
            "Loro update depends on unavailable history".to_owned(),
        ));
    }
    let peers = probe
        .oplog_vv()
        .sub_iter(&before)
        .map(|span| span.peer)
        .collect::<std::collections::BTreeSet<_>>();
    let mut authors = peers.into_iter();
    match (authors.next(), authors.next()) {
        (Some(peer), None) if peer != SEED_PEER => Ok(peer),
        (Some(_), None) => Err(StorageError::Unsatisfiable(
            "a structural Loro update cannot be authored by the reserved seed peer".to_owned(),
        )),
        (None, _) => Err(StorageError::Unsatisfiable(
            "a structural Loro update must carry at least one authored operation".to_owned(),
        )),
        (Some(_), Some(_)) => Err(StorageError::Unsatisfiable(
            "a structural Loro update must be authored by exactly one peer; relay another peer's \
             operations through replication instead of re-authoring them"
                .to_owned(),
        )),
    }
}

pub(crate) fn crdt_doc_value(
    doc: &LoroDoc,
    kind: CrdtFieldKind,
) -> Result<JsonValue, StorageError> {
    if kind == CrdtFieldKind::Loro {
        return loro_value_to_json(&doc.get_deep_value());
    }
    let root = doc.get_map(ROOT);
    let container = root.get(FIELD_VALUE).and_then(|v| v.into_container().ok());
    match kind {
        CrdtFieldKind::Loro => unreachable!("handled above"),
        CrdtFieldKind::Text => match container {
            Some(Container::Text(text)) => Ok(JsonValue::String(text.to_string())),
            _ => Ok(JsonValue::String(String::new())),
        },
        CrdtFieldKind::Count => match container {
            Some(Container::Counter(counter)) => serde_json::Number::from_f64(counter.get())
                .map(JsonValue::Number)
                .ok_or_else(|| StorageError::Decode {
                    expected: "finite embedded count number",
                    index: 0,
                    got: counter.get().to_string(),
                }),
            _ => Ok(JsonValue::Number(0.into())),
        },
        CrdtFieldKind::Set => match root.get(FIELD_VALUE) {
            Some(value) => loro_value_to_json(&value.get_deep_value()),
            None => Ok(JsonValue::Array(Vec::new())),
        },
    }
}

#[cfg(test)]
mod field_tests {
    use super::*;

    fn splice(index: i64, delete: i64, insert: &str) -> CrdtOperation {
        CrdtOperation::TextSplice {
            index,
            delete,
            insert: insert.to_owned(),
        }
    }

    fn intent(
        doc: &LoroDoc,
        kind: CrdtFieldKind,
        op: &CrdtOperation,
        peer_id: u64,
    ) -> Result<Vec<u8>, StorageError> {
        apply_repository_intent(
            doc,
            kind,
            peer_id,
            &CrdtRepositoryIntentKind::Operation(op.clone()),
        )
    }

    fn seeded(
        doc: &LoroDoc,
        kind: CrdtFieldKind,
        op: &CrdtOperation,
        peer_id: u64,
        seed: &JsonValue,
    ) -> Vec<u8> {
        apply_repository_intent(
            doc,
            kind,
            peer_id,
            &CrdtRepositoryIntentKind::SeededOperation {
                operation: op.clone(),
                seed: seed.clone(),
            },
        )
        .expect("apply seeded intent")
    }

    fn merge(doc: &LoroDoc, update: &[u8]) {
        doc.import(update).expect("import causal update");
        doc.commit();
    }

    fn value(doc: &LoroDoc, kind: CrdtFieldKind) -> JsonValue {
        crdt_doc_value(doc, kind).expect("materialize field value")
    }

    #[test]
    fn structural_loro_update_preserves_authored_bytes_and_projects_the_whole_doc() {
        let authored = LoroDoc::new();
        let base = authored.oplog_vv();
        authored
            .get_text("body")
            .insert(0, "hello")
            .expect("insert structural text");
        authored.commit();
        let update = authored
            .export(ExportMode::updates(&base))
            .expect("export structural update");

        let doc = LoroDoc::new();
        let carried = intent(
            &doc,
            CrdtFieldKind::Loro,
            &CrdtOperation::LoroApply {
                update: update.clone(),
            },
            99,
        )
        .expect("apply structural update");

        assert_eq!(carried, update);
        assert_eq!(
            value(&doc, CrdtFieldKind::Loro),
            serde_json::json!({ "body": "hello" })
        );
    }

    #[test]
    fn text_apply_then_materialize() {
        let doc = LoroDoc::new();
        intent(&doc, CrdtFieldKind::Text, &splice(0, 0, "hello"), 1).unwrap();
        assert_eq!(
            value(&doc, CrdtFieldKind::Text),
            JsonValue::String("hello".to_owned())
        );
    }

    #[test]
    fn concurrent_text_edits_converge_by_merge() {
        let base = LoroDoc::new();
        let base_update = intent(&base, CrdtFieldKind::Text, &splice(0, 0, "ab"), 1).unwrap();
        let peer_a = LoroDoc::new();
        merge(&peer_a, &base_update);
        let peer_b = LoroDoc::new();
        merge(&peer_b, &base_update);

        let a_update = intent(&peer_a, CrdtFieldKind::Text, &splice(1, 0, "X"), 1).unwrap();
        let b_update = intent(&peer_b, CrdtFieldKind::Text, &splice(2, 0, "Y"), 2).unwrap();
        merge(&peer_a, &b_update);
        merge(&peer_b, &a_update);

        assert_eq!(
            value(&peer_a, CrdtFieldKind::Text),
            value(&peer_b, CrdtFieldKind::Text),
            "concurrent splices must converge to the same merged text"
        );
    }

    #[test]
    fn concurrent_seed_from_plain_converges_without_base_duplication() {
        let seed = JsonValue::String("MID".to_owned());
        let peer_a = LoroDoc::new();
        let a_update = seeded(&peer_a, CrdtFieldKind::Text, &splice(0, 0, "A-"), 1, &seed);
        let peer_b = LoroDoc::new();
        let b_update = seeded(&peer_b, CrdtFieldKind::Text, &splice(3, 0, "-B"), 2, &seed);
        assert_eq!(
            value(&peer_a, CrdtFieldKind::Text),
            JsonValue::String("A-MID".to_owned())
        );
        assert_eq!(
            value(&peer_b, CrdtFieldKind::Text),
            JsonValue::String("MID-B".to_owned())
        );

        merge(&peer_a, &b_update);
        merge(&peer_b, &a_update);
        assert_eq!(
            value(&peer_a, CrdtFieldKind::Text),
            JsonValue::String("A-MID-B".to_owned()),
            "independent identical seeds must dedup, not duplicate the base"
        );
        assert_eq!(
            value(&peer_b, CrdtFieldKind::Text),
            JsonValue::String("A-MID-B".to_owned())
        );
    }

    #[test]
    fn seed_peer_is_the_reserved_sentinel() {
        assert_eq!(SEED_PEER, u64::MAX - 1);
    }

    #[test]
    fn self_echo_merge_is_idempotent() {
        let seed = JsonValue::String("MID".to_owned());
        let doc = LoroDoc::new();
        let update = seeded(&doc, CrdtFieldKind::Text, &splice(3, 0, "-B"), 7, &seed);
        assert_eq!(
            value(&doc, CrdtFieldKind::Text),
            JsonValue::String("MID-B".to_owned())
        );

        merge(&doc, &update);
        assert_eq!(
            value(&doc, CrdtFieldKind::Text),
            JsonValue::String("MID-B".to_owned()),
            "pulling back one's own pushed update must be an idempotent no-op"
        );
        merge(&doc, &update);
        assert_eq!(
            value(&doc, CrdtFieldKind::Text),
            JsonValue::String("MID-B".to_owned())
        );
    }

    #[test]
    fn counter_and_set_materialize() {
        let count = LoroDoc::new();
        intent(
            &count,
            CrdtFieldKind::Count,
            &CrdtOperation::CountAdd { delta: 3.0 },
            1,
        )
        .unwrap();
        assert_eq!(
            value(&count, CrdtFieldKind::Count),
            JsonValue::Number(serde_json::Number::from_f64(3.0).unwrap())
        );

        let set = LoroDoc::new();
        intent(
            &set,
            CrdtFieldKind::Set,
            &CrdtOperation::SetAdd {
                value_json: "\"x\"".to_owned(),
            },
            1,
        )
        .unwrap();
        assert_eq!(
            value(&set, CrdtFieldKind::Set),
            JsonValue::Array(vec![JsonValue::String("x".to_owned())])
        );
    }

    #[test]
    fn counter_rejects_non_finite_delta() {
        for delta in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let error = intent(
                &LoroDoc::new(),
                CrdtFieldKind::Count,
                &CrdtOperation::CountAdd { delta },
                1,
            )
            .unwrap_err();
            assert!(
                matches!(error, StorageError::Unsatisfiable(_)),
                "delta {delta} produced {error:?}"
            );
        }
    }

    #[test]
    fn counter_rejects_overflow_to_non_finite() {
        let doc = LoroDoc::new();
        intent(
            &doc,
            CrdtFieldKind::Count,
            &CrdtOperation::CountAdd { delta: f64::MAX },
            1,
        )
        .unwrap();
        assert_eq!(
            value(&doc, CrdtFieldKind::Count),
            JsonValue::Number(serde_json::Number::from_f64(f64::MAX).unwrap())
        );

        let error = intent(
            &doc,
            CrdtFieldKind::Count,
            &CrdtOperation::CountAdd { delta: f64::MAX },
            1,
        )
        .unwrap_err();
        assert!(
            matches!(error, StorageError::Unsatisfiable(_)),
            "overflow produced {error:?}"
        );
    }

    #[test]
    fn counter_and_set_seed_from_plain() {
        let count = LoroDoc::new();
        seeded(
            &count,
            CrdtFieldKind::Count,
            &CrdtOperation::CountAdd { delta: 2.0 },
            1,
            &JsonValue::Number(serde_json::Number::from_f64(5.0).unwrap()),
        );
        assert_eq!(
            value(&count, CrdtFieldKind::Count),
            JsonValue::Number(serde_json::Number::from_f64(7.0).unwrap())
        );

        let set = LoroDoc::new();
        seeded(
            &set,
            CrdtFieldKind::Set,
            &CrdtOperation::SetAdd {
                value_json: "\"b\"".to_owned(),
            },
            1,
            &JsonValue::Array(vec![JsonValue::String("a".to_owned())]),
        );
        let JsonValue::Array(members) = value(&set, CrdtFieldKind::Set) else {
            panic!("set materializes to an array");
        };
        assert_eq!(members.len(), 2);
        assert!(members.contains(&JsonValue::String("a".to_owned())));
        assert!(members.contains(&JsonValue::String("b".to_owned())));
    }
}
