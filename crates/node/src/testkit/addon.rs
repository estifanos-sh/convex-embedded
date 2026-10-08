//! The testkit's N-API exports.
#![expect(
    clippy::needless_pass_by_value,
    reason = "a #[napi] export receives each argument as an owned value converted from JS, and \
              an expect on the function itself goes unfulfilled in the code napi generates for it"
)]

use napi_derive::napi;

use super::HEAP;
use crate::addon::Store;

/// Every thread's heap counters since the artifact loaded; see `testkit::Usage`.
#[napi(object)]
pub struct HeapUsage {
    pub allocated: i64,
    pub blocks: i64,
    pub live: i64,
    pub peak: i64,
}

#[napi]
pub struct Heap;

#[napi]
impl Heap {
    #[napi]
    #[must_use]
    pub fn read() -> HeapUsage {
        let usage = HEAP.process();
        let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
        HeapUsage {
            allocated: count(usage.allocated),
            blocks: count(usage.blocks),
            live: usage.live,
            peak: count(usage.peak),
        }
    }
}

/// Draw every later merge actor in this process from `seed` (a decimal `u64`), or at random again
/// when it is absent; see `storage::testkit::actors`.
#[napi(js_name = "testkitActors")]
pub fn testkit_actors(seed: Option<String>) -> napi::Result<()> {
    let seed = seed
        .map(|seed| seed.parse::<u64>())
        .transpose()
        .map_err(|_| napi::Error::from_reason("an actor seed is a decimal u64"))?;
    storage::testkit::actors(seed);
    Ok(())
}

/// Makes the next job of the store open at `path` panic inside its run; see
/// `storage::testkit::panic`.
#[napi(js_name = "testkitPanic")]
pub fn testkit_panic(path: String) {
    storage::testkit::panic(&path);
}

/// The Rust clock trie over `leaves` (`actor:counter:height`, actor as hex) as a store files it,
/// answered as JSON `{ summary, bodies }` in hex, the bodies sorted: what the deployment's
/// `ClockTrie` writes for the same leaves, byte for byte.
#[napi(js_name = "testkitClockStored")]
pub fn testkit_clock_stored(leaves: Vec<String>) -> napi::Result<String> {
    let fail = || napi::Error::from_reason("a leaf is actor:counter:height");
    let mut tree = merge::testkit::ClockTree::default();
    for leaf in &leaves {
        let mut parts = leaf.split(':');
        let (Some(actor), Some(counter), Some(height), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(fail());
        };
        let actor: [u8; 16] = merge::bytes::decode_hex(actor)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(fail)?;
        tree = tree.with(&merge::checkpoint::ActorClockLeaf {
            actor,
            through_counter: counter.parse().map_err(|_| fail())?,
            terminal_height: height.parse().map_err(|_| fail())?,
        });
    }
    let (summary, bodies) = tree
        .stored_form()
        .ok_or_else(|| napi::Error::from_reason("the trie has no stored form"))?;
    let mut bodies: Vec<String> = bodies.iter().map(|body| merge::bytes::hex(body)).collect();
    bodies.sort();
    Ok(serde_json::json!({ "summary": merge::bytes::hex(&summary), "bodies": bodies }).to_string())
}

/// An attempt after an admitted prefix through one device ingest path (`pull`, `checkpoint`, `hydrate`),
/// frames as hex, answered as the outcome JSON `storage::testkit::semantic_attempt` reports.
#[napi(js_name = "testkitSemanticAttempt")]
pub fn testkit_semantic_attempt(
    kind: String,
    path: String,
    accepted: Vec<String>,
    attempt: Vec<String>,
) -> napi::Result<String> {
    let decode = |frames: &[String]| {
        frames
            .iter()
            .map(|frame| merge::bytes::decode_hex(frame))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| napi::Error::from_reason("frames must be hex"))
    };
    Ok(
        storage::testkit::semantic_attempt(&kind, &path, &decode(&accepted)?, &decode(&attempt)?)
            .to_string(),
    )
}

/// Deliver frames (hex) in order to one Rust merge engine of `kind`, answered as JSON
/// `{ observed, verdicts }`: the engine's observation table, and per frame `applied`, `withheld`,
/// or the refusal code its decoder or admission gave it. A frame refused on arrival answers for
/// itself, since a refusal claims no identity; any other answers as its group ends up.
#[napi(js_name = "testkitMergeApply")]
pub fn testkit_merge_apply(kind: String, frames: Vec<String>) -> napi::Result<String> {
    use merge::protocol::{Container, ContainerKind};
    let kind = match kind.as_str() {
        "text" => ContainerKind::Text,
        "count" => ContainerKind::Count,
        "set" => ContainerKind::Set,
        "doc" => ContainerKind::Map,
        _ => return Err(napi::Error::from_reason("unknown field kind")),
    };
    let mut engine = merge::Engine::new(&[Container {
        id: String::new(),
        kind,
    }])
    .map_err(|error| napi::Error::from_reason(error.to_string()))?;
    let mut judged = Vec::with_capacity(frames.len());
    for frame in &frames {
        let bytes = merge::bytes::decode_hex(frame)
            .map_err(|_| napi::Error::from_reason("frames must be hex"))?;
        match merge::decode_group(&bytes) {
            Ok(group) => {
                engine
                    .deliver(&group)
                    .map_err(|error| napi::Error::from_reason(error.to_string()))?;
                judged.push(
                    engine
                        .refusal(&group.id)
                        .map_or(Ok(group.id), |refusal| Err(refusal.to_string())),
                );
            }
            Err(error) => judged.push(Err(error.refusal().to_string())),
        }
    }
    let verdicts: Vec<String> = judged
        .iter()
        .map(|id| match id {
            Err(verdict) => verdict.clone(),
            Ok(id) => engine.refusal(id).map_or_else(
                || {
                    if engine.applied(id) {
                        "applied".to_owned()
                    } else {
                        "withheld".to_owned()
                    }
                },
                |refusal| refusal.to_string(),
            ),
        })
        .collect();
    Ok(serde_json::json!({ "observed": engine.observe(), "verdicts": verdicts }).to_string())
}

/// The clock facts, contexts and nodes `learned` names, as `testkitMergeInstall` documents.
/// A learned section (hex, as `merge::image::Learned` spells it) decoded.
fn learned_hex(learned: &str) -> napi::Result<Vec<u8>> {
    merge::bytes::decode_hex(learned).map_err(|_| napi::Error::from_reason("learned must be hex"))
}

/// Install a state image (hex) into one Rust merge engine of `kind`, teach it the learned section
/// `learned` (hex, as `merge::image::Learned` spells it), then deliver frames (hex) in order, answered as
/// `testkitMergeApply` answers, with what the image carried: `{ observed, verdicts, image }`.
#[napi(js_name = "testkitMergeInstall")]
pub fn testkit_merge_install(
    kind: String,
    image: String,
    learned: String,
    frames: Vec<String>,
) -> napi::Result<String> {
    use merge::protocol::{Container, ContainerKind};
    let fail = |reason: &str| napi::Error::from_reason(reason.to_owned());
    let kind = match kind.as_str() {
        "text" => ContainerKind::Text,
        "count" => ContainerKind::Count,
        "set" => ContainerKind::Set,
        "doc" => ContainerKind::Map,
        _ => return Err(fail("unknown field kind")),
    };
    let image = merge::bytes::decode_hex(&image).map_err(|_| fail("image must be hex"))?;
    let carried = merge::image::Image::decode(&image)
        .map_err(|error| napi::Error::from_reason(error.refusal().to_string()))?;
    let carried = serde_json::json!({
        "bytes": image.len(),
        "groups": carried.groups.len(),
        "operations": carried
            .groups
            .iter()
            .flat_map(|kept| &kept.group.operations)
            .filter(|operation| !matches!(operation, merge::protocol::Operation::Elided { .. }))
            .count(),
        "facts": carried.clock.len(),
        "contexts": carried.contexts.len(),
        "nodes": carried.nodes.len(),
    });
    let mut engine = merge::Engine::install(
        &[Container {
            id: String::new(),
            kind,
        }],
        &image,
    )
    .map_err(|refusal| napi::Error::from_reason(refusal.to_string()))?;
    let learned = learned_hex(&learned)?;
    let learned = merge::image::Learned::decode(&learned)
        .map_err(|error| napi::Error::from_reason(error.refusal().to_string()))?;
    engine
        .learn(&learned.facts, &learned.contexts, &learned.nodes)
        .map_err(|refusal| napi::Error::from_reason(refusal.to_string()))?;
    let mut judged = Vec::with_capacity(frames.len());
    for frame in &frames {
        let bytes = merge::bytes::decode_hex(frame).map_err(|_| fail("frames must be hex"))?;
        match merge::decode_group(&bytes) {
            Ok(group) => {
                engine
                    .deliver(&group)
                    .map_err(|error| napi::Error::from_reason(error.to_string()))?;
                judged.push(Ok(group.id));
            }
            Err(error) => judged.push(Err(error.refusal().to_string())),
        }
    }
    let verdicts: Vec<String> = judged
        .iter()
        .map(|id| match id {
            Err(verdict) => verdict.clone(),
            Ok(id) => engine.refusal(id).map_or_else(
                || {
                    if engine.applied(id) {
                        "applied".to_owned()
                    } else {
                        "withheld".to_owned()
                    }
                },
                |refusal| refusal.to_string(),
            ),
        })
        .collect();
    Ok(serde_json::json!({
        "observed": engine.observe(),
        "verdicts": verdicts,
        "image": carried,
    })
    .to_string())
}

/// Deliver frames (hex) in order to one Rust merge engine of `kind`, then answer the
/// rank reads `queries` names (JSON `merge::testkit::RankQuery`s) as `merge::Engine::ranks` does.
/// A frame the decoder refuses is skipped.
#[napi(js_name = "testkitMergeRanks")]
pub fn testkit_merge_ranks(
    kind: String,
    frames: Vec<String>,
    queries: String,
) -> napi::Result<String> {
    use merge::protocol::{Container, ContainerKind};
    let kind = match kind.as_str() {
        "text" => ContainerKind::Text,
        "count" => ContainerKind::Count,
        "set" => ContainerKind::Set,
        "doc" => ContainerKind::Map,
        _ => return Err(napi::Error::from_reason("unknown field kind")),
    };
    let queries: Vec<merge::testkit::RankQuery> = serde_json::from_str(&queries)
        .map_err(|error| napi::Error::from_reason(error.to_string()))?;
    let mut engine = merge::Engine::new(&[Container {
        id: String::new(),
        kind,
    }])
    .map_err(|error| napi::Error::from_reason(error.to_string()))?;
    for frame in &frames {
        let bytes = merge::bytes::decode_hex(frame)
            .map_err(|_| napi::Error::from_reason("frames must be hex"))?;
        if let Ok(group) = merge::decode_group(&bytes) {
            engine
                .deliver(&group)
                .map_err(|error| napi::Error::from_reason(error.to_string()))?;
        }
    }
    Ok(engine.ranks(&queries).to_string())
}

/// Author a drawn history (`merge::testkit::Step`s as JSON) into a field of `kind`,
/// answered per step as its frame (hex), or `None` for a step that authored nothing.
#[napi(js_name = "testkitMergeAuthor")]
pub fn testkit_merge_author(kind: String, steps: String) -> napi::Result<Vec<Option<String>>> {
    use merge::protocol::ContainerKind;
    let root = match kind.as_str() {
        "text" => ContainerKind::Text,
        "count" => ContainerKind::Count,
        "set" => ContainerKind::Set,
        "doc" => ContainerKind::Map,
        _ => return Err(napi::Error::from_reason("unknown field kind")),
    };
    let steps: Vec<merge::testkit::Step> = serde_json::from_str(&steps)
        .map_err(|error| napi::Error::from_reason(error.to_string()))?;
    Ok(merge::testkit::History::new(root)
        .author(&steps)
        .into_iter()
        .map(|frame| frame.map(|frame| merge::bytes::hex(&frame)))
        .collect())
}

/// One step of a transport envelope on the native side, for the cross-language envelope
/// property: `remote` encodes a request or decodes a response of the Convex wire
/// (`remote::testkit::envelope`). Answers the step's JSON; a refusal rejects.
#[napi(js_name = "testkitEnvelope")]
pub fn testkit_envelope(family: String, input: String) -> napi::Result<String> {
    match family.as_str() {
        "remote" => remote::testkit::envelope(&input),
        _ => Err(format!("no envelope family {family}")),
    }
    .map_err(napi::Error::from_reason)
}

/// One identity or causal-context derivation on the Rust side, for the cross-language derivation
/// property. `request` is JSON tagged by `kind`: `identityKey { tokenIdentifier }`,
/// `unauthenticated`, `provisionalKey { identityKey (hex), mutationId, insertOrdinal, table, field }`,
/// `lineageKey { table, rowId, field }`, `canonicalHash { value }` (the hash both languages take
/// of a Convex JSON value), or `contextRoot { table, rowId, field,
/// leaves: [[actor (hex), counter, height]] }` with counters and heights as decimal strings. Answers the derived value as the TypeScript side spells it, or `null` when refused.
#[napi(js_name = "testkitMergeDerive")]
pub fn testkit_merge_derive(request: String) -> napi::Result<Option<String>> {
    use merge::bytes::{decode_hex, hex};
    use merge::checkpoint::{
        actor_clock_root, authenticated_identity_key, context_digest, unauthenticated_identity_key,
        ActorClockLeaf, CausalScope, FieldLineage,
    };
    let reason = |message: &str| napi::Error::from_reason(message.to_owned());
    let request: serde_json::Value =
        serde_json::from_str(&request).map_err(|error| reason(&error.to_string()))?;
    let text = |name: &str| {
        request[name]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| reason(name))
    };
    let number = |value: &serde_json::Value| {
        value
            .as_str()
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or_else(|| reason("a decimal u64"))
    };
    let final_lineage = || -> napi::Result<FieldLineage> {
        Ok(FieldLineage::Final {
            table: text("table")?,
            hosted_row_id: text("rowId")?,
            field: text("field")?,
        })
    };
    Ok(match request["kind"].as_str() {
        Some("identityKey") => authenticated_identity_key(&text("tokenIdentifier")?)
            .ok()
            .map(|key| format!("ik_{}", hex(&key))),
        Some("unauthenticated") => Some(format!("ik_{}", hex(&unauthenticated_identity_key()))),
        Some("provisionalKey") => {
            let key: [u8; 32] = decode_hex(&text("identityKey")?)
                .ok()
                .and_then(|key| key.try_into().ok())
                .ok_or_else(|| reason("a 32-byte identity key"))?;
            let ordinal = u32::try_from(number(&request["insertOrdinal"])?).ok();
            ordinal
                .and_then(|ordinal| {
                    FieldLineage::from_insert_provenance(
                        &key,
                        &text("mutationId").ok()?,
                        ordinal,
                        &text("table").ok()?,
                        &text("field").ok()?,
                    )
                    .ok()
                })
                .and_then(|lineage| match lineage {
                    FieldLineage::Provisional { digest } => Some(format!("pf_{}", hex(&digest))),
                    FieldLineage::Final { .. } => None,
                })
        }
        Some("lineageKey") => Some(hex(&final_lineage()?.key())),
        Some("canonicalHash") => {
            let mut text = String::new();
            remote::codec::canonical_text(&request["value"], &mut text)
                .map_err(|error| reason(&error.to_string()))?;
            Some(remote::codec::sha256_hex(text.as_bytes()))
        }
        Some("contextRoot") => {
            let leaves = request["leaves"]
                .as_array()
                .ok_or_else(|| reason("leaves"))?
                .iter()
                .map(|leaf| {
                    Ok(ActorClockLeaf {
                        actor: decode_hex(leaf[0].as_str().ok_or_else(|| reason("actor"))?)
                            .ok()
                            .and_then(|actor| actor.try_into().ok())
                            .ok_or_else(|| reason("a 16-byte actor"))?,
                        through_counter: number(&leaf[1])?,
                        terminal_height: number(&leaf[2])?,
                    })
                })
                .collect::<napi::Result<Vec<_>>>()?;
            let scope = CausalScope::new(&final_lineage()?);
            actor_clock_root(&leaves)
                .ok()
                .map(|clock| format!("cc_{}", hex(&context_digest(&scope, &clock))))
        }
        _ => return Err(reason("unknown derivation")),
    })
}

/// The value of the declared type `name` that `bytes` encodes, as the Rust codec encodes it again;
/// `null` when `name` is no type it echoes. The cross-language codec parity drives it.
#[napi(js_name = "testkitBindingEcho")]
pub fn testkit_binding_echo(
    name: String,
    bytes: napi::bindgen_prelude::Uint8Array,
) -> napi::Result<Option<napi::bindgen_prelude::Uint8Array>> {
    ::binding::echo(&name, &bytes)
        .map(|echoed| echoed.map(|(bytes, _)| bytes.into()))
        .map_err(|refusal| napi::Error::from_reason(refusal.to_string()))
}

use crate::lane::storage_error;

#[napi]
impl Store {
    /// Every merge effect the collaborative `fields` of `row_id` hold, oldest first, as JSON
    /// `[{ effectId, actorId, table, id, field, kind, payload, hash, intentJson, status }]`, the
    /// payload as hex: the groups a commit authored, as the push queue carries them.
    #[napi(js_name = "testkitMergeEffects")]
    pub fn testkit_merge_effects(
        &self,
        table: String,
        row_id: String,
        fields: Vec<String>,
    ) -> napi::Result<String> {
        let store = self.lane.store()?;
        let mut effects = Vec::new();
        for field in &fields {
            let at = storage::FieldAt::new(&table, &row_id, field);
            let mut after = None;
            loop {
                let page = store
                    .merge()
                    .effect()
                    .list_after(&at, after.as_ref(), 256)
                    .map_err(storage_error)?;
                for effect in page.entries {
                    effects.push(serde_json::json!({
                        "effectId": effect.effect_id,
                        "actorId": effect.actor_id,
                        "table": effect.table,
                        "id": effect.row_id,
                        "field": effect.field,
                        "kind": effect.kind.as_wire(),
                        "payload": merge::bytes::hex(&effect.payload),
                        "hash": effect.hash,
                        "intentJson": effect.intent.map(|intent| intent.to_string()),
                        "status": effect.status.as_wire(),
                    }));
                }
                if page.is_done {
                    break;
                }
                after = page.cursor;
            }
        }
        Ok(serde_json::Value::Array(effects).to_string())
    }

    /// Applies one pulled page carrying a single row and one of its fields, through the store's own
    /// page write: what the driver writes once it has paged a field's history from the deployment.
    /// `page` is JSON `{ table, serverId, row, field, kind, lineage, checkpoint?: { bytes,
    /// hash, throughCursor? }, effects: [{ effectId, cursor, payload, hash, learned? }],
    /// acceptedCursor? }`, bytes as hex; answered with the local ids of the rows the page wrote.
    #[napi(js_name = "testkitPageWrite")]
    pub fn testkit_page_write(&self, page: String) -> napi::Result<Vec<String>> {
        use serde_json::Value;
        let fail = |reason: &str| napi::Error::from_reason(reason.to_owned());
        let page: Value = serde_json::from_str(&page).map_err(|_| fail("a page is JSON"))?;
        let text = |value: &Value, name: &str| {
            value[name]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| fail(name))
        };
        let bytes = |value: &Value, name: &str| {
            merge::bytes::decode_hex(value[name].as_str().unwrap_or_default())
                .map_err(|_| fail(name))
        };
        let optional = |value: &Value, name: &str| value[name].as_str().map(str::to_owned);
        let table = text(&page, "table")?;
        let server = text(&page, "serverId")?;
        let lineage: [u8; 32] = bytes(&page, "lineage")?
            .try_into()
            .map_err(|_| fail("lineage"))?;
        let checkpoint = match &page["checkpoint"] {
            Value::Null => None,
            checkpoint => Some(storage::RemoteMergeCheckpoint {
                bytes: bytes(checkpoint, "bytes")?,
                hash: text(checkpoint, "hash")?,
                through_cursor: optional(checkpoint, "throughCursor"),
            }),
        };
        let effects = page["effects"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|effect| {
                Ok(storage::RemoteMergeEffect {
                    effect_id: text(effect, "effectId")?,
                    cursor: text(effect, "cursor")?,
                    payload: bytes(effect, "payload")?,
                    hash: text(effect, "hash")?,
                    learned: match effect["learned"].as_str() {
                        None => None,
                        Some(hex) => {
                            Some(merge::bytes::decode_hex(hex).map_err(|_| fail("learned"))?)
                        }
                    },
                })
            })
            .collect::<napi::Result<Vec<_>>>()?;
        let write = storage::RemotePageWrite {
            subscription: format!("{table}:testkit"),
            members: vec![storage::RemoteMember {
                table: table.clone(),
                server_document_id: server.clone(),
            }],
            projections: vec![storage::AuthoritativeRow {
                table: table.clone(),
                local_document_id: None,
                server_document_id: server.clone(),
                plain_hash: "plain".to_owned(),
                projection_hash: "projection".to_owned(),
                current_root_id: None,
                current_node_id: None,
                row: Some(text(&page, "row")?),
                logical_clock: Some(1.0),
                received_time: 1,
            }],
            merge: vec![storage::RemoteMergeChange {
                table,
                document_id: server,
                field: text(&page, "field")?,
                kind: field_kind(&text(&page, "kind")?)?,
                lineage,
                checkpoint,
                effects,
                accepted_cursor: optional(&page, "acceptedCursor"),
                lazy: false,
            }],
            blobs: Vec::new(),
            received_time: 1,
            result: None,
        };
        let store = self.lane.store()?;
        let written = store.remote().page().write(&write).map_err(storage_error)?;
        Ok(written
            .merge
            .into_iter()
            .map(|field| field.row.document_id)
            .collect())
    }

    /// Lands an update another replica authored in one field of this store, as a pull delivers
    /// it: one page holding the row, under the hosted id it is mapped to, and the update as its
    /// next effect.
    #[napi(js_name = "testkitLand")]
    pub fn testkit_land(
        &self,
        table: String,
        row_id: String,
        field: String,
        kind: String,
        update: napi::bindgen_prelude::Uint8Array,
    ) -> napi::Result<()> {
        static LANDED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let kind = field_kind(&kind)?;
        let store = self.lane.store()?;
        let Some(storage::IdMappingContent::Mapped { convex_id: server }) = store
            .id()
            .read(&table, &row_id)
            .map_err(storage_error)?
            .map(|mapping| mapping.mapping)
        else {
            return Err(napi::Error::from_reason("a landed row is mapped"));
        };
        let lineage = storage::testkit::final_lineage(&table, &server, &field);
        let landed = LANDED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let hash = remote::codec::sha256_hex(&update);
        let write = storage::RemotePageWrite {
            subscription: format!("{table}:landed"),
            members: vec![storage::RemoteMember {
                table: table.clone(),
                server_document_id: server.clone(),
            }],
            projections: vec![storage::AuthoritativeRow {
                table: table.clone(),
                local_document_id: None,
                server_document_id: server.clone(),
                plain_hash: "plain".to_owned(),
                projection_hash: "projection".to_owned(),
                current_root_id: None,
                current_node_id: None,
                row: Some(format!(r#"{{"_id":"{server}","_creationTime":1}}"#)),
                logical_clock: Some(1.0),
                received_time: 1,
            }],
            merge: vec![storage::RemoteMergeChange {
                table,
                document_id: server,
                field,
                kind,
                lineage,
                checkpoint: None,
                effects: vec![storage::RemoteMergeEffect {
                    effect_id: format!("landed:{hash}"),
                    cursor: format!("landed:{landed:020}"),
                    payload: update.to_vec(),
                    hash,
                    learned: None,
                }],
                accepted_cursor: None,
                lazy: false,
            }],
            blobs: Vec::new(),
            received_time: 1,
            result: None,
        };
        store.remote().page().write(&write).map_err(storage_error)?;
        Ok(())
    }
}

/// A device field of `kind` installed from a state image (hex), taught what `learned` names, and
/// admitted frames (hex) in order, each answered `admitted` or its refusal; then its value, the
/// value a hydration of what it would store reads, and one group it authors for a fresh actor,
/// beside a device field that admitted the whole `history` instead: its value, and its verdict on
/// that group; and the bytes it stores. `{ verdicts, value, hydrated, replayed, authored, stored }`.
#[napi(js_name = "testkitFieldInstall")]
pub fn testkit_field_install(
    kind: String,
    image: String,
    learned: String,
    frames: Vec<String>,
    history: Vec<String>,
) -> napi::Result<String> {
    use merge::protocol::CanonicalValue;
    use merge::AuthoredOperation;
    let kind = field_kind(&kind)?;
    let fail = |reason: &str| napi::Error::from_reason(reason.to_owned());
    let image = merge::bytes::decode_hex(&image).map_err(|_| fail("image must be hex"))?;
    let lineage = merge::image::Image::decode(&image)
        .map_err(|error| napi::Error::from_reason(error.refusal().to_string()))?
        .lineage;
    let mut field = storage::testkit::field::MergeField::default().scoped(lineage);
    field.install_image(kind, &image).map_err(storage_error)?;
    field
        .learn_encoded(kind, &learned_hex(&learned)?)
        .map_err(storage_error)?;
    let mut verdicts = Vec::with_capacity(frames.len());
    for frame in &frames {
        let bytes = merge::bytes::decode_hex(frame).map_err(|_| fail("frames must be hex"))?;
        verdicts.push(match field.admit(kind, &bytes) {
            Ok(()) => "admitted".to_owned(),
            Err(storage::StorageError::Inadmissible(refusal)) => refusal.to_string(),
            Err(error) => error.to_string(),
        });
    }
    let value = field.value_json(kind).map_err(storage_error)?;
    let stored = field.image().map_or(0, |image| image.len())
        + field.learned().map_or(0, |learned| learned.len())
        + field.frames_checkpoint().len();
    let hydrated = field
        .reopened(kind)
        .and_then(|reopened| reopened.value_json(kind))
        .map_err(storage_error)?;
    let text = |value: &str| CanonicalValue::String {
        value: value.to_owned(),
    };
    let operation = match kind {
        storage::MergeFieldKind::Text => AuthoredOperation::TextInsert {
            container: None,
            after: None,
            text: "i".to_owned(),
        },
        storage::MergeFieldKind::Count => AuthoredOperation::CountAdd {
            container: None,
            delta: "1".to_owned(),
        },
        storage::MergeFieldKind::Set => AuthoredOperation::SetAdd {
            container: None,
            value: text("image"),
        },
        storage::MergeFieldKind::Doc => AuthoredOperation::MapAssign {
            container: None,
            key: "image".to_owned(),
            value: text("installed"),
        },
    };
    let authored = field
        .author(kind, [0x77; 16], &[operation])
        .map_err(storage_error)?;
    let mut replayed = storage::testkit::field::MergeField::default().scoped(lineage);
    for frame in &history {
        let bytes = merge::bytes::decode_hex(frame).map_err(|_| fail("history must be hex"))?;
        replayed.admit(kind, &bytes).ok();
    }
    let value_replayed = replayed.value_json(kind).map_err(storage_error)?;
    let judged = match replayed.admit(kind, &authored) {
        Ok(()) => "admitted".to_owned(),
        Err(storage::StorageError::Inadmissible(refusal)) => refusal.to_string(),
        Err(error) => error.to_string(),
    };
    Ok(serde_json::json!({
        "verdicts": verdicts,
        "value": value,
        "hydrated": hydrated,
        "replayed": value_replayed,
        "authored": judged,
        "stored": stored,
    })
    .to_string())
}

/// A device field of `kind` standing on the state image `first` (hex), taught `taught` and holding
/// the frames `held` (hex), rebased onto the newer image `second` as a pull that brings it does;
/// then taught `restTaught` and admitted `rest`. `stages` is JSON of those names. Answered as JSON `{ value, replayed, hydrated,
/// cost }`: its value, the value of a field that admitted the whole `history`, what a hydration of
/// what it would store reads, and the heap the rebase alone allocated (`allocated`, `blocks`).
#[napi(js_name = "testkitFieldRebase")]
pub fn testkit_field_rebase(stages: String) -> napi::Result<String> {
    let fail = |reason: &str| napi::Error::from_reason(reason.to_owned());
    let stages: serde_json::Value =
        serde_json::from_str(&stages).map_err(|_| fail("stages are JSON"))?;
    let text = |name: &str| {
        stages[name]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| fail(name))
    };
    let list = |name: &str| -> Vec<String> {
        stages[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|frame| frame.as_str().map(str::to_owned))
            .collect()
    };
    let (kind, first, taught, second, rest_taught) = (
        field_kind(&text("kind")?)?,
        text("first")?,
        text("taught")?,
        text("second")?,
        text("restTaught")?,
    );
    let (held, rest, history) = (list("held"), list("rest"), list("history"));
    let frames = |frames: &[String]| {
        frames
            .iter()
            .map(|frame| merge::bytes::decode_hex(frame).map_err(|_| fail("frames must be hex")))
            .collect::<napi::Result<Vec<_>>>()
    };
    let first = merge::bytes::decode_hex(&first).map_err(|_| fail("an image must be hex"))?;
    let second = merge::bytes::decode_hex(&second).map_err(|_| fail("an image must be hex"))?;
    let lineage = merge::image::Image::decode(&first)
        .map_err(|error| napi::Error::from_reason(error.refusal().to_string()))?
        .lineage;
    let mut field = storage::testkit::field::MergeField::default().scoped(lineage);
    field.install_image(kind, &first).map_err(storage_error)?;
    field
        .learn_encoded(kind, &learned_hex(&taught)?)
        .map_err(storage_error)?;
    for frame in frames(&held)? {
        field.admit(kind, &frame).map_err(storage_error)?;
    }
    field.value_json(kind).map_err(storage_error)?;
    let (cost, rebased) = HEAP.measure(|| field.admit_image(kind, &second));
    rebased.map_err(storage_error)?;
    field
        .learn_encoded(kind, &learned_hex(&rest_taught)?)
        .map_err(storage_error)?;
    for frame in frames(&rest)? {
        field.admit(kind, &frame).map_err(storage_error)?;
    }
    let value = field.value_json(kind).map_err(storage_error)?;
    let hydrated = field
        .reopened(kind)
        .and_then(|reopened| reopened.value_json(kind))
        .map_err(storage_error)?;
    let mut replayed = storage::testkit::field::MergeField::default().scoped(lineage);
    for frame in frames(&history)? {
        replayed.admit(kind, &frame).ok();
    }
    let replayed = replayed.value_json(kind).map_err(storage_error)?;
    Ok(serde_json::json!({
        "value": value,
        "replayed": replayed,
        "hydrated": hydrated,
        "cost": { "allocated": cost.allocated, "blocks": cost.blocks },
    })
    .to_string())
}

fn field_kind(kind: &str) -> napi::Result<storage::MergeFieldKind> {
    match kind {
        "text" => Ok(storage::MergeFieldKind::Text),
        "count" => Ok(storage::MergeFieldKind::Count),
        "set" => Ok(storage::MergeFieldKind::Set),
        "doc" => Ok(storage::MergeFieldKind::Doc),
        _ => Err(napi::Error::from_reason("a merge field kind")),
    }
}
