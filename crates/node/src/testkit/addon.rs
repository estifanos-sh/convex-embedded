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

/// Deliver frames (hex) in order to one Rust merge engine of `kind` at `epoch`, answered as JSON
/// `{ observed, verdicts }`: the engine's observation table, and per frame `applied`, `withheld`,
/// or the refusal code its decoder or admission gave it. A frame refused on arrival answers for
/// itself, since a refusal claims no identity; any other answers as its group ends up.
#[napi(js_name = "testkitMergeApply")]
pub fn testkit_merge_apply(
    kind: String,
    epoch: String,
    frames: Vec<String>,
) -> napi::Result<String> {
    use merge::protocol::{Container, ContainerKind};
    let kind = match kind.as_str() {
        "text" => ContainerKind::Text,
        "count" => ContainerKind::Count,
        "set" => ContainerKind::Set,
        "doc" => ContainerKind::Map,
        _ => return Err(napi::Error::from_reason("unknown field kind")),
    };
    let mut engine = merge::Engine::new(
        &epoch,
        &[Container {
            id: String::new(),
            kind,
        }],
    )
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

/// Deliver frames (hex) in order to one Rust merge engine of `kind` at epoch 0, answered as the
/// JSON `merge::Engine::listings` reads: every slot's contributions with their dispositions and
/// its conflict. A frame the decoder refuses is skipped.
#[napi(js_name = "testkitMergeList")]
pub fn testkit_merge_list(kind: String, frames: Vec<String>) -> napi::Result<String> {
    use merge::protocol::{Container, ContainerKind};
    let kind = match kind.as_str() {
        "text" => ContainerKind::Text,
        "count" => ContainerKind::Count,
        "set" => ContainerKind::Set,
        "doc" => ContainerKind::Map,
        _ => return Err(napi::Error::from_reason("unknown field kind")),
    };
    let mut engine = merge::Engine::new(
        "0",
        &[Container {
            id: String::new(),
            kind,
        }],
    )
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
    Ok(engine.listings().to_string())
}

/// Deliver frames (hex) in order to one Rust merge engine of `kind` at epoch 0, then answer the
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
    let mut engine = merge::Engine::new(
        "0",
        &[Container {
            id: String::new(),
            kind,
        }],
    )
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

/// Author a drawn history (`merge::testkit::Step`s as JSON) into a field of `kind` at epoch 0,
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
/// of a Convex JSON value), or `contextRoot { table, rowId, field, epoch,
/// leaves: [[actor (hex), counter, height]] }` with counters, heights and the epoch as decimal
/// strings. Answers the derived value as the TypeScript side spells it, or `null` when refused.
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
            let scope = CausalScope::new(&final_lineage()?, number(&request["epoch"])?);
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
    /// Drafts one group from a plan on this store's field without committing it, as the field's
    /// writer would author it next: the storage tests' stand-in for a device that authors a group
    /// and hands it to its deployment before its own store holds it. Answers
    /// `{ groupId, result, update }` as JSON, the update as hex.
    #[napi(js_name = "testkitDraft")]
    pub fn testkit_draft(
        &self,
        table: String,
        row_id: String,
        field: String,
        kind: String,
        plan: String,
    ) -> napi::Result<String> {
        let request = storage::MergeFieldAuthorRequest {
            table,
            row_id,
            field,
            kind: field_kind(&kind)?,
        };
        let store = self.lane.store()?;
        let plan = storage::MergeAuthorPlan::from_json(&plan).map_err(storage_error)?;
        let executed = store
            .merge()
            .author()
            .execute(request, plan)
            .map_err(storage_error)?;
        Ok(serde_json::json!({
            "groupId": { "bytes": executed.group_id.bytes, "key": executed.group_id.key },
            "result": executed.result,
            "update": merge::bytes::hex(&executed.update),
        })
        .to_string())
    }

    /// Drafts one visibility group, as `testkitDraft` drafts a plan's.
    #[napi(js_name = "testkitDraftVisibility")]
    pub fn testkit_draft_visibility(
        &self,
        table: String,
        row_id: String,
        field: String,
        kind: String,
        target: String,
        visible: bool,
    ) -> napi::Result<String> {
        let request = storage::MergeFieldAuthorRequest {
            table,
            row_id,
            field,
            kind: field_kind(&kind)?,
        };
        let target: storage::MergeToken = serde_json::from_str(&target)
            .map_err(|error| napi::Error::from_reason(error.to_string()))?;
        let store = self.lane.store()?;
        let group = store
            .merge()
            .visibility()
            .encode(request, &target, visible)
            .map_err(storage_error)?;
        Ok(serde_json::json!({
            "groupId": { "bytes": group.group_id.bytes, "key": group.group_id.key },
            "result": { "bytes": group.operation_id.bytes, "key": group.operation_id.key },
            "update": merge::bytes::hex(&group.update),
        })
        .to_string())
    }

    /// Lands an update another replica authored in one field of this store, as the group a pull
    /// delivers: the storage tests' stand-in for the deployment carrying it here.
    #[napi(js_name = "testkitLand")]
    pub fn testkit_land(
        &self,
        table: String,
        row_id: String,
        field: String,
        kind: String,
        update: napi::bindgen_prelude::Uint8Array,
    ) -> napi::Result<()> {
        let kind = field_kind(&kind)?;
        let store = self.lane.store()?;
        let now =
            storage::wall_ms().map_err(|error| napi::Error::from_reason(error.to_string()))?;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "wall milliseconds fit an i64 for millennia"
        )]
        storage::testkit::intent_write(
            &store,
            &storage::FieldAt::new(&table, &row_id, &field),
            kind,
            &storage::MergeOperation::FieldMerge {
                update: update.to_vec(),
            },
            now as i64,
        )
        .map_err(storage_error)?;
        Ok(())
    }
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
