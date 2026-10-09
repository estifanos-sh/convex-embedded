//! Seeding hooks for the binding crates' tests (`remote`, `node`, `mobile`), compiled only under
//! the `testkit` feature their dev-dependencies enable. Each hook writes a record the product
//! only ever writes as part of a larger operation (a commit's push envelope, a pull's manifest,
//! an authored intent), so a test can start from that state without replaying the whole flow.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

pub use super::migration::policy::QueuePolicyCursor;
pub use super::projection::{HYDRATIONS, PAGE_READS, PAGE_WRITES, TEXT_SCALARS};
pub use super::records::{records, tables};
pub use crate::field::canonical::Canonical;
pub use crate::field::testkit as field;
pub use crate::field::testkit::{read_json, read_request};
pub use crate::field::{plan, MergeAuthorExecution};
pub use crate::field::{InertReason, MergeReadInertEntry};
pub use crate::keyspace::record::{digest, PINNED};
pub use crate::keyspace::search::TEXT_INDEX_WORK;
pub use crate::types::origin::{IdentityState, Origin, OriginDisposition};
pub use crate::types::{OriginCursor, LAYOUT_DIGESTS, MANIFEST_PARSES, PAYLOAD_DIGESTS};

use super::{merge_hydrated_field_key, REMOTE_PUSH_ENVELOPE_PREFIX};
use crate::{
    ColumnDef, EmbeddedStore, IndexDef, MergeEffectRecord, MergeFieldManifest,
    MergeRepositoryIntent, MergeRepositoryIntentKind, Page, StorageError, StoreSchema, TableDef,
    TablePlacement,
};

/// The seeded stream merge actors are drawn from while one is set: the seed and the draws taken.
/// Process-wide, because a native store authors on its own lane thread, not the caller's.
static ACTORS: std::sync::Mutex<Option<(u64, u64)>> = std::sync::Mutex::new(None);

/// Draw every later merge actor in this process from `seed`, in order, instead of at random, so a
/// counted gate whose cost follows its identities' hashes reads alike on every run; `None` draws
/// at random again. Restarting a seed restarts its stream.
pub fn actors(seed: Option<u64>) {
    let mut held = ACTORS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *held = seed.map(|seed| (seed, 0));
}

/// The canonical paths whose next store job panics, each armed once.
static FAULTS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Makes the next job or close of the store open at `path` panic inside its run, as an engine bug
/// would.
pub fn panic(path: &str) {
    FAULTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(super::core::lock_key(path));
}

/// Panics when a fault is armed for the store whose canonical path is `path_key`.
pub(crate) fn fault(path_key: &str) {
    let mut faults = FAULTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(at) = faults.iter().position(|armed| armed == path_key) else {
        return;
    };
    faults.swap_remove(at);
    drop(faults);
    panic!("testkit fault armed for {path_key}");
}

/// The next actor of the seeded stream, if one is set.
pub(crate) fn actor() -> Option<[u8; 16]> {
    let mut held = ACTORS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (seed, drawn) = held.as_mut()?;
    let digest = Sha256::new()
        .chain_update(seed.to_be_bytes())
        .chain_update(drawn.to_be_bytes())
        .finalize();
    *drawn += 1;
    let mut actor = [0; 16];
    actor.copy_from_slice(&digest[..16]);
    Some(actor)
}

/// A `ValidatorJSON` as the value the binding carries it as: the JSON's own structure, every number
/// a double, and no Convex JSON tag read.
#[must_use]
pub fn validator(json: serde_json::Value) -> value::Value {
    match json {
        serde_json::Value::Null => value::Value::Null,
        serde_json::Value::Bool(flag) => value::Value::Boolean(flag),
        serde_json::Value::Number(number) => {
            value::Value::Float64(number.as_f64().unwrap_or(f64::NAN))
        }
        serde_json::Value::String(text) => value::Value::String(text),
        serde_json::Value::Array(items) => {
            value::Value::Array(items.into_iter().map(validator).collect())
        }
        serde_json::Value::Object(fields) => value::Value::Object(
            fields
                .into_iter()
                .map(|(name, field)| (name, validator(field)))
                .collect(),
        ),
    }
}

/// The bytes a generation's meta keeps `schema` as.
#[must_use]
pub fn schema_encode(schema: &StoreSchema) -> Vec<u8> {
    schema.encode()
}

/// The schema a generation's meta keeps in `bytes`.
pub fn schema_decode(bytes: &[u8]) -> Result<StoreSchema, StorageError> {
    StoreSchema::read(bytes)
}

/// A logical clock far above any wall-minted HLC value, for records that must win LWW in tests.
#[must_use]
pub fn dominating_clock() -> Option<f64> {
    Some(4.0e15)
}

/// A directory one test owns: named by a random id, never by the process id (ids are reused), and
/// removed with everything in it when the guard drops, unless `CRASH_KEEP` asks to keep it.
pub struct Scratch {
    dir: PathBuf,
    names: AtomicU64,
}

thread_local! {
    /// The scratch of the test running on this thread. A test's thread ends with the test, and a
    /// thread-local drops when its thread ends, so every path a test takes is gone after it,
    /// however the test ended.
    static CURRENT: Scratch = Scratch::new();
}

impl Scratch {
    /// A fresh directory under the system temp dir.
    #[must_use]
    pub fn new() -> Self {
        let dir =
            std::env::temp_dir().join(format!("convex-embedded-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create a test scratch directory");
        Self {
            dir,
            names: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// A path for `name` in this directory, distinct from every other it has handed out.
    #[must_use]
    pub fn join(&self, name: &str) -> PathBuf {
        let at = self.names.fetch_add(1, Ordering::Relaxed);
        self.dir.join(format!("{at}-{name}"))
    }

    /// A store path for `name` in the calling test's own scratch.
    #[must_use]
    pub fn path(name: &str) -> PathBuf {
        CURRENT.with(|scratch| scratch.join(name))
    }
}

impl Default for Scratch {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::env::var_os("CRASH_KEEP").is_none() {
            std::fs::remove_dir_all(&self.dir).ok();
        }
    }
}

/// `issues` with a `by_status` index, plus a column-less `t`.
#[must_use]
pub fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            TableDef {
                search_indexes: Vec::new(),
                name: "issues".into(),
                placement: TablePlacement::Replicated,
                columns: vec![ColumnDef {
                    name: "status".into(),
                    field: None,
                }],
                merge_fields: vec![],
                document: None,
                indexes: vec![IndexDef {
                    name: "by_status".into(),
                    fields: vec!["status".into()],
                    columns: None,
                }],
            },
            TableDef {
                search_indexes: Vec::new(),
                name: "t".into(),
                placement: TablePlacement::Replicated,
                columns: vec![],
                merge_fields: vec![],
                document: None,
                indexes: vec![],
            },
        ],
    }
}

/// A document's data as a write carries it, from its Convex JSON text.
#[must_use]
pub fn data(json: &str) -> value::Value {
    crate::json::parse_pending(json).expect("document data is Convex JSON")
}

/// A read document's Convex JSON text.
#[must_use]
pub fn text(value: &crate::Value) -> String {
    crate::json::text(value)
}

#[must_use]
pub fn parse_docs(page: &Page) -> Vec<serde_json::Value> {
    page.documents()
        .expect("page rows")
        .iter()
        .map(crate::json::encode)
        .collect()
}

pub fn envelope_write(
    store: &EmbeddedStore,
    op_id: &str,
    ordinal: i64,
    envelope_json: &str,
    now_ms: i64,
) -> Result<(), StorageError> {
    // Queued as a commit queues one: naming its first replay and its logical fingerprint unless the
    // envelope already does.
    let mut queued = push(envelope_json)?.push;
    if queued.logical_fingerprint.is_empty() {
        queued.logical_fingerprint = merge::bytes::hex(&crate::store::Sha256::digest(
            crate::store::push_encode(&queued),
        ));
    }
    if queued.replay_id.is_empty() {
        queued.replay_id.clone_from(&queued.mutation_id);
    }
    let encoded = crate::store::push_encode(&queued);
    store.read(|txn| {
        txn.atomic(|| {
            txn.commit_seq_note(ordinal);
            txn.watermark_write(
                &format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{op_id}"),
                ordinal,
                Some(&encoded),
                now_ms,
            )?;
            txn.origin_record_put(
                op_id.as_bytes(),
                &crate::types::Origin::PushEnvelope(encoded.clone()),
            )
        })
    })
}

#[cold]
#[inline(never)]
fn unspelled(what: &str) -> StorageError {
    StorageError::Decode {
        expected: "a push spelled as its JSON",
        index: 0,
        got: what.to_owned(),
    }
}

/// The queued push record `json` spells, as a commit carries it.
pub fn record(json: &str) -> Result<Vec<u8>, StorageError> {
    Ok(crate::store::push_encode(&push(json)?.push))
}

/// A queued push spelled as the JSON tests write one: the record, and the merge effects it names
/// with their bytes where the spelling carries them.
#[expect(
    clippy::too_many_lines,
    reason = "one reading per field of the push the spelling names"
)]
pub fn push(json: &str) -> Result<crate::types::QueuedPush, StorageError> {
    use crate::push::{Checkpoint, Effect, Image, Insert, Push, Read, Runtime, Witness};
    use base64::Engine as _;
    use serde_json::Value as Json;
    let value: Json = serde_json::from_str(json).map_err(|error| unspelled(&error.to_string()))?;
    let text = |value: &Json, name: &str| {
        value
            .get(name)
            .and_then(Json::as_str)
            .map(str::to_owned)
            .ok_or_else(|| unspelled(name))
    };
    let optional =
        |value: &Json, name: &str| value.get(name).and_then(Json::as_str).map(str::to_owned);
    let list = |value: &Json, name: &str| -> Vec<Json> {
        value
            .get(name)
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let texts = |value: &Json, name: &str| -> Vec<String> {
        list(value, name)
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect()
    };
    let number = |value: &Json, name: &str| value.get(name).and_then(Json::as_f64).unwrap_or(0.0);
    let convex = |value: Option<&Json>| value.cloned().map(crate::json::decode_pending).transpose();
    let runtime = value.get("clientRuntime").cloned().unwrap_or(Json::Null);
    let local_inserts = texts(&value, "localInserts");
    let inserts = list(&value, "inserts")
        .iter()
        .enumerate()
        .map(|(ordinal, insert)| {
            Ok(Insert {
                table: text(insert, "table")?,
                local_id: optional(insert, "localId")
                    .or_else(|| local_inserts.get(ordinal).cloned())
                    .unwrap_or_default(),
            })
        })
        .collect::<Result<_, StorageError>>()?;
    let reads = list(&value, "reads")
        .iter()
        .map(|read| {
            Ok(Read {
                table: text(read, "table")?,
                row_id: text(read, "rowId")?,
                merge: list(read, "merge")
                    .iter()
                    .map(|witness| {
                        Ok(Witness {
                            field: text(witness, "field")?,
                            cursor: optional(witness, "cursor"),
                        })
                    })
                    .collect::<Result<_, StorageError>>()?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    let after_images = list(&value, "afterImages")
        .iter()
        .map(|image| {
            Ok(
                if optional(image, "content").as_deref() == Some("deleted") {
                    Image::Deleted {
                        table: text(image, "table")?,
                        row_id: text(image, "rowId")?,
                    }
                } else {
                    Image::Value {
                        table: text(image, "table")?,
                        row_id: text(image, "rowId")?,
                        value: convex(image.get("value"))?.unwrap_or(value::Value::Null),
                        collaborative: convex(image.get("collaborative"))?,
                        creation_time: number(image, "creationTime"),
                    }
                },
            )
        })
        .collect::<Result<_, StorageError>>()?;
    let revision_checkpoints = list(&value, "revisionCheckpoints")
        .iter()
        .map(|checkpoint| {
            Ok(Checkpoint {
                operation: text(checkpoint, "operation")?,
                table: text(checkpoint, "table")?,
                row_id: text(checkpoint, "rowId")?,
                revision: convex(checkpoint.get("revision"))?,
                id_paths: texts(checkpoint, "idPaths"),
            })
        })
        .collect::<Result<_, StorageError>>()?;
    let mut merge = Vec::new();
    let mut effects = Vec::new();
    for effect in list(&value, "merge") {
        merge.push(Effect {
            table: text(&effect, "table")?,
            row_id: text(&effect, "rowId")?,
            field: text(&effect, "field")?,
            effect_id: text(&effect, "effectId")?,
        });
        let Some(payload) = effect.get("payload") else {
            continue;
        };
        let payload = payload
            .get("$bytes")
            .and_then(Json::as_str)
            .and_then(|text| base64::engine::general_purpose::STANDARD.decode(text).ok())
            .ok_or_else(|| unspelled("payload"))?;
        effects.push(crate::types::MergeEffectRecord {
            effect_id: text(&effect, "effectId")?,
            actor_id: optional(&effect, "actorId"),
            table: text(&effect, "table")?,
            row_id: text(&effect, "rowId")?,
            field: text(&effect, "field")?,
            kind: crate::types::MergeFieldKind::decode(&text(&effect, "kind")?)
                .ok_or_else(|| unspelled("kind"))?,
            payload,
            hash: text(&effect, "hash")?,
            intent: convex(effect.get("intent"))?,
            status: crate::types::MergeEffectStatus::Pending,
            append_cursor: None,
            created_time: 0,
        });
    }
    Ok(crate::types::QueuedPush {
        push: Push {
            mutation_id: text(&value, "mutationId")?,
            replay_id: optional(&value, "replayId").unwrap_or_default(),
            logical_fingerprint: optional(&value, "logicalFingerprint").unwrap_or_default(),
            commit_seq: value.get("commitSeq").and_then(Json::as_i64).unwrap_or(0),
            runtime: Runtime {
                schema_hash: optional(&runtime, "schemaHash").unwrap_or_default(),
                module_graph_hash: optional(&runtime, "moduleGraphHash").unwrap_or_default(),
                contract_id: optional(&runtime, "contractId").unwrap_or_default(),
            },
            function_name: optional(&value, "functionName").unwrap_or_default(),
            args: convex(value.get("args"))?.unwrap_or(value::Value::Null),
            id_paths: texts(&value, "idPaths"),
            mutation_time: number(&value, "mutationTime"),
            random_seed: optional(&value, "randomSeed").unwrap_or_default(),
            local_schedules: texts(&value, "localSchedules"),
            inserts,
            reads,
            uploads: u32::try_from(list(&value, "uploads").len()).unwrap_or(u32::MAX),
            after_images,
            merge,
            revision_checkpoints,
        },
        effects,
    })
}

pub fn manifest_write(
    store: &EmbeddedStore,
    manifest: &MergeFieldManifest,
) -> Result<(), StorageError> {
    store.read(|txn| {
        let wrote = txn.atomic(|| {
            let wrote = txn.merge_manifest_write(manifest)?;
            let (doc, _) = txn.merge_repository_hydrate(manifest)?;
            txn.merge_rendered_write(manifest, &doc)?;
            Ok(wrote)
        })?;
        if wrote {
            txn.store().hydrated_field_cache.lock().clear();
        }
        Ok(())
    })
}

pub fn intent_apply(
    store: &EmbeddedStore,
    request: &MergeRepositoryIntent,
) -> Result<Option<MergeEffectRecord>, StorageError> {
    store.read(|txn| {
        MergeRepositoryIntent::decode(request)?;
        let reservation = match &request.intent {
            MergeRepositoryIntentKind::Initializer { .. } => None,
            _ => Some(txn.atomic(|| txn.merge_writer_reserve_field(&request.at(), request.kind))?),
        };
        let (effect, manifest, doc, bytes) = txn.atomic(|| {
            let applied = txn.merge_repository_intent_apply(request, reservation.as_ref())?;
            txn.merge_rendered_write(&applied.1, &applied.2)?;
            Ok(applied)
        })?;
        txn.store().hydrated_field_cache.lock().insert(
            merge_hydrated_field_key(&manifest),
            doc,
            bytes,
        );
        Ok(effect)
    })
}

pub fn intent_write(
    store: &EmbeddedStore,
    at: &crate::FieldAt<'_>,
    kind: crate::MergeFieldKind,
    op: &crate::MergeOperation,
    now_ms: i64,
) -> Result<Vec<u8>, StorageError> {
    let replica_id = store.replica().id()?;
    let seed = store.read(|txn| {
        if txn.merge_manifest_read(at)?.is_none() {
            txn.read_plain_field_value(at.table, at.row_id, at.field)
        } else {
            Ok(None)
        }
    })?;
    let intent = (kind != crate::MergeFieldKind::Doc)
        .then_some(seed)
        .flatten()
        .map_or_else(
            || MergeRepositoryIntentKind::Operation(op.clone()),
            |seed| MergeRepositoryIntentKind::SeededOperation {
                operation: op.clone(),
                seed,
            },
        );
    let request = MergeRepositoryIntent {
        effect_id: super::codec::merge_effect_id_for_intent(now_ms, 0, at, &intent),
        actor_id: super::hex(&replica_id),
        table: at.table.to_owned(),
        row_id: at.row_id.to_owned(),
        field: at.field.to_owned(),
        kind,
        intent,
        created_time: now_ms,
    };
    let effect = intent_apply(store, &request)?.ok_or_else(|| {
        StorageError::Unsatisfiable("merge repository intent produced an empty update".to_owned())
    })?;
    Ok(effect.payload)
}

/// Records the store as written under another physical layout, as an artifact built from a
/// rotated contract would have left it.
pub fn active_contract_rotate(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.read(|txn| {
        txn.atomic(|| {
            let mut contract = txn.active_contract()?;
            contract.bootstrap_layout_hash = "0".repeat(64);
            txn.write_bootstrap(
                crate::keyspace::bootstrap::ACTIVE_CONTRACT_KEY,
                &contract.encode(),
            )
        })
    })
}

/// Opens a store over `io`, so a test can fail the store's own file operations.
pub fn open_on(
    io: std::sync::Arc<dyn crate::driver::Files>,
    path: &str,
) -> Result<EmbeddedStore, StorageError> {
    EmbeddedStore::open_on(path, "", "", Some(io))
}

/// Opens the engine under the store at `path` alone and closes it again without durable work,
/// so a cost gate can tell the engine's own open from the store's.
pub fn engine_open(path: &str) -> Result<(), StorageError> {
    crate::driver::Driver::open(path)?.close(false)
}

/// A semantic-corpus attempt through one device ingest path; see `field::corpus::attempt`.
#[must_use]
pub fn semantic_attempt(
    kind: &str,
    path: &str,
    accepted: &[Vec<u8>],
    attempt: &[Vec<u8>],
) -> serde_json::Value {
    crate::field::corpus::attempt(kind, path, accepted, attempt)
}

/// The canonical lineage key of a field on a row the deployment created: its final key.
#[must_use]
pub fn final_lineage(table: &str, hosted_row_id: &str, field: &str) -> [u8; 32] {
    merge::checkpoint::FieldLineage::Final {
        table: table.to_owned(),
        hosted_row_id: hosted_row_id.to_owned(),
        field: field.to_owned(),
    }
    .key()
}

/// `update` with every frame naming `lineage` as its field's: history authored into an unscoped
/// field, carried to the field a test pulls it into, as its author would have authored it there.
#[must_use]
pub fn relineage(update: &[u8], lineage: [u8; 32]) -> Vec<u8> {
    let at = merge::Prelude::offset("fieldLineage").unwrap_or(merge::Prelude::BYTES);
    let root_at = merge::Prelude::offset("contextRoot").unwrap_or(merge::Prelude::BYTES);
    let Ok(update) = merge::Update::decode(update) else {
        return update.to_vec();
    };
    let frames = update.frames();
    // The context root binds the field, so carrying frames to another lineage re-derives each
    // root, rebuilding its context from its witness against the frames before it; an update whose
    // roots do not resolve keeps them as forged.
    let roots = frames
        .iter()
        .map(|frame| merge::decode_group(frame))
        .collect::<Result<Vec<_>, _>>()
        .ok()
        .and_then(|groups| merge::engine::rescoped_roots(&groups, Some(lineage)).ok());
    let scoped: Vec<Vec<u8>> = frames
        .iter()
        .enumerate()
        .map(|(index, frame)| {
            let mut frame = frame.to_vec();
            if let Some(part) = frame.get_mut(at..at + 32) {
                part.copy_from_slice(&lineage);
            }
            let root = roots.as_ref().and_then(|roots| roots.get(index));
            if let (Some(root), Some(part)) = (root, frame.get_mut(root_at..root_at + 32)) {
                part.copy_from_slice(root);
            }
            frame
        })
        .collect();
    match update {
        merge::Update::Frame(_) => scoped.into_iter().next().unwrap_or_default(),
        merge::Update::Checkpoint(_) => {
            merge::checkpoint::Checkpoint::new(scoped.iter().map(Vec::as_slice).collect()).encode()
        }
    }
}

impl EmbeddedStore {
    /// What the store's engine holds in memory.
    pub fn memory(&self) -> Result<lsm::Memory, StorageError> {
        self.driver.memory()
    }

    /// Engine keys this store's statements have read and written: the work cost gates count.
    #[must_use]
    pub fn work(&self) -> u64 {
        self.driver.work()
    }

    /// Where the bytes of the store's engine files go.
    pub fn stored(&self) -> Result<lsm::Stored, StorageError> {
        self.driver.stored()
    }

    /// Segment blocks the engine has decoded since the store opened.
    #[must_use]
    pub fn decoded(&self) -> usize {
        self.driver.decoded()
    }

    /// Rewrites every projection root's manifest version and layout, so a test can stale them.
    pub fn projection_roots_rewrite(
        &self,
        rewrite: &dyn Fn(i64, &str) -> (i64, String),
    ) -> Result<(), StorageError> {
        self.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.projection_roots_rewrite(rewrite))
        })
    }

    /// Rewrites every projection page's bytes, so a test can corrupt them.
    pub fn projection_pages_rewrite(
        &self,
        rewrite: &dyn Fn(&[u8]) -> Vec<u8>,
    ) -> Result<(), StorageError> {
        self.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.projection_pages_rewrite(rewrite))
        })
    }

    /// The projection root `at`'s text holds, encoded, beside the root a projection built whole
    /// from the field's chunks as it stands encodes; `None` when the field keeps no projection.
    pub fn projection_canonical(
        &self,
        at: &crate::FieldAt<'_>,
    ) -> Result<Option<(String, String)>, StorageError> {
        self.read(|txn| {
            let Some(manifest) = txn.merge_manifest_read(at)? else {
                return Ok(None);
            };
            let Some(stored) =
                txn.merge_projection_root(&manifest, super::projection::Projected::Root)?
            else {
                return Ok(None);
            };
            let (doc, _) = txn.merge_repository_hydrate(&manifest)?;
            doc.materialize(manifest.kind)?;
            let built = doc.with_materialized_engine(manifest.kind, |engine| {
                let materialized = engine.materialized();
                let chunks = materialized
                    .text_chunks(merge::protocol::Address::Root)
                    .unwrap_or_default();
                crate::field::TextRoot::build(
                    &chunks,
                    |start, count| {
                        materialized
                            .text_scalars(merge::protocol::Address::Root, start)
                            .into_iter()
                            .flatten()
                            .take(count)
                            .collect()
                    },
                    &mut merge::hash::HashMap::default(),
                    &mut crate::field::Located::default(),
                )
            })?;
            Ok(Some((stored.encode(), built.encode())))
        })
    }

    /// How many projection pages the store holds.
    pub fn projection_pages_count(&self) -> Result<usize, StorageError> {
        self.read(|txn| txn.driver.keys(&mut |keys| keys.projection_pages_count()))
    }

    /// Every entry the store's engine holds, in key order, each labelled with the keyspace or
    /// table it belongs to, so a test can digest what a sequence of writes left.
    pub fn entries(&self) -> Result<Vec<crate::keyspace::table::Entry>, StorageError> {
        self.read(|txn| txn.driver.keys(&mut |keys| keys.entries()))
    }

    /// The snapshot of one row's rev, `{ deleted, creationTime?, fields }`, or `None` when the
    /// store holds no such rev.
    pub fn rev_snapshot(
        &self,
        table: &str,
        document_id: &str,
        rev_id: &str,
    ) -> Result<Option<serde_json::Value>, StorageError> {
        let key = crate::types::RevKey {
            rev_id: rev_id.to_owned(),
            row: crate::types::RowKey {
                table: table.to_owned(),
                document_id: document_id.to_owned(),
            },
        };
        let state = self.read(|txn| txn.read_rev(&key))?;
        state
            .map(|state| {
                value::Value::decode(&state.snapshot)
                    .map(|snapshot| crate::json::encode(&snapshot))
                    .map_err(|refusal| StorageError::Unsatisfiable(refusal.expected.to_owned()))
            })
            .transpose()
    }

    /// The parent of one row's archived rev, or `None` when the store holds no archived rev under
    /// that id.
    pub fn rev_archived(
        &self,
        table: &str,
        document_id: &str,
        rev_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let key = crate::types::RevKey {
            rev_id: rev_id.to_owned(),
            row: crate::types::RowKey {
                table: table.to_owned(),
                document_id: document_id.to_owned(),
            },
        };
        let state = self.read(|txn| txn.read_rev(&key))?;
        Ok(state.and_then(|state| {
            state
                .lifecycle
                .archived()
                .map(|archived| archived.parent.clone())
        }))
    }

    /// How many origin records of `kind` the store holds, in every generation.
    pub fn origin_count(&self, kind: i64) -> Result<usize, StorageError> {
        self.read(|txn| txn.driver.keys(&mut |keys| keys.origin_count(kind)))
    }
}

/// The reasons a field of `kind` lists its inert operations for once it holds the updates
/// `first`, then again once the same field also holds `then`: what an inert listing reads, kept
/// between the two and renewed by the second.
pub fn inert_reasons(
    kind: crate::MergeFieldKind,
    first: &[Vec<u8>],
    then: &[Vec<u8>],
) -> Result<(Vec<String>, Vec<String>), StorageError> {
    let reasons = |field: &crate::field::MergeField| -> Result<Vec<String>, StorageError> {
        Ok(field
            .inert(kind)?
            .iter()
            .map(|(_, reason)| {
                serde_json::to_value(reason).map_or_else(
                    |_| String::new(),
                    |value| value.as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect())
    };
    let mut field = crate::field::MergeField::default();
    for update in first {
        field.admit(kind, update)?;
    }
    let before = reasons(&field)?;
    for update in then {
        field.admit(kind, update)?;
    }
    Ok((before, reasons(&field)?))
}

/// One collaborative field of a row exported whole: its checkpoint's bytes and their digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    pub field: String,
    pub kind: crate::MergeFieldKind,
    pub bytes: Vec<u8>,
    pub hash: String,
}

/// Every collaborative field `row_id` holds, with `ops` staged over it, each exported as one
/// checkpoint: what a test seeds a pulled field or a forged history from.
pub fn export(
    store: &EmbeddedStore,
    table: &str,
    row_id: &str,
    ops: &[crate::MergeOp],
) -> Result<Vec<Exported>, StorageError> {
    store.read(|txn| {
        let definition = txn.store().def(table)?;
        let replica_id = txn.merge_fork_replica()?;
        let mut values = Vec::with_capacity(definition.merge_fields.len());
        for field in &definition.merge_fields {
            let Some(doc) = txn.merge_forked_field(table, row_id, field, ops, replica_id)? else {
                continue;
            };
            if doc.image().is_some() {
                return Err(StorageError::Unsatisfiable(
                    "a field standing on an image exports no frames alone".to_owned(),
                ));
            }
            let bytes = doc.frames_checkpoint();
            values.push(Exported {
                field: field.field.clone(),
                kind: field.kind,
                hash: merge::bytes::hex(&Sha256::digest(&bytes)),
                bytes,
            });
        }
        Ok(values)
    })
}

/// Sets a row's id mapping to `mapping`, or drops it for `None`, standing in for a write that
/// lost the mapping the product keeps beside the row.
pub fn id_mapping_set(
    store: &EmbeddedStore,
    table: &str,
    local_id: &str,
    mapping: Option<&crate::IdMappingContent>,
) -> Result<(), StorageError> {
    store.read(|txn| {
        txn.atomic(|| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.id_mapping_delete(&identity, table, local_id))?;
            match mapping.cloned() {
                Some(mapping) => txn.id_write(&crate::IdMapping {
                    table: table.to_owned(),
                    local_id: local_id.to_owned(),
                    mapping,
                    created_time: 1,
                    updated_time: 1,
                }),
                None => Ok(()),
            }
        })
    })
}
