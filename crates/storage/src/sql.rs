//! SeaQuery-backed SQL construction for the Turso storage driver.
//!
//! This module owns every SQL statement shape. It uses `SeaQuery` for schema/query construction,
//! then hands final `SQLite` SQL text plus explicitly ordered Turso bind values to the driver.

use std::{borrow::Cow, sync::LazyLock};

use sea_query::{
    Alias, Asterisk, ColumnDef as SqlColumnDef, Cond, ConditionalStatement, Expr, ExprTrait, Func,
    Index, IntoCondition, Order as SqlOrder, Query, SqliteQueryBuilder, Table,
};
use turso_core::Value;

use crate::error::StorageError;
use crate::types::{
    Bound, ColValue, ColumnDef, CountSpec, Order, ReadSpec, TableDef, TablePlacement,
};

/// Hard ceiling on rows in one page. Mirrors `READ_CAP` in the TS.
pub const READ_CAP: usize = 32_768;

/// Page size used when `ReadSpec::page_size` is omitted. Mirrors `DEFAULT_READ_PAGE` in the TS.
pub const DEFAULT_READ_PAGE: usize = 1_024;

/// Applied once per connection by the driver, in order. `cache_size` is negative so turso reads it as
/// a KiB ceiling (page-size independent, identical on native and wasm): turso defaults the page cache
/// to 2000 pages on native but 100000 (~400 MiB at the 4 KiB page) on wasm, so leaving it unset let a
/// browser store grow its cache toward that ceiling. `-16384` bounds both platforms at 16 MiB.
pub(crate) const PRAGMAS: [&str; 5] = [
    "PRAGMA journal_mode = WAL",
    "PRAGMA synchronous = NORMAL",
    "PRAGMA cache_size = -16384",
    "PRAGMA temp_store = MEMORY",
    "PRAGMA locking_mode = EXCLUSIVE",
];

/// Lists every table name so startup can distinguish a new store from an incompatible one and
/// reconcile app-owned tables without touching detached data.
pub(crate) const LIST_TABLES: &str = "SELECT name FROM sqlite_master WHERE type = 'table'";

pub(crate) const BEGIN_TRANSACTION: &str = "BEGIN";
pub(crate) const COMMIT: &str = "COMMIT";
pub(crate) const ROLLBACK: &str = "ROLLBACK";

pub(crate) const BOOTSTRAP: &str = "__embedded_bootstrap";
pub(crate) const ORIGIN: &str = "__embedded_origin";
pub(crate) const ORIGIN_PAYLOAD: &str = "__embedded_origin_payload";
pub(crate) const ACTIVE_GENERATION_KEY: &str = "active_generation";
pub(crate) const NEXT_GENERATION_KEY: &str = "next_generation";
pub(crate) const ACTIVE_CONTRACT_KEY: &str = "active_contract";
/// Setup-plan identity is deliberately separate from the durable `StoreContract`.
pub(crate) const ACTIVE_SETUP_HASH_KEY: &str = "active_setup_hash";
pub(crate) const CANDIDATE_GENERATION_KEY: &str = "candidate_generation";
pub(crate) const CANDIDATE_SOURCE_KEY: &str = "candidate_source";
pub(crate) const CANDIDATE_CONTRACT_KEY: &str = "candidate_contract";
pub(crate) const CANDIDATE_SETUP_HASH_KEY: &str = "candidate_setup_hash";
/// Independent durable phases for an unpublished candidate.
pub(crate) const CANDIDATE_COPY_STATE_KEY: &str = "candidate_copy_state";
pub(crate) const CANDIDATE_MATERIALIZE_STATE_KEY: &str = "candidate_materialize_state";
pub(crate) const CANDIDATE_SETUP_STATE_KEY: &str = "candidate_setup_state";
pub(crate) const CANDIDATE_FINALIZE_STATE_KEY: &str = "candidate_finalize_state";
pub(crate) const CANDIDATE_COPY_CURSOR_KEY: &str = "candidate_copy_cursor";
pub(crate) const CANDIDATE_MATERIALIZE_CURSOR_KEY: &str = "candidate_materialize_cursor";
pub(crate) const CANDIDATE_QUEUE_POLICY_STATE_KEY: &str = "candidate_queue_policy_state";
pub(crate) const CANDIDATE_QUEUE_POLICY_CURSOR_KEY: &str = "candidate_queue_policy_cursor";
pub(crate) const CANDIDATE_DELETE_STATE_KEY: &str = "candidate_delete_state";
pub(crate) const DELETED_GENERATIONS_KEY: &str = "deleted_generations";
pub(crate) const PAYLOAD_CLEANUP_GENERATION_KEY: &str = "payload_cleanup_generation";
pub(crate) const PAYLOAD_CLEANUP_STATE_KEY: &str = "payload_cleanup_state";
pub(crate) const PAYLOAD_CLEANUP_CURSOR_KEY: &str = "payload_cleanup_cursor";
/// Store-global durable floor for device-domain commit timestamps. It intentionally lives in the
/// frozen bootstrap table so identity rotations and candidate generations share one sequence.
pub(crate) const COMMIT_TS_FLOOR_KEY: &str = "commit_ts_floor_ns";
/// Private monotonic browser-coordinator leadership fence. It is part of the first public store
/// contract and remains durable even when a runtime revision does not allocate new terms.
pub(crate) const LEADER_FENCE_KEY: &str = "leader_fence";
/// Prefix of the per-identity creation-time high-water mark, maintained on commit rather than
/// recomputed, because the `MAX(creation_time_ms)` it replaces has no leading index and degrades
/// into an `identity_key`-partition walk on every open. Suffixed with the identity key so the
/// clock domain stays per-identity exactly as the scan it replaces was.
///
/// Deliberately absent from [`bootstrap_layout_manifest`]: the manifest is frozen, so listing a key
/// changes its fingerprint and rejects every store written before this build. Lazily created
/// keys (`candidate_delete_state`, `payload_cleanup_*`) are unlisted for the same reason.
pub(crate) const CREATION_TIME_FLOOR_PREFIX: &str = "creation_time_floor_ms:";
/// Prefix of the per-identity commit-sequence high-water mark, maintained on commit rather than
/// recomputed. [`max_commit_seq`] unions four aggregates, and the `embedded_mutations` term is the
/// expensive one: that table's primary key is `(identity_key, mutation_id)`, so `commit_seq` is a
/// payload column with no index leading on it and the aggregate must visit every mutation in the
/// partition. Suffixed with the identity key so the sequence domain stays per-identity exactly as
/// the scan it replaces was, and to match the per-identity `COMMIT_SEQ_CACHE` it makes durable.
///
/// Raise-only. A commit sequence feeds ordering, so an understated mark is a correctness fault —
/// it would let a later commit claim a sequence an earlier one already holds — while an overstated
/// one only skips a number. Every transition that cannot understate therefore raises, and the one
/// transition that legitimately lowers it (`clear`, which deletes the rows in the same
/// transaction) deletes the key rather than writing a smaller value.
///
/// Deliberately absent from [`bootstrap_layout_manifest`], for the same reason
/// [`CREATION_TIME_FLOOR_PREFIX`] is: the manifest is frozen and hashed into the store contract,
/// so listing a key rejects every store written before this build.
pub(crate) const COMMIT_SEQ_HIGH_PREFIX: &str = "commit_seq_high:";

pub(crate) const CREATE_BOOTSTRAP: &str = "\
CREATE TABLE IF NOT EXISTS __embedded_bootstrap (\
key TEXT PRIMARY KEY NOT NULL,\
value BLOB NOT NULL\
)";
pub(crate) const CREATE_ORIGIN: &str = "\
CREATE TABLE IF NOT EXISTS __embedded_origin (\
generation INTEGER NOT NULL,\
identity_key TEXT NOT NULL,\
kind INTEGER NOT NULL,\
record_key BLOB NOT NULL,\
flags INTEGER NOT NULL,\
payload BLOB NOT NULL,\
payload_hash BLOB NOT NULL,\
PRIMARY KEY (generation, identity_key, kind, record_key)\
)";
pub(crate) const CREATE_ORIGIN_PAYLOAD: &str = "\
CREATE TABLE IF NOT EXISTS __embedded_origin_payload (\
hash BLOB PRIMARY KEY NOT NULL,\
bytes BLOB NOT NULL\
)";
pub(crate) const READ_BOOTSTRAP: &str = "SELECT value FROM __embedded_bootstrap WHERE key = ?";
pub(crate) const WRITE_BOOTSTRAP: &str = "\
INSERT INTO __embedded_bootstrap (key, value) VALUES (?, ?) \
ON CONFLICT(key) DO UPDATE SET value = excluded.value";
pub(crate) const DELETE_BOOTSTRAP: &str = "DELETE FROM __embedded_bootstrap WHERE key = ?";
pub(crate) const WRITE_ORIGIN: &str = "\
INSERT INTO __embedded_origin \
(generation, identity_key, kind, record_key, flags, payload, payload_hash) \
VALUES (?, ?, ?, ?, ?, ?, ?) \
ON CONFLICT(generation, identity_key, kind, record_key) DO UPDATE SET \
flags = excluded.flags, payload = excluded.payload, \
payload_hash = excluded.payload_hash";

/// Batch originated records so large pull pages do not pay one interpreter/driver crossing per
/// membership edge. Callers keep chunks bounded to stay below `SQLite`'s parameter limit.
pub(crate) fn write_origins(count: usize) -> String {
    let values = std::iter::repeat_n("(?, ?, ?, ?, ?, ?, ?)", count)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO __embedded_origin \
         (generation, identity_key, kind, record_key, flags, payload, payload_hash) \
         VALUES {values} \
         ON CONFLICT(generation, identity_key, kind, record_key) DO UPDATE SET \
         flags = excluded.flags, payload = excluded.payload, \
         payload_hash = excluded.payload_hash"
    )
}
pub(crate) const DELETE_ORIGIN: &str = "\
DELETE FROM __embedded_origin \
WHERE generation = ? AND identity_key = ? AND kind = ? AND record_key = ?";
/// Deliberately unscoped by generation. A candidate carries a copy of every source record, and a
/// deleted generation's records outlive it until its cleanup runs, so a clear that named one
/// generation would leave the identity's replay source standing in the others.
pub(crate) const CLEAR_ORIGIN: &str = "DELETE FROM __embedded_origin WHERE identity_key = ?";
pub(crate) const READ_ORIGIN: &str = "\
SELECT identity_key, kind, record_key, flags, payload, payload_hash \
FROM __embedded_origin \
WHERE generation = ? AND \
(identity_key > ? OR (identity_key = ? AND kind > ?) OR \
(identity_key = ? AND kind = ? AND record_key > ?)) \
ORDER BY identity_key, kind, record_key LIMIT ?";
pub(crate) const READ_ORIGIN_ONE: &str = "\
SELECT identity_key, kind, record_key, flags, payload, payload_hash \
FROM __embedded_origin \
WHERE generation = ? AND identity_key = ? AND kind = ? AND record_key = ?";
pub(crate) const DELETE_ORIGIN_GENERATION_PAGE: &str = "\
DELETE FROM __embedded_origin WHERE rowid IN (\
SELECT rowid FROM __embedded_origin WHERE generation = ? LIMIT 512\
)";
pub(crate) const HAS_ORIGIN_GENERATION: &str =
    "SELECT 1 FROM __embedded_origin WHERE generation = ? LIMIT 1";
pub(crate) const DELETE_ORIGIN_KIND_PAGE: &str = "\
DELETE FROM __embedded_origin WHERE rowid IN (\
SELECT rowid FROM __embedded_origin WHERE generation = ? AND kind = ? LIMIT 256\
)";
pub(crate) const HAS_ORIGIN_KIND: &str = "\
SELECT 1 FROM __embedded_origin WHERE generation = ? AND kind = ? LIMIT 1";
pub(crate) const WRITE_ORIGIN_PAYLOAD: &str = "\
INSERT INTO __embedded_origin_payload (hash, bytes) VALUES (?, ?) \
ON CONFLICT(hash) DO NOTHING";
pub(crate) const READ_ORIGIN_PAYLOAD: &str =
    "SELECT bytes FROM __embedded_origin_payload WHERE hash = ?";
pub(crate) const CREATE_ORIGIN_PAYLOAD_REACHABLE: &str = "\
CREATE TEMP TABLE IF NOT EXISTS __embedded_origin_payload_reachable (\
hash BLOB PRIMARY KEY NOT NULL\
)";
pub(crate) const CLEAR_ORIGIN_PAYLOAD_REACHABLE: &str =
    "DELETE FROM temp.__embedded_origin_payload_reachable";
pub(crate) const WRITE_ORIGIN_PAYLOAD_REACHABLE: &str = "\
INSERT INTO temp.__embedded_origin_payload_reachable (hash) VALUES (?) \
ON CONFLICT(hash) DO NOTHING";
pub(crate) const WRITE_ORIGIN_PAYLOAD_REACHABLE_SENTINEL: &str = "\
INSERT INTO temp.__embedded_origin_payload_reachable (hash) VALUES (X'') \
ON CONFLICT(hash) DO NOTHING";
pub(crate) const HAS_ORIGIN_PAYLOAD_REACHABLE_SENTINEL: &str = "\
SELECT 1 FROM temp.__embedded_origin_payload_reachable WHERE hash = X''";
pub(crate) const READ_ORIGIN_PAYLOAD_REFERENCE_PAGE: &str = "\
SELECT rowid, kind, flags, payload FROM __embedded_origin \
WHERE rowid > ? ORDER BY rowid LIMIT 512";
pub(crate) const READ_ORIGIN_PAYLOAD_REFERENCE_ONE_AT: &str = "\
SELECT rowid, kind, flags, payload FROM __embedded_origin WHERE rowid = ?";
pub(crate) const DELETE_UNREACHABLE_ORIGIN_PAYLOAD_PAGE: &str = "\
DELETE FROM __embedded_origin_payload WHERE rowid IN (\
SELECT payload.rowid FROM __embedded_origin_payload AS payload \
LEFT JOIN temp.__embedded_origin_payload_reachable AS reachable \
ON reachable.hash = payload.hash \
WHERE reachable.hash IS NULL LIMIT 512\
)";
pub(crate) const HAS_UNREACHABLE_ORIGIN_PAYLOAD: &str = "\
SELECT 1 FROM __embedded_origin_payload AS payload \
LEFT JOIN temp.__embedded_origin_payload_reachable AS reachable \
ON reachable.hash = payload.hash \
WHERE reachable.hash IS NULL LIMIT 1";

/// These tables and bootstrap meanings are frozen and append-only across generation rebuilds.
pub(crate) fn bootstrap_layout_manifest() -> Vec<String> {
    let mut manifest = vec![
        CREATE_BOOTSTRAP.to_owned(),
        CREATE_ORIGIN.to_owned(),
        CREATE_ORIGIN_PAYLOAD.to_owned(),
        "bootstrap:active_generation=published-pointer".to_owned(),
        "bootstrap:next_generation=monotonic-allocation".to_owned(),
        "bootstrap:active_contract=published-semantic-contract".to_owned(),
        "bootstrap:active_setup_hash=published-setup-plan-identity".to_owned(),
        "bootstrap:candidate_generation=unpublished-pointer".to_owned(),
        "bootstrap:candidate_source=active-generation-at-creation".to_owned(),
        "bootstrap:candidate_contract=target-semantic-contract".to_owned(),
        "bootstrap:candidate_setup_hash=target-setup-identity".to_owned(),
        "bootstrap:candidate_copy_state=origin-copy-phase".to_owned(),
        "bootstrap:candidate_materialize_state=materialization-phase".to_owned(),
        "bootstrap:candidate_setup_state=application-setup-phase".to_owned(),
        "bootstrap:candidate_finalize_state=physical-finalize-phase".to_owned(),
        "bootstrap:candidate_copy_cursor=origin-copy-cursor".to_owned(),
        "bootstrap:candidate_materialize_cursor=origin-materialize-cursor".to_owned(),
        "bootstrap:candidate_queue_policy_state=queue-policy-phase".to_owned(),
        "bootstrap:candidate_queue_policy_cursor=queue-policy-cursor".to_owned(),
        "bootstrap:deleted_generations=deferred-cleanup-set".to_owned(),
        "bootstrap:commit_ts_floor_ns=store-global-timestamp-floor".to_owned(),
    ];
    manifest.push("bootstrap:leader_fence=browser-coordinator-monotonic-fence".to_owned());
    manifest
}

/// Rebuildable, candidate-owned physical layout, realized only in an unpublished generation.
pub(crate) fn generation_contract_manifest() -> Vec<String> {
    let mut manifest = generation_layout_manifest()
        .into_iter()
        .map(|statement| generation_sql(statement, 1).into_owned())
        .collect::<Vec<_>>();
    let probe = TableDef {
        name: "contract_probe".to_owned(),
        placement: TablePlacement::Device,
        columns: vec![
            ColumnDef {
                name: "first".to_owned(),
                field: None,
            },
            ColumnDef {
                name: "second".to_owned(),
                field: Some("nested.value".to_owned()),
            },
        ],
        crdt_fields: Vec::new(),
        local_fields: Vec::new(),
        document: None,
        indexes: Vec::new(),
    };
    manifest.push(generation_sql(&create_doc_table(&probe), 1).into_owned());
    manifest.push(
        generation_sql(
            &create_doc_index(
                &probe.name,
                "contract_index",
                &["first".to_owned(), "second".to_owned()],
            )
            .expect("the canonical layout probe uses valid identifiers"),
            1,
        )
        .into_owned(),
    );
    manifest
}

/// Exact DDL executed for every new generation.
pub(crate) fn generation_layout_manifest() -> Vec<&'static str> {
    vec![
        create_commits(),
        create_meta(),
        create_mutations(),
        create_commits_mutation_index(),
        create_blobs(),
        create_revs(),
        create_dirty_heads(),
        create_dirty_heads_seq_index(),
        create_crdt_manifest(),
        create_crdt_change_versions(),
        create_crdt_refusals(),
        create_crdt_effects(),
        create_crdt_effects_cursor_index(),
        create_crdt_checkpoint(),
        create_local_fields(),
        create_projections(),
        create_projections_server_index(),
        create_memberships(),
        create_memberships_row_index(),
        create_results(),
        create_replicas(),
        create_files(),
        create_id_mappings(),
        create_id_mappings_convex_index(),
        create_id_mappings_deleted_index(),
        create_uploads(),
        create_remote(),
        create_schedules(),
        create_schedules_state_index(),
    ]
}

const COMMITS: &str = "__embedded_commits";
const META: &str = "__embedded_meta";
pub(crate) const META_TABLE: &str = META;
const MUTATIONS: &str = "__embedded_mutations";
const BLOBS: &str = "__embedded_blobs";
const REVS: &str = "__embedded_revs";
const DIRTY_HEADS: &str = "__embedded_dirty_heads";
const CRDT_MANIFEST: &str = "__embedded_crdt_manifest";
const CRDT_CHANGE_VERSIONS: &str = "__embedded_crdt_change_versions";
const CRDT_REFUSALS: &str = "__embedded_crdt_refusals";
const CRDT_EFFECTS: &str = "__embedded_crdt_effects";
const CRDT_CHECKPOINT: &str = "__embedded_crdt_checkpoint";
const LOCAL_FIELDS: &str = "__embedded_local_fields";
const REPLICAS: &str = "__embedded_replicas";
const FILES: &str = "__embedded_files";
const ID_MAPPINGS: &str = "__embedded_id_mappings";
const UPLOADS: &str = "__embedded_uploads";
const SCHEDULES: &str = "__embedded_schedules";
const REMOTE: &str = "__embedded_remote";
const PROJECTIONS: &str = "__embedded_projections";
const MEMBERSHIPS: &str = "__embedded_memberships";
const RESULTS: &str = "__embedded_results";
const ID: &str = "id";
const IDENTITY_KEY: &str = "identity_key";
const TABLE_NAME: &str = "table_name";
const CREATION_TIME: &str = "creation_time_ms";
const CREATED_TIME: &str = "created_time_ms";
const UPDATED_TIME: &str = "updated_time_ms";
const DATA: &str = "data";
const COMMIT_SEQ: &str = "commit_seq";
const SOURCE: &str = "source";
const MUTATION_ID: &str = "mutation_id";
const CHANGED_TABLES: &str = "changed_tables";
const NAME: &str = "name";
const ARGS: &str = "args";
const STATUS: &str = "status";
const RESULT: &str = "result";
const ERROR: &str = "error";
const KEY: &str = "key";
const VALUE: &str = "value";
const BYTES: &str = "bytes";
const REV_ID: &str = "rev_id";
const FRONTIER: &str = "frontier";
const SNAPSHOT: &str = "snapshot";
const REPLICA_ID: &str = "replica_id";
const ACTOR_ID: &str = "actor_id";
const DOCUMENT_ID: &str = "document_id";
const LOCAL_ID: &str = "local_id";
const CONVEX_ID: &str = "convex_id";
const STATE: &str = "state";
const SHA256: &str = "sha256";
const SIZE: &str = "size";
const CONTENT_TYPE: &str = "content_type";
const LOCAL_STORAGE_ID: &str = "local_storage_id";
const OWNER: &str = "owner";
const LEASE_UNTIL: &str = "lease_until_ms";
const JOB_ID: &str = "job_id";
const KIND: &str = "kind";
const DUE_TIME: &str = "due_time_ms";
const WATERMARK: &str = "watermark";
const CURSOR: &str = "cursor";
const EFFECT_ID: &str = "effect_id";
const INTENT_JSON: &str = "intent_json";
const APPEND_CURSOR: &str = "append_cursor";
const EPOCH: &str = "epoch";
const MANIFEST_VERSION: &str = "manifest_version";
const ACCEPTED_FRONTIER: &str = "accepted_frontier";
const ACCEPTED_CURSOR: &str = "accepted_cursor";
const CHECKPOINT_HASH: &str = "checkpoint_hash";
const CHECKPOINT_CURSOR: &str = "checkpoint_cursor";
const AFTER_IMAGE: &str = "after_image";
const ITEMS: &str = "items";
const ITEM_COUNT: &str = "item_count";
const ITEM_BYTES: &str = "item_bytes";
const RESET: &str = "reset";
const GROUP_ID: &str = "group_id";
const REJECTION_CODE: &str = "rejection_code";
const CAUSE_CODE: &str = "cause_code";
const CAUSE_MESSAGE: &str = "cause_message";
const SERVER_DOCUMENT_ID: &str = "server_document_id";
const SUBSCRIPTION: &str = "subscription";
const BASE_PROJECTION_HASH: &str = "base_projection_hash";
const PROJECTION_HASH: &str = "projection_hash";
const REV_ROOT_ID: &str = "rev_root_id";
const REV_NODE_ID: &str = "rev_node_id";
const SERVER_REV_ID: &str = "server_rev_id";
const BASE_ROOT_ID: &str = "base_root_id";
const BASE_NODE_ID: &str = "base_node_id";
const OPERATION: &str = "operation";
const PARENT: &str = "parent";
const SERVER_BASE: &str = "server_base";
const SERVER_ROW: &str = "server_row";
const LOGICAL_CLOCK: &str = "logical_clock";
const CURRENT_REV_ID: &str = "current_rev_id";
const FIRST_COMMIT_SEQ: &str = "first_commit_seq";
const UPDATED_COMMIT_SEQ: &str = "updated_commit_seq";
const FIELD: &str = "field";
const VALUE_JSON: &str = "value_json";
const IDENTITY: &str = "identity";
const FUNCTION: &str = "function";
const SCHEMA_HASH: &str = "schemahash";
const MODULE_HASH: &str = "modulehash";
const SKELETON: &str = "skeleton";
const PATHS: &str = "paths";
const SKELETON_HASH: &str = "skeletonhash";
const CLOCK: &str = "clock";
const RANGE_LOWER: &str = "range_lower";
const RANGE_UPPER: &str = "range_upper";
const RANGE_ORDER: &str = "range_order";

/// Applies the selected generation to every mutable table and index identifier.
///
/// Token-wise rewriting keeps the hundreds of statement builders generation-agnostic while
/// ensuring already-qualified identifiers and the three frozen ABI tables remain untouched.
pub(crate) fn generation_sql(input: &str, generation: i64) -> Cow<'_, str> {
    if generation <= 0 {
        return Cow::Borrowed(input);
    }
    let prefix = format!("g{generation}__");
    let mut output = String::with_capacity(input.len() + prefix.len() * 2);
    let bytes = input.as_bytes();
    let mut cursor = 0;
    let mut changed = false;
    while cursor < bytes.len() {
        if is_identifier_byte(bytes[cursor]) {
            let start = cursor;
            cursor += 1;
            while cursor < bytes.len() && is_identifier_byte(bytes[cursor]) {
                cursor += 1;
            }
            let token = &input[start..cursor];
            if let Some(table) = token.strip_prefix("sqlite_autoindex___embedded_") {
                output.push_str("sqlite_autoindex_");
                output.push_str(&prefix);
                output.push_str("embedded_");
                output.push_str(table);
                changed = true;
            } else if is_generation_scoped_identifier(token) {
                output.push_str(&prefix);
                output.push_str(token.strip_prefix("__").unwrap_or(token));
                changed = true;
            } else {
                output.push_str(token);
            }
        } else {
            output.push(bytes[cursor] as char);
            cursor += 1;
        }
    }
    if changed {
        Cow::Owned(output)
    } else {
        Cow::Borrowed(input)
    }
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_generation_scoped_identifier(token: &str) -> bool {
    if matches!(token, BOOTSTRAP | ORIGIN | ORIGIN_PAYLOAD) {
        return false;
    }
    token.starts_with("__embedded_")
        || token.starts_with("doc__")
        || token.starts_with("ix__")
        || token.starts_with("ux__embedded_")
}

pub(crate) fn generation_identifier(identifier: &str, generation: i64) -> String {
    if generation <= 0 || !is_generation_scoped_identifier(identifier) {
        identifier.to_owned()
    } else {
        format!(
            "g{generation}__{}",
            identifier.strip_prefix("__").unwrap_or(identifier)
        )
    }
}

/// The generation-scoped CRDT repository tables. Their content is copied from the source
/// generation once, and origin replay deliberately no-ops on `OriginKind::CrdtEffect`, so a
/// candidate projection reset that dropped them would lose the state irrecoverably.
pub(crate) fn crdt_repository_tables(generation: i64) -> [String; 3] {
    [
        generation_identifier(CRDT_MANIFEST, generation),
        generation_identifier(CRDT_EFFECTS, generation),
        generation_identifier(CRDT_CHECKPOINT, generation),
    ]
}

pub(crate) fn replica_table(generation: i64) -> String {
    generation_identifier(REPLICAS, generation)
}

static CREATE_COMMITS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(COMMITS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(integer_col(COMMIT_SEQ))
            .col(text_col(SOURCE))
            .col(nullable_text_col(MUTATION_ID))
            .col(text_col(CHANGED_TABLES))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(COMMIT_SEQ)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static CREATE_COMMITS_MUTATION_INDEX: LazyLock<String> = LazyLock::new(|| {
    Index::create()
        .unique()
        .if_not_exists()
        .name("ux__embedded_commits__mutation")
        .table(alias(COMMITS))
        .col(alias(IDENTITY_KEY))
        .col(alias(MUTATION_ID))
        .and_where(Expr::col(alias(MUTATION_ID)).is_not_null())
        .to_string(SqliteQueryBuilder)
});
static CREATE_META: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(META))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(KEY))
            .col(text_col(VALUE))
            .primary_key(Index::create().col(alias(IDENTITY_KEY)).col(alias(KEY)))
            .to_string(SqliteQueryBuilder),
    )
});
static READ_META: LazyLock<String> =
    LazyLock::new(|| select_where(META, [Expr::col(alias(VALUE))], [eq(IDENTITY_KEY), eq(KEY)]));
static WRITE_META: LazyLock<String> =
    LazyLock::new(|| write(META, [IDENTITY_KEY, KEY, VALUE], 3, true));
static WRITE_COMMIT: LazyLock<String> = LazyLock::new(|| {
    write(
        COMMITS,
        [
            IDENTITY_KEY,
            COMMIT_SEQ,
            SOURCE,
            MUTATION_ID,
            CHANGED_TABLES,
        ],
        5,
        false,
    )
});
static MAX_COMMIT_SEQ: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT MAX(seq) FROM (\
         SELECT COALESCE(MAX({COMMIT_SEQ}), 0) AS seq FROM {COMMITS} WHERE {IDENTITY_KEY} = ? \
         UNION ALL SELECT COALESCE(MAX({UPDATED_COMMIT_SEQ}), 0) AS seq FROM {DIRTY_HEADS} WHERE {IDENTITY_KEY} = ? \
         UNION ALL SELECT COALESCE(MAX({COMMIT_SEQ}), 0) AS seq FROM {MUTATIONS} WHERE {IDENTITY_KEY} = ? \
         UNION ALL SELECT COALESCE(MAX({COMMIT_SEQ}), 0) AS seq FROM {REMOTE} WHERE {IDENTITY_KEY} = ? \
         AND {WATERMARK} >= 'push_envelope:' AND {WATERMARK} < 'push_envelope;')"
    )
});
static COMMIT_EXISTS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        COMMITS,
        [Expr::cust("1")],
        [eq(IDENTITY_KEY), eq(COMMIT_SEQ)],
    )
});
static DIRTY_HEAD_COMMIT_EXISTS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        DIRTY_HEADS,
        [Expr::cust("1")],
        [eq(IDENTITY_KEY), eq(UPDATED_COMMIT_SEQ)],
    )
});
static MUTATION_COMMIT_EXISTS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        MUTATIONS,
        [Expr::cust("1")],
        [eq(IDENTITY_KEY), eq(COMMIT_SEQ)],
    )
});
static DELETE_COMMITS: LazyLock<String> =
    LazyLock::new(|| delete_where(COMMITS, [eq(IDENTITY_KEY), lte(COMMIT_SEQ)]));
static CLEAR_COMMITS: LazyLock<String> =
    LazyLock::new(|| delete_where(COMMITS, [eq(IDENTITY_KEY)]));

static CREATE_MUTATIONS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(MUTATIONS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(MUTATION_ID))
            .col(text_col(NAME))
            .col(text_col(ARGS))
            .col(text_col(STATUS))
            .col(nullable_text_col(RESULT))
            .col(nullable_text_col(ERROR))
            .col(nullable_integer_col(COMMIT_SEQ))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(MUTATION_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_MUTATION: LazyLock<String> = LazyLock::new(|| {
    write(
        MUTATIONS,
        [IDENTITY_KEY, MUTATION_ID, NAME, ARGS, STATUS],
        5,
        false,
    )
});
static WRITE_COMMITTED_MUTATION_OK: LazyLock<String> = LazyLock::new(|| {
    write(
        MUTATIONS,
        [
            IDENTITY_KEY,
            MUTATION_ID,
            NAME,
            ARGS,
            STATUS,
            RESULT,
            COMMIT_SEQ,
        ],
        7,
        false,
    )
});
static WRITE_FAILED_MUTATION: LazyLock<String> = LazyLock::new(|| {
    write(
        MUTATIONS,
        [
            IDENTITY_KEY,
            MUTATION_ID,
            NAME,
            ARGS,
            STATUS,
            RESULT,
            ERROR,
            COMMIT_SEQ,
        ],
        8,
        false,
    )
});
static READ_MUTATION: LazyLock<String> = LazyLock::new(|| {
    select_where(
        MUTATIONS,
        [
            Expr::col(alias(MUTATION_ID)),
            Expr::col(alias(STATUS)),
            Expr::col(alias(RESULT)),
            Expr::col(alias(ERROR)),
            Expr::col(alias(COMMIT_SEQ)),
        ],
        [eq(IDENTITY_KEY), eq(MUTATION_ID)],
    )
});
static READ_MUTATION_CALL: LazyLock<String> = LazyLock::new(|| {
    select_where(
        MUTATIONS,
        [Expr::col(alias(NAME)), Expr::col(alias(ARGS))],
        [eq(IDENTITY_KEY), eq(MUTATION_ID)],
    )
});
static FAIL_MUTATION: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    query
        .table(alias(MUTATIONS))
        .value(alias(STATUS), placeholder())
        .value(alias(ERROR), placeholder())
        .value(alias(RESULT), Expr::cust("NULL"))
        .value(alias(COMMIT_SEQ), Expr::cust("NULL"))
        .cond_where(all([eq(IDENTITY_KEY), eq(MUTATION_ID), ne(STATUS)]));
    query.build(SqliteQueryBuilder).0
});
static COMMIT_MUTATION: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    query
        .table(alias(MUTATIONS))
        .value(alias(STATUS), placeholder())
        .value(alias(RESULT), placeholder())
        .value(alias(ERROR), Expr::cust("NULL"))
        .value(alias(COMMIT_SEQ), placeholder())
        .cond_where(all([eq(IDENTITY_KEY), eq(MUTATION_ID), eq(STATUS)]));
    query.build(SqliteQueryBuilder).0
});
static DELETE_MUTATIONS: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::delete();
    query.from_table(alias(MUTATIONS)).cond_where(all([
        eq(IDENTITY_KEY),
        Expr::col(alias(COMMIT_SEQ)).is_not_null(),
        lte(COMMIT_SEQ),
    ]));
    query.build(SqliteQueryBuilder).0
});
static CLEAR_MUTATIONS: LazyLock<String> =
    LazyLock::new(|| delete_where(MUTATIONS, [eq(IDENTITY_KEY)]));

static CREATE_BLOBS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(BLOBS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(KEY))
            .col(blob_col(BYTES))
            .primary_key(Index::create().col(alias(IDENTITY_KEY)).col(alias(KEY)))
            .to_string(SqliteQueryBuilder),
    )
});
static READ_BLOB: LazyLock<String> = LazyLock::new(|| {
    select_where(
        BLOBS,
        [Expr::col(alias(BYTES))],
        [eq(IDENTITY_KEY), eq(KEY)],
    )
});
static WRITE_BLOB: LazyLock<String> =
    LazyLock::new(|| write(BLOBS, [IDENTITY_KEY, KEY, BYTES], 3, true));
static DELETE_BLOB: LazyLock<String> =
    LazyLock::new(|| delete_where(BLOBS, [eq(IDENTITY_KEY), eq(KEY)]));
static CLEAR_BLOBS: LazyLock<String> = LazyLock::new(|| delete_where(BLOBS, [eq(IDENTITY_KEY)]));

static CREATE_REVS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(REVS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(REV_ID))
            .col(blob_col(SNAPSHOT))
            .col(blob_col(FRONTIER))
            .col(text_col(STATUS))
            .col(nullable_text_col(PARENT))
            .col(nullable_text_col(SERVER_REV_ID))
            .col(nullable_text_col(REV_ROOT_ID))
            .col(nullable_text_col(REV_NODE_ID))
            .col(nullable_text_col(BASE_ROOT_ID))
            .col(nullable_text_col(BASE_NODE_ID))
            .col(integer_col(CREATED_TIME))
            .col(integer_col(UPDATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(REV_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_REV: LazyLock<String> = LazyLock::new(|| {
    write(
        REVS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            REV_ID,
            SNAPSHOT,
            FRONTIER,
            STATUS,
            PARENT,
            SERVER_REV_ID,
            REV_ROOT_ID,
            REV_NODE_ID,
            BASE_ROOT_ID,
            BASE_NODE_ID,
            CREATED_TIME,
            UPDATED_TIME,
        ],
        15,
        true,
    )
});
static READ_REV: LazyLock<String> = LazyLock::new(|| {
    select_where(
        REVS,
        [
            Expr::col(alias(TABLE_NAME)),
            Expr::col(alias(DOCUMENT_ID)),
            Expr::col(alias(REV_ID)),
            Expr::col(alias(SNAPSHOT)),
            Expr::col(alias(FRONTIER)),
            Expr::col(alias(STATUS)),
            Expr::col(alias(PARENT)),
            Expr::col(alias(SERVER_REV_ID)),
            Expr::col(alias(REV_ROOT_ID)),
            Expr::col(alias(REV_NODE_ID)),
            Expr::col(alias(BASE_ROOT_ID)),
            Expr::col(alias(BASE_NODE_ID)),
            Expr::col(alias(UPDATED_TIME)),
        ],
        [
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(DOCUMENT_ID),
            eq(REV_ID),
        ],
    )
});
static READ_DOCUMENT_REVS: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    query
        .expr(Expr::col(alias(REV_ID)))
        .expr(Expr::col(alias(SNAPSHOT)))
        .expr(Expr::col(alias(FRONTIER)))
        .expr(Expr::col(alias(STATUS)))
        .expr(Expr::col(alias(PARENT)))
        .expr(Expr::col(alias(SERVER_REV_ID)))
        .expr(Expr::col(alias(REV_ROOT_ID)))
        .expr(Expr::col(alias(REV_NODE_ID)))
        .expr(Expr::col(alias(BASE_ROOT_ID)))
        .expr(Expr::col(alias(BASE_NODE_ID)))
        .expr(Expr::col(alias(UPDATED_TIME)))
        .from(alias(REVS))
        .cond_where(all([eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)]))
        .order_by(alias(UPDATED_TIME), SqlOrder::Desc)
        .order_by(alias(REV_ID), SqlOrder::Desc);
    query.build(SqliteQueryBuilder).0
});
#[cfg(any(debug_assertions, test, feature = "testkit"))]
static READ_REV_FRONTIERS: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    query
        .expr(Expr::col(alias(TABLE_NAME)))
        .expr(Expr::col(alias(DOCUMENT_ID)))
        .expr(Expr::col(alias(REV_ID)))
        .expr(Expr::col(alias(FRONTIER)))
        .from(alias(REVS))
        .cond_where(eq(IDENTITY_KEY))
        .order_by(alias(TABLE_NAME), SqlOrder::Asc)
        .order_by(alias(DOCUMENT_ID), SqlOrder::Asc)
        .order_by(alias(REV_ID), SqlOrder::Asc);
    query.build(SqliteQueryBuilder).0
});
static DELETE_REV: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        REVS,
        [
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(DOCUMENT_ID),
            eq(REV_ID),
        ],
    )
});
static CLEAR_REVS: LazyLock<String> = LazyLock::new(|| delete_where(REVS, [eq(IDENTITY_KEY)]));

static CREATE_DIRTY_HEADS_SEQ_INDEX: LazyLock<String> = LazyLock::new(|| {
    Index::create()
        .if_not_exists()
        .name("ix__embedded_dirty_heads__seq")
        .table(alias(DIRTY_HEADS))
        .col(alias(IDENTITY_KEY))
        .col(alias(UPDATED_COMMIT_SEQ))
        .col(alias(TABLE_NAME))
        .col(alias(DOCUMENT_ID))
        .to_string(SqliteQueryBuilder)
});
static CREATE_DIRTY_HEADS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(DIRTY_HEADS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(OPERATION))
            .col(integer_col(FIRST_COMMIT_SEQ))
            .col(integer_col(UPDATED_COMMIT_SEQ))
            .col(integer_col(CREATED_TIME))
            .col(integer_col(UPDATED_TIME))
            .col(nullable_text_col(SERVER_DOCUMENT_ID))
            .col(nullable_text_col(BASE_PROJECTION_HASH))
            .col(nullable_text_col(BASE_ROOT_ID))
            .col(nullable_text_col(BASE_NODE_ID))
            .col(real_col(LOGICAL_CLOCK))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_DIRTY_HEAD_FROM_PROJECTION: LazyLock<String> = LazyLock::new(|| {
    format!(
        "INSERT INTO {DIRTY_HEADS} \
         ({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}, {OPERATION}, {FIRST_COMMIT_SEQ}, \
          {UPDATED_COMMIT_SEQ}, {CREATED_TIME}, {UPDATED_TIME}, {SERVER_DOCUMENT_ID}, \
          {BASE_PROJECTION_HASH}, {BASE_ROOT_ID}, {BASE_NODE_ID}, {LOGICAL_CLOCK}) \
         SELECT ?, ?, ?, ?, ?, ?, ?, ?, \
          projection.{SERVER_DOCUMENT_ID}, projection.{SERVER_BASE}, projection.{REV_ROOT_ID}, projection.{REV_NODE_ID}, ? \
         FROM (SELECT 1) \
         LEFT JOIN ( \
          SELECT {SERVER_DOCUMENT_ID}, {SERVER_BASE}, {REV_ROOT_ID}, {REV_NODE_ID} \
          FROM {PROJECTIONS} \
          WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? \
         ) AS projection ON 1 = 1 \
         WHERE 1 = 1 \
         ON CONFLICT({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}) DO UPDATE SET \
         {OPERATION} = excluded.{OPERATION}, \
         {UPDATED_COMMIT_SEQ} = excluded.{UPDATED_COMMIT_SEQ}, \
         {UPDATED_TIME} = excluded.{UPDATED_TIME}, \
         {SERVER_DOCUMENT_ID} = excluded.{SERVER_DOCUMENT_ID}, \
         {BASE_PROJECTION_HASH} = excluded.{BASE_PROJECTION_HASH}, \
         {BASE_ROOT_ID} = excluded.{BASE_ROOT_ID}, \
         {BASE_NODE_ID} = excluded.{BASE_NODE_ID}, \
         {LOGICAL_CLOCK} = excluded.{LOGICAL_CLOCK}"
    )
});
static WRITE_DIRTY_HEAD_FRESH: LazyLock<String> = LazyLock::new(|| {
    format!(
        "INSERT INTO {DIRTY_HEADS} \
         ({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}, {OPERATION}, {FIRST_COMMIT_SEQ}, \
          {UPDATED_COMMIT_SEQ}, {CREATED_TIME}, {UPDATED_TIME}, {LOGICAL_CLOCK}) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}) DO UPDATE SET \
         {OPERATION} = excluded.{OPERATION}, \
         {UPDATED_COMMIT_SEQ} = excluded.{UPDATED_COMMIT_SEQ}, \
         {UPDATED_TIME} = excluded.{UPDATED_TIME}, \
         {LOGICAL_CLOCK} = excluded.{LOGICAL_CLOCK}"
    )
});
static READ_DIRTY_HEADS: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    query
        .expr(Expr::col(alias(TABLE_NAME)))
        .expr(Expr::col(alias(DOCUMENT_ID)))
        .expr(Expr::col(alias(OPERATION)))
        .expr(Expr::col(alias(FIRST_COMMIT_SEQ)))
        .expr(Expr::col(alias(UPDATED_COMMIT_SEQ)))
        .expr(Expr::col(alias(CREATED_TIME)))
        .expr(Expr::col(alias(UPDATED_TIME)))
        .expr(Expr::col(alias(SERVER_DOCUMENT_ID)))
        .expr(Expr::col(alias(BASE_PROJECTION_HASH)))
        .expr(Expr::col(alias(BASE_ROOT_ID)))
        .expr(Expr::col(alias(BASE_NODE_ID)))
        .expr(Expr::col(alias(LOGICAL_CLOCK)))
        .from(alias(DIRTY_HEADS))
        .cond_where(eq(IDENTITY_KEY))
        .order_by(alias(UPDATED_COMMIT_SEQ), SqlOrder::Asc)
        .order_by(alias(TABLE_NAME), SqlOrder::Asc)
        .order_by(alias(DOCUMENT_ID), SqlOrder::Asc);
    query.build(SqliteQueryBuilder).0
});
static READ_DIRTY_HEAD: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    query
        .expr(Expr::col(alias(TABLE_NAME)))
        .expr(Expr::col(alias(DOCUMENT_ID)))
        .expr(Expr::col(alias(OPERATION)))
        .expr(Expr::col(alias(FIRST_COMMIT_SEQ)))
        .expr(Expr::col(alias(UPDATED_COMMIT_SEQ)))
        .expr(Expr::col(alias(CREATED_TIME)))
        .expr(Expr::col(alias(UPDATED_TIME)))
        .expr(Expr::col(alias(SERVER_DOCUMENT_ID)))
        .expr(Expr::col(alias(BASE_PROJECTION_HASH)))
        .expr(Expr::col(alias(BASE_ROOT_ID)))
        .expr(Expr::col(alias(BASE_NODE_ID)))
        .expr(Expr::col(alias(LOGICAL_CLOCK)))
        .from(alias(DIRTY_HEADS))
        .cond_where(eq(IDENTITY_KEY))
        .cond_where(eq(TABLE_NAME))
        .cond_where(eq(DOCUMENT_ID));
    query.build(SqliteQueryBuilder).0
});

static DIRTY_HEAD_EXISTS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        DIRTY_HEADS,
        [Expr::cust("1")],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
    )
});
/// Identity-scoped existence probe for the dirty-head set. Carries no `ORDER BY`, so the planner
/// seeks the identity prefix instead of materializing and sorting every dirty head; the caller stops
/// after the first row, which is why no `LIMIT` is needed. A `LIMIT` in the
/// [`placeholder_limit_sql`] shape would be worse than redundant: this probe binds one value, so the
/// limit placeholder stays NULL and turso's `MustBeInt` fails the probe itself with
/// `Constraint("datatype mismatch")` — see
/// `tests/envelope.rs::a_dirty_head_probe_leaves_the_pinned_doc_read_that_follows_it_bound_correctly`.
static DIRTY_HEADS_HAS: LazyLock<String> =
    LazyLock::new(|| select_where(DIRTY_HEADS, [Expr::cust("1")], [eq(IDENTITY_KEY)]));
static DELETE_DIRTY_HEAD: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        DIRTY_HEADS,
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
    )
});
static CLEAR_DIRTY_HEADS: LazyLock<String> =
    LazyLock::new(|| delete_where(DIRTY_HEADS, [eq(IDENTITY_KEY)]));

static CREATE_LOCAL_FIELDS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(LOCAL_FIELDS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(text_col(VALUE_JSON))
            .col(real_col(LOGICAL_CLOCK))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static READ_LOCAL_FIELDS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        LOCAL_FIELDS,
        [Expr::col(alias(FIELD)), Expr::col(alias(VALUE_JSON))],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
    )
});
static WRITE_LOCAL_FIELD: LazyLock<String> = LazyLock::new(|| {
    write(
        LOCAL_FIELDS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            VALUE_JSON,
            LOGICAL_CLOCK,
        ],
        6,
        true,
    )
});
static DELETE_LOCAL_FIELD: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        LOCAL_FIELDS,
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID), eq(FIELD)],
    )
});
static DELETE_LOCAL_FIELDS_ROW: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        LOCAL_FIELDS,
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
    )
});
static CLEAR_LOCAL_FIELDS: LazyLock<String> =
    LazyLock::new(|| delete_where(LOCAL_FIELDS, [eq(IDENTITY_KEY)]));
static REKEY_LOCAL_FIELDS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "INSERT OR IGNORE INTO {LOCAL_FIELDS} ({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {VALUE_JSON}, {LOGICAL_CLOCK}) \
         SELECT {IDENTITY_KEY}, {TABLE_NAME}, ?, {FIELD}, {VALUE_JSON}, {LOGICAL_CLOCK} FROM {LOCAL_FIELDS} \
         WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ?"
    )
});
static CREATE_CRDT_MANIFEST: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(CRDT_MANIFEST))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(text_col(KIND))
            .col(integer_col(EPOCH))
            .col(integer_col(MANIFEST_VERSION))
            .col(blob_col(FRONTIER))
            .col(blob_col(ACCEPTED_FRONTIER))
            .col(text_col(ACCEPTED_CURSOR).null())
            .col(text_col(CHECKPOINT_HASH).null())
            .col(text_col(CHECKPOINT_CURSOR).null())
            .col(integer_col(UPDATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_CRDT_MANIFEST: LazyLock<String> = LazyLock::new(|| {
    write(
        CRDT_MANIFEST,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            KIND,
            EPOCH,
            MANIFEST_VERSION,
            FRONTIER,
            ACCEPTED_FRONTIER,
            ACCEPTED_CURSOR,
            CHECKPOINT_HASH,
            CHECKPOINT_CURSOR,
            UPDATED_TIME,
        ],
        13,
        true,
    )
});
static READ_CRDT_MANIFEST: LazyLock<String> = LazyLock::new(|| {
    select_where(
        CRDT_MANIFEST,
        [
            Expr::col(alias(KIND)),
            Expr::col(alias(EPOCH)),
            Expr::col(alias(MANIFEST_VERSION)),
            Expr::col(alias(FRONTIER)),
            Expr::col(alias(ACCEPTED_FRONTIER)),
            Expr::col(alias(ACCEPTED_CURSOR)),
            Expr::col(alias(CHECKPOINT_HASH)),
            Expr::col(alias(CHECKPOINT_CURSOR)),
        ],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID), eq(FIELD)],
    )
});
static READ_CRDT_MANIFESTS_AFTER: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {KIND}, {EPOCH}, {MANIFEST_VERSION}, {FRONTIER}, {ACCEPTED_FRONTIER}, {ACCEPTED_CURSOR}, {CHECKPOINT_HASH}, {CHECKPOINT_CURSOR} \
         FROM {CRDT_MANIFEST} WHERE {IDENTITY_KEY} = ? AND ({TABLE_NAME} > ? OR ({TABLE_NAME} = ? AND ({DOCUMENT_ID} > ? OR ({DOCUMENT_ID} = ? AND {FIELD} > ?)))) \
         ORDER BY {TABLE_NAME}, {DOCUMENT_ID}, {FIELD} LIMIT ?"
    )
});
static DELETE_CRDT_MANIFEST: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        CRDT_MANIFEST,
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID), eq(FIELD)],
    )
});
static CLEAR_CRDT_MANIFEST: LazyLock<String> =
    LazyLock::new(|| delete_where(CRDT_MANIFEST, [eq(IDENTITY_KEY)]));

static CREATE_CRDT_CHANGE_VERSIONS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(CRDT_CHANGE_VERSIONS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(text_col(KIND))
            .col(integer_col(EPOCH))
            .col(integer_col(MANIFEST_VERSION))
            .col(blob_col(AFTER_IMAGE).null())
            .col(blob_col(ITEMS))
            .col(integer_col(ITEM_COUNT))
            .col(integer_col(ITEM_BYTES))
            .col(integer_col(RESET))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD))
                    .col(alias(MANIFEST_VERSION)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_CRDT_CHANGE_VERSION: LazyLock<String> = LazyLock::new(|| {
    write(
        CRDT_CHANGE_VERSIONS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            KIND,
            EPOCH,
            MANIFEST_VERSION,
            AFTER_IMAGE,
            ITEMS,
            ITEM_COUNT,
            ITEM_BYTES,
            RESET,
        ],
        12,
        false,
    )
});
static WRITE_CRDT_CHANGE_AFTER_IMAGE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "UPDATE {CRDT_CHANGE_VERSIONS} SET {AFTER_IMAGE} = ? \
         WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {MANIFEST_VERSION} = ?"
    )
});
static READ_CRDT_CHANGE_BASELINE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT 1 FROM {CRDT_CHANGE_VERSIONS} \
         WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? \
         AND {AFTER_IMAGE} IS NOT NULL LIMIT 1"
    )
});
static READ_CRDT_CHANGE_VERSIONS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {KIND}, {EPOCH}, {MANIFEST_VERSION}, {AFTER_IMAGE}, {ITEMS}, {ITEM_COUNT}, {ITEM_BYTES}, {RESET} \
         FROM {CRDT_CHANGE_VERSIONS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {MANIFEST_VERSION} >= ? \
         ORDER BY {MANIFEST_VERSION} LIMIT ?"
    )
});
static DELETE_CRDT_CHANGE_VERSIONS_BEFORE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "DELETE FROM {CRDT_CHANGE_VERSIONS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {MANIFEST_VERSION} < ?"
    )
});
static CLEAR_CRDT_CHANGE_VERSIONS: LazyLock<String> =
    LazyLock::new(|| delete_where(CRDT_CHANGE_VERSIONS, [eq(IDENTITY_KEY)]));

static CREATE_CRDT_REFUSALS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(CRDT_REFUSALS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(integer_col(EPOCH))
            .col(blob_col(GROUP_ID))
            .col(text_col(EFFECT_ID))
            .col(text_col(REJECTION_CODE))
            .col(nullable_text_col(CAUSE_CODE))
            .col(text_col(CAUSE_MESSAGE))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD))
                    .col(alias(EPOCH))
                    .col(alias(GROUP_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_CRDT_REFUSAL: LazyLock<String> = LazyLock::new(|| {
    write(
        CRDT_REFUSALS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            EPOCH,
            GROUP_ID,
            EFFECT_ID,
            REJECTION_CODE,
            CAUSE_CODE,
            CAUSE_MESSAGE,
        ],
        10,
        true,
    )
});
static READ_CRDT_REFUSALS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {GROUP_ID}, {EFFECT_ID}, {REJECTION_CODE}, {CAUSE_CODE}, {CAUSE_MESSAGE} FROM {CRDT_REFUSALS} \
         WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? \
         ORDER BY {GROUP_ID} DESC"
    )
});
static COUNT_CRDT_REFUSALS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        CRDT_REFUSALS,
        [Expr::col(Asterisk).count()],
        [
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(DOCUMENT_ID),
            eq(FIELD),
            eq(EPOCH),
        ],
    )
});
static DELETE_CRDT_REFUSAL: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        CRDT_REFUSALS,
        [
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(DOCUMENT_ID),
            eq(FIELD),
            eq(EPOCH),
            eq(GROUP_ID),
        ],
    )
});
static DELETE_CRDT_EFFECT: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        CRDT_EFFECTS,
        [
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(DOCUMENT_ID),
            eq(FIELD),
            eq(EPOCH),
            eq(EFFECT_ID),
        ],
    )
});
static CLEAR_CRDT_REFUSALS: LazyLock<String> =
    LazyLock::new(|| delete_where(CRDT_REFUSALS, [eq(IDENTITY_KEY)]));

static CREATE_CRDT_EFFECTS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(CRDT_EFFECTS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(integer_col(EPOCH))
            .col(text_col(EFFECT_ID))
            .col(text_col(ACTOR_ID).null())
            .col(text_col(KIND))
            .col(text_col(SHA256))
            .col(text_col(INTENT_JSON).null())
            .col(text_col(STATUS))
            .col(text_col(APPEND_CURSOR).null())
            .col(blob_col(BYTES))
            .col(integer_col(CREATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD))
                    .col(alias(EPOCH))
                    .col(alias(EFFECT_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static CREATE_CRDT_EFFECTS_CURSOR_INDEX: LazyLock<String> = LazyLock::new(|| {
    Index::create()
        .if_not_exists()
        .name("__embedded_crdt_effects_cursor")
        .table(alias(CRDT_EFFECTS))
        .col(alias(IDENTITY_KEY))
        .col(alias(TABLE_NAME))
        .col(alias(DOCUMENT_ID))
        .col(alias(FIELD))
        .col(alias(EPOCH))
        .col(alias(APPEND_CURSOR))
        .to_string(SqliteQueryBuilder)
});
static WRITE_CRDT_EFFECT: LazyLock<String> = LazyLock::new(|| {
    write(
        CRDT_EFFECTS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            EPOCH,
            EFFECT_ID,
            ACTOR_ID,
            KIND,
            SHA256,
            INTENT_JSON,
            STATUS,
            APPEND_CURSOR,
            BYTES,
            CREATED_TIME,
        ],
        14,
        false,
    )
});
static READ_CRDT_EFFECTS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {EFFECT_ID}, {ACTOR_ID}, {KIND}, {SHA256}, {INTENT_JSON}, {STATUS}, {APPEND_CURSOR}, {BYTES}, {CREATED_TIME} \
         FROM {CRDT_EFFECTS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? \
         AND ({CREATED_TIME} > ? OR ({CREATED_TIME} = ? AND {EFFECT_ID} > ?)) \
         ORDER BY {CREATED_TIME}, {EFFECT_ID} LIMIT ?"
    )
});
static READ_CRDT_EFFECT_BY_ID: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {EFFECT_ID}, {ACTOR_ID}, {KIND}, {SHA256}, {INTENT_JSON}, {STATUS}, {APPEND_CURSOR}, {BYTES}, {CREATED_TIME} \
         FROM {CRDT_EFFECTS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? AND {EFFECT_ID} = ?"
    )
});
static READ_CRDT_EFFECTS_AFTER_GLOBAL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {EPOCH}, {EFFECT_ID}, {ACTOR_ID}, {KIND}, {SHA256}, {INTENT_JSON}, {STATUS}, {APPEND_CURSOR}, {BYTES}, {CREATED_TIME} \
         FROM {CRDT_EFFECTS} WHERE {IDENTITY_KEY} = ? AND ({TABLE_NAME} > ? OR ({TABLE_NAME} = ? AND ({DOCUMENT_ID} > ? OR ({DOCUMENT_ID} = ? AND ({FIELD} > ? OR ({FIELD} = ? AND ({EPOCH} > ? OR ({EPOCH} = ? AND {EFFECT_ID} > ?)))))))) \
         ORDER BY {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {EPOCH}, {EFFECT_ID} LIMIT ?"
    )
});
static HAS_CRDT_PENDING: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT 1 FROM {CRDT_EFFECTS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? AND {STATUS} = 'pending' LIMIT 1"
    )
});
static SETTLE_CRDT_EFFECT: LazyLock<String> = LazyLock::new(|| {
    format!(
        "UPDATE {CRDT_EFFECTS} SET {STATUS} = ?, {APPEND_CURSOR} = ? WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? AND {EFFECT_ID} = ? AND {STATUS} = 'pending'"
    )
});
static REJECT_CRDT_EFFECT: LazyLock<String> = LazyLock::new(|| {
    format!(
        "UPDATE {CRDT_EFFECTS} SET {STATUS} = 'rejected' WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? AND {EFFECT_ID} = ? AND {STATUS} = 'pending'"
    )
});
static CLEAR_CRDT_EFFECTS: LazyLock<String> =
    LazyLock::new(|| delete_where(CRDT_EFFECTS, [eq(IDENTITY_KEY)]));

static CREATE_CRDT_CHECKPOINT: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(CRDT_CHECKPOINT))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(integer_col(EPOCH))
            .col(text_col(KIND))
            .col(text_col(SHA256))
            .col(text_col(APPEND_CURSOR).null())
            .col(blob_col(BYTES))
            .col(integer_col(CREATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD))
                    .col(alias(EPOCH)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_CRDT_CHECKPOINT: LazyLock<String> = LazyLock::new(|| {
    write(
        CRDT_CHECKPOINT,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            EPOCH,
            KIND,
            SHA256,
            APPEND_CURSOR,
            BYTES,
            CREATED_TIME,
        ],
        10,
        true,
    )
});
static READ_CRDT_CHECKPOINT: LazyLock<String> = LazyLock::new(|| {
    select_where(
        CRDT_CHECKPOINT,
        [
            Expr::col(alias(KIND)),
            Expr::col(alias(SHA256)),
            Expr::col(alias(APPEND_CURSOR)),
            Expr::col(alias(BYTES)),
            Expr::col(alias(CREATED_TIME)),
        ],
        [
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(DOCUMENT_ID),
            eq(FIELD),
            eq(EPOCH),
        ],
    )
});
static READ_CRDT_CHECKPOINTS_AFTER: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {EPOCH}, {KIND}, {SHA256}, {APPEND_CURSOR}, {BYTES}, {CREATED_TIME} \
         FROM {CRDT_CHECKPOINT} WHERE {IDENTITY_KEY} = ? AND ({TABLE_NAME} > ? OR ({TABLE_NAME} = ? AND ({DOCUMENT_ID} > ? OR ({DOCUMENT_ID} = ? AND ({FIELD} > ? OR ({FIELD} = ? AND {EPOCH} > ?)))))) \
         ORDER BY {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {EPOCH} LIMIT ?"
    )
});
static CLEAR_CRDT_CHECKPOINT: LazyLock<String> =
    LazyLock::new(|| delete_where(CRDT_CHECKPOINT, [eq(IDENTITY_KEY)]));

static CREATE_PROJECTIONS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(PROJECTIONS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(CURRENT_REV_ID))
            .col(text_col(SERVER_DOCUMENT_ID))
            .col(text_col(PROJECTION_HASH))
            .col(nullable_text_col(REV_ROOT_ID))
            .col(nullable_text_col(REV_NODE_ID))
            .col(nullable_text_col(SERVER_BASE))
            .col(nullable_text_col(SERVER_ROW))
            .col(integer_col(UPDATED_TIME))
            .col(real_col(LOGICAL_CLOCK))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static CREATE_PROJECTIONS_SERVER_INDEX: LazyLock<String> = LazyLock::new(|| {
    Index::create()
        .if_not_exists()
        .name("idx__embedded_projections__server")
        .table(alias(PROJECTIONS))
        .col(alias(IDENTITY_KEY))
        .col(alias(TABLE_NAME))
        .col(alias(SERVER_DOCUMENT_ID))
        .to_string(SqliteQueryBuilder)
});
static WRITE_PROJECTION: LazyLock<String> = LazyLock::new(|| {
    write(
        PROJECTIONS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            CURRENT_REV_ID,
            SERVER_DOCUMENT_ID,
            PROJECTION_HASH,
            REV_ROOT_ID,
            REV_NODE_ID,
            SERVER_BASE,
            SERVER_ROW,
            UPDATED_TIME,
            LOGICAL_CLOCK,
        ],
        12,
        true,
    )
});
static READ_PROJECTION: LazyLock<String> = LazyLock::new(|| {
    pin_pk_autoindex(
        &select_where(
            PROJECTIONS,
            [
                Expr::col(alias(CURRENT_REV_ID)),
                Expr::col(alias(SERVER_DOCUMENT_ID)),
                Expr::col(alias(PROJECTION_HASH)),
                Expr::col(alias(REV_ROOT_ID)),
                Expr::col(alias(REV_NODE_ID)),
                Expr::col(alias(SERVER_BASE)),
                Expr::col(alias(SERVER_ROW)),
                Expr::col(alias(UPDATED_TIME)),
                Expr::col(alias(LOGICAL_CLOCK)),
            ],
            [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
        ),
        PROJECTIONS,
    )
});
static DELETE_PROJECTION_ROW: LazyLock<String> = LazyLock::new(|| {
    pin_pk_autoindex(
        &delete_where(
            PROJECTIONS,
            [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
        ),
        PROJECTIONS,
    )
});
static CLEAR_PROJECTIONS: LazyLock<String> =
    LazyLock::new(|| delete_where(PROJECTIONS, [eq(IDENTITY_KEY)]));

static CREATE_MEMBERSHIPS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(MEMBERSHIPS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(SUBSCRIPTION))
            .col(text_col(TABLE_NAME))
            .col(text_col(SERVER_DOCUMENT_ID))
            .col(nullable_text_col(RANGE_LOWER))
            .col(nullable_text_col(RANGE_UPPER))
            .col(nullable_text_col(RANGE_ORDER))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(SUBSCRIPTION))
                    .col(alias(TABLE_NAME))
                    .col(alias(SERVER_DOCUMENT_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static CREATE_MEMBERSHIPS_ROW_INDEX: LazyLock<String> = LazyLock::new(|| {
    Index::create()
        .if_not_exists()
        .name("idx__embedded_memberships__row")
        .table(alias(MEMBERSHIPS))
        .col(alias(IDENTITY_KEY))
        .col(alias(TABLE_NAME))
        .col(alias(SERVER_DOCUMENT_ID))
        .to_string(SqliteQueryBuilder)
});
static READ_MEMBERSHIP: LazyLock<String> = LazyLock::new(|| {
    select_where(
        MEMBERSHIPS,
        [
            Expr::col(alias(TABLE_NAME)),
            Expr::col(alias(SERVER_DOCUMENT_ID)),
        ],
        [eq(IDENTITY_KEY), eq(SUBSCRIPTION)],
    )
});
static READ_SUBSCRIPTIONS: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    query
        .distinct()
        .column(alias(SUBSCRIPTION))
        .from(alias(MEMBERSHIPS))
        .cond_where(eq(IDENTITY_KEY));
    query.build(SqliteQueryBuilder).0
});
static WRITE_MEMBERSHIP: LazyLock<String> = LazyLock::new(|| {
    write(
        MEMBERSHIPS,
        [
            IDENTITY_KEY,
            SUBSCRIPTION,
            TABLE_NAME,
            SERVER_DOCUMENT_ID,
            RANGE_LOWER,
            RANGE_UPPER,
            RANGE_ORDER,
        ],
        7,
        true,
    )
});
static READ_MEMBERSHIP_RANGE: LazyLock<String> = LazyLock::new(|| {
    select_where(
        MEMBERSHIPS,
        [
            Expr::col(alias(RANGE_LOWER)),
            Expr::col(alias(RANGE_UPPER)),
            Expr::col(alias(RANGE_ORDER)),
        ],
        [eq(IDENTITY_KEY), eq(SUBSCRIPTION)],
    )
});
static DELETE_SUBSCRIPTION_MEMBERSHIP: LazyLock<String> =
    LazyLock::new(|| delete_where(MEMBERSHIPS, [eq(IDENTITY_KEY), eq(SUBSCRIPTION)]));
static CLEAR_MEMBERSHIPS: LazyLock<String> =
    LazyLock::new(|| delete_where(MEMBERSHIPS, [eq(IDENTITY_KEY)]));
static MEMBERSHIP_HAS_ROW: LazyLock<String> = LazyLock::new(|| {
    select_where(
        MEMBERSHIPS,
        [Expr::cust("1")],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(SERVER_DOCUMENT_ID)],
    )
});
static READ_MEMBERSHIP_SUBSCRIPTIONS_FOR_ROW: LazyLock<String> = LazyLock::new(|| {
    select_where(
        MEMBERSHIPS,
        [Expr::col(alias(SUBSCRIPTION))],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(SERVER_DOCUMENT_ID)],
    )
});
static READ_PROJECTION_BY_SERVER: LazyLock<String> = LazyLock::new(|| {
    select_where(
        PROJECTIONS,
        [Expr::col(alias(DOCUMENT_ID))],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(SERVER_DOCUMENT_ID)],
    )
});
static READ_PROJECTION_HEAD_BY_SERVER: LazyLock<String> = LazyLock::new(|| {
    select_where(
        PROJECTIONS,
        [
            Expr::col(alias(DOCUMENT_ID)),
            Expr::col(alias(CURRENT_REV_ID)),
            Expr::col(alias(PROJECTION_HASH)),
            Expr::col(alias(REV_ROOT_ID)),
            Expr::col(alias(REV_NODE_ID)),
            Expr::col(alias(SERVER_BASE)),
            Expr::col(alias(SERVER_ROW)),
            Expr::col(alias(UPDATED_TIME)),
            Expr::col(alias(LOGICAL_CLOCK)),
        ],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(SERVER_DOCUMENT_ID)],
    )
});

static CREATE_RESULTS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(RESULTS))
            .if_not_exists()
            .col(text_col(KEY))
            .col(text_col(FUNCTION))
            .col(text_col(ARGS))
            .col(text_col(IDENTITY))
            .col(text_col(SCHEMA_HASH))
            .col(text_col(MODULE_HASH))
            .col(blob_col(SKELETON))
            .col(blob_col(PATHS))
            .col(text_col(SKELETON_HASH))
            .col(real_col(CLOCK))
            .primary_key(Index::create().col(alias(KEY)))
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_RESULT: LazyLock<String> = LazyLock::new(|| {
    write(
        RESULTS,
        [
            KEY,
            FUNCTION,
            ARGS,
            IDENTITY,
            SCHEMA_HASH,
            MODULE_HASH,
            SKELETON,
            PATHS,
            SKELETON_HASH,
            CLOCK,
        ],
        10,
        true,
    )
});
static READ_RESULT: LazyLock<String> = LazyLock::new(|| {
    select_where(
        RESULTS,
        [
            Expr::col(alias(FUNCTION)),
            Expr::col(alias(ARGS)),
            Expr::col(alias(SCHEMA_HASH)),
            Expr::col(alias(MODULE_HASH)),
            Expr::col(alias(SKELETON)),
            Expr::col(alias(PATHS)),
            Expr::col(alias(SKELETON_HASH)),
            Expr::col(alias(CLOCK)),
        ],
        [eq(KEY)],
    )
});
static READ_RESULT_WRITE_GATE: LazyLock<String> = LazyLock::new(|| {
    select_where(
        RESULTS,
        [Expr::col(alias(SKELETON_HASH)), Expr::col(alias(PATHS))],
        [eq(KEY)],
    )
});
static READ_RESULT_PATHS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        RESULTS,
        [Expr::col(alias(KEY)), Expr::col(alias(PATHS))],
        [eq(IDENTITY)],
    )
});
static READ_RESULT_STALE: LazyLock<String> = LazyLock::new(|| {
    select_where(
        RESULTS,
        [
            Expr::col(alias(KEY)),
            Expr::col(alias(SCHEMA_HASH)),
            Expr::col(alias(MODULE_HASH)),
        ],
        [eq(IDENTITY)],
    )
});
static DELETE_RESULT: LazyLock<String> = LazyLock::new(|| delete_where(RESULTS, [eq(KEY)]));
// `RESULTS` spells its identity column `identity`, not `identity_key`, and holds the same value.
static CLEAR_RESULTS: LazyLock<String> = LazyLock::new(|| delete_where(RESULTS, [eq(IDENTITY)]));

static CREATE_REPLICAS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(REPLICAS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(blob_col(REPLICA_ID))
            .primary_key(Index::create().col(alias(IDENTITY_KEY)))
            .to_string(SqliteQueryBuilder),
    )
});
static READ_REPLICA: LazyLock<String> =
    LazyLock::new(|| select_where(REPLICAS, [Expr::col(alias(REPLICA_ID))], [eq(IDENTITY_KEY)]));
static READ_REPLICAS_AFTER: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {IDENTITY_KEY}, {REPLICA_ID} FROM {REPLICAS} \
         WHERE {IDENTITY_KEY} > ? ORDER BY {IDENTITY_KEY} LIMIT ?"
    )
});
static WRITE_REPLICA: LazyLock<String> =
    LazyLock::new(|| write(REPLICAS, [IDENTITY_KEY, REPLICA_ID], 2, true));
static CLEAR_REPLICAS: LazyLock<String> =
    LazyLock::new(|| delete_where(REPLICAS, [eq(IDENTITY_KEY)]));

static CREATE_ID_MAPPINGS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(ID_MAPPINGS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(LOCAL_ID))
            .col(nullable_text_col(CONVEX_ID))
            .col(text_col(STATE))
            .col(integer_col(CREATED_TIME))
            .col(integer_col(UPDATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(LOCAL_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static CREATE_ID_MAPPINGS_CONVEX_INDEX: LazyLock<String> = LazyLock::new(|| {
    Index::create()
        .unique()
        .if_not_exists()
        .name("ux__embedded_id_mappings__convex")
        .table(alias(ID_MAPPINGS))
        .col(alias(IDENTITY_KEY))
        .col(alias(TABLE_NAME))
        .col(alias(CONVEX_ID))
        .and_where(
            all([
                Expr::col(alias(CONVEX_ID)).is_not_null(),
                Expr::col(alias(STATE)).ne("deleted"),
            ])
            .into(),
        )
        .to_string(SqliteQueryBuilder)
});
static CREATE_ID_MAPPINGS_DELETED_INDEX: LazyLock<String> = LazyLock::new(|| {
    Index::create()
        .if_not_exists()
        .name("ix__embedded_id_mappings__convex_deleted")
        .table(alias(ID_MAPPINGS))
        .col(alias(IDENTITY_KEY))
        .col(alias(TABLE_NAME))
        .col(alias(CONVEX_ID))
        .and_where(
            all([
                Expr::col(alias(CONVEX_ID)).is_not_null(),
                Expr::col(alias(STATE)).eq("deleted"),
            ])
            .into(),
        )
        .to_string(SqliteQueryBuilder)
});
static READ_DELETED_ID_MAPPINGS_BY_CONVEX_ID: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    query
        .expr(Expr::col(alias(TABLE_NAME)))
        .expr(Expr::col(alias(LOCAL_ID)))
        .expr(Expr::col(alias(CONVEX_ID)))
        .expr(Expr::col(alias(STATE)))
        .expr(Expr::col(alias(CREATED_TIME)))
        .expr(Expr::col(alias(UPDATED_TIME)))
        .from(alias(ID_MAPPINGS))
        .cond_where(all([
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(CONVEX_ID),
            Expr::col(alias(CONVEX_ID)).is_not_null(),
            Expr::cust("\"state\" = 'deleted'"),
        ]))
        .order_by(alias(CREATED_TIME), SqlOrder::Asc)
        .order_by(alias(LOCAL_ID), SqlOrder::Asc);
    pin_index(
        &query.build(SqliteQueryBuilder).0,
        ID_MAPPINGS,
        "ix__embedded_id_mappings__convex_deleted",
    )
});
static WRITE_ID_MAPPING: LazyLock<String> = LazyLock::new(|| {
    write(
        ID_MAPPINGS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            LOCAL_ID,
            CONVEX_ID,
            STATE,
            CREATED_TIME,
            UPDATED_TIME,
        ],
        7,
        true,
    )
});
static READ_ID_MAPPING: LazyLock<String> = LazyLock::new(|| {
    select_where(
        ID_MAPPINGS,
        [
            Expr::col(alias(TABLE_NAME)),
            Expr::col(alias(LOCAL_ID)),
            Expr::col(alias(CONVEX_ID)),
            Expr::col(alias(STATE)),
            Expr::col(alias(CREATED_TIME)),
            Expr::col(alias(UPDATED_TIME)),
        ],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(LOCAL_ID)],
    )
});
static READ_ID_MAPPINGS: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    query
        .expr(Expr::col(alias(TABLE_NAME)))
        .expr(Expr::col(alias(LOCAL_ID)))
        .expr(Expr::col(alias(CONVEX_ID)))
        .expr(Expr::col(alias(STATE)))
        .expr(Expr::col(alias(CREATED_TIME)))
        .expr(Expr::col(alias(UPDATED_TIME)))
        .from(alias(ID_MAPPINGS))
        .cond_where(all([eq(IDENTITY_KEY), eq(TABLE_NAME)]))
        .order_by(alias(CREATED_TIME), SqlOrder::Asc)
        .order_by(alias(LOCAL_ID), SqlOrder::Asc);
    query.build(SqliteQueryBuilder).0
});
static READ_ID_MAPPING_BY_CONVEX_ID: LazyLock<String> = LazyLock::new(|| {
    select_where(
        ID_MAPPINGS,
        [
            Expr::col(alias(TABLE_NAME)),
            Expr::col(alias(LOCAL_ID)),
            Expr::col(alias(CONVEX_ID)),
            Expr::col(alias(STATE)),
            Expr::col(alias(CREATED_TIME)),
            Expr::col(alias(UPDATED_TIME)),
        ],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(CONVEX_ID), ne(STATE)],
    )
});
static DELETE_ID_MAPPING: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        ID_MAPPINGS,
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(LOCAL_ID)],
    )
});
static CLEAR_ID_MAPPINGS: LazyLock<String> =
    LazyLock::new(|| delete_where(ID_MAPPINGS, [eq(IDENTITY_KEY)]));

static CREATE_FILES: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(FILES))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(LOCAL_STORAGE_ID))
            .col(text_col(SHA256))
            .col(integer_col(SIZE))
            .col(nullable_text_col(CONTENT_TYPE))
            .col(nullable_text_col(SOURCE))
            .col(integer_col(CREATED_TIME))
            .col(integer_col(UPDATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(LOCAL_STORAGE_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_FILE: LazyLock<String> = LazyLock::new(|| {
    write(
        FILES,
        [
            IDENTITY_KEY,
            LOCAL_STORAGE_ID,
            SHA256,
            SIZE,
            CONTENT_TYPE,
            SOURCE,
            CREATED_TIME,
            UPDATED_TIME,
        ],
        8,
        true,
    )
});
static READ_FILE: LazyLock<String> = LazyLock::new(|| {
    select_where(
        FILES,
        [
            Expr::col(alias(LOCAL_STORAGE_ID)),
            Expr::col(alias(SHA256)),
            Expr::col(alias(SIZE)),
            Expr::col(alias(CONTENT_TYPE)),
            Expr::col(alias(SOURCE)),
            Expr::col(alias(CREATED_TIME)),
            Expr::col(alias(UPDATED_TIME)),
        ],
        [eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID)],
    )
});
static DELETE_FILE: LazyLock<String> =
    LazyLock::new(|| delete_where(FILES, [eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID)]));
static CLEAR_FILES: LazyLock<String> = LazyLock::new(|| delete_where(FILES, [eq(IDENTITY_KEY)]));

static CREATE_UPLOADS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(UPLOADS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(LOCAL_STORAGE_ID))
            .col(text_col(SHA256))
            .col(integer_col(SIZE))
            .col(nullable_text_col(CONTENT_TYPE))
            .col(text_col(STATE))
            .col(nullable_text_col(OWNER))
            .col(nullable_integer_col(LEASE_UNTIL))
            .col(integer_col(CREATED_TIME))
            .col(integer_col(UPDATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(LOCAL_STORAGE_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static PUSH_UPLOAD: LazyLock<String> = LazyLock::new(|| {
    write(
        UPLOADS,
        [
            IDENTITY_KEY,
            LOCAL_STORAGE_ID,
            SHA256,
            SIZE,
            CONTENT_TYPE,
            STATE,
            OWNER,
            LEASE_UNTIL,
            CREATED_TIME,
            UPDATED_TIME,
        ],
        10,
        false,
    )
});
static READ_UPLOADS: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    upload_select(&mut query);
    query
        .from(alias(UPLOADS))
        .cond_where(eq(IDENTITY_KEY))
        .order_by(alias(CREATED_TIME), SqlOrder::Asc)
        .order_by(alias(LOCAL_STORAGE_ID), SqlOrder::Asc);
    query.build(SqliteQueryBuilder).0
});
static HAS_UPLOADS: LazyLock<String> =
    LazyLock::new(|| select_where(UPLOADS, [Expr::cust("1")], [eq(IDENTITY_KEY)]));
static READ_UPLOAD_PENDING: LazyLock<String> =
    LazyLock::new(|| format!("SELECT COUNT(*) FROM \"{UPLOADS}\" WHERE \"{IDENTITY_KEY}\" = ?"));
static READ_UPLOAD: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    upload_select(&mut query);
    query
        .from(alias(UPLOADS))
        .cond_where(all([eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID)]));
    query.build(SqliteQueryBuilder).0
});
static UPLOAD_LEASE_PENDING_READ: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    upload_select(&mut query);
    let mut condition = all([eq(IDENTITY_KEY)]);
    condition = condition.add(any([
        expr(eq(STATE)),
        expr(Expr::col(alias(LEASE_UNTIL)).is_null()),
        expr(lte(LEASE_UNTIL)),
    ]));
    query
        .from(alias(UPLOADS))
        .cond_where(condition)
        .order_by(alias(CREATED_TIME), SqlOrder::Asc)
        .order_by(alias(LOCAL_STORAGE_ID), SqlOrder::Asc)
        .limit(1);
    query.build(SqliteQueryBuilder).0
});
static UPLOAD_LEASE_NEXT_CLAIMED_WRITE: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    let mut condition = all([eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID)]);
    condition = condition.add(any([
        expr(eq(STATE)),
        expr(Expr::col(alias(LEASE_UNTIL)).is_null()),
        expr(lte(LEASE_UNTIL)),
    ]));
    query
        .table(alias(UPLOADS))
        .value(alias(STATE), placeholder())
        .value(alias(OWNER), placeholder())
        .value(alias(LEASE_UNTIL), placeholder())
        .value(alias(UPDATED_TIME), placeholder())
        .cond_where(condition);
    query.build(SqliteQueryBuilder).0
});
static UPLOAD_LEASE_CLAIMED_WRITE: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    query
        .table(alias(UPLOADS))
        .value(alias(LEASE_UNTIL), placeholder())
        .value(alias(UPDATED_TIME), placeholder())
        .cond_where(all([
            eq(IDENTITY_KEY),
            eq(LOCAL_STORAGE_ID),
            eq(OWNER),
            eq(STATE),
        ]));
    query.build(SqliteQueryBuilder).0
});
static UPLOAD_LEASE_PENDING_WRITE: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    query
        .table(alias(UPLOADS))
        .value(alias(STATE), placeholder())
        .value(alias(OWNER), Expr::cust("NULL"))
        .value(alias(LEASE_UNTIL), Expr::cust("NULL"))
        .value(alias(UPDATED_TIME), placeholder())
        .cond_where(all([eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID), eq(OWNER)]));
    query.build(SqliteQueryBuilder).0
});
static DELETE_UPLOAD: LazyLock<String> =
    LazyLock::new(|| delete_where(UPLOADS, [eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID)]));
static COMPLETE_UPLOAD: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        UPLOADS,
        [eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID), eq(OWNER), eq(STATE)],
    )
});
static CLEAR_UPLOADS: LazyLock<String> =
    LazyLock::new(|| delete_where(UPLOADS, [eq(IDENTITY_KEY)]));

static CREATE_REMOTE: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(REMOTE))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(WATERMARK))
            .col(integer_col(COMMIT_SEQ))
            .col(nullable_text_col(CURSOR))
            .col(integer_col(UPDATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(WATERMARK)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static READ_REMOTE_CURSOR: LazyLock<String> = LazyLock::new(|| {
    select_where(
        REMOTE,
        [Expr::col(alias(CURSOR))],
        [eq(IDENTITY_KEY), eq(WATERMARK)],
    )
});
static READ_REMOTE_COMMIT_SEQ: LazyLock<String> = LazyLock::new(|| {
    select_where(
        REMOTE,
        [Expr::col(alias(COMMIT_SEQ))],
        [eq(IDENTITY_KEY), eq(WATERMARK)],
    )
});
static REMOTE_PROGRESS_HAS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT 1 FROM \"{REMOTE}\" WHERE \"{IDENTITY_KEY}\" = ? AND \"{WATERMARK}\" LIKE ? AND \"{CURSOR}\" IS NOT NULL LIMIT 1"
    )
});
static WRITE_REMOTE_CURSOR: LazyLock<String> = LazyLock::new(|| {
    write(
        REMOTE,
        [IDENTITY_KEY, WATERMARK, COMMIT_SEQ, CURSOR, UPDATED_TIME],
        5,
        true,
    )
});
static DELETE_REMOTE_CURSOR: LazyLock<String> =
    LazyLock::new(|| delete_where(REMOTE, [eq(IDENTITY_KEY), eq(WATERMARK)]));
static READ_REMOTE_PUSH_ENVELOPES: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT \"{WATERMARK}\", \"{CURSOR}\", \"{COMMIT_SEQ}\" FROM \"{REMOTE}\" WHERE \"{IDENTITY_KEY}\" = ? AND \"{WATERMARK}\" >= ? AND \"{WATERMARK}\" < ? AND \"{CURSOR}\" IS NOT NULL ORDER BY \"{COMMIT_SEQ}\" ASC, \"{WATERMARK}\" ASC"
    )
});
static READ_REMOTE_PENDING: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT COUNT(*) FROM \"{REMOTE}\" WHERE \"{IDENTITY_KEY}\" = ? AND \"{WATERMARK}\" >= ? AND \"{WATERMARK}\" < ? AND \"{CURSOR}\" IS NOT NULL"
    )
});
static CLEAR_REMOTE: LazyLock<String> = LazyLock::new(|| delete_where(REMOTE, [eq(IDENTITY_KEY)]));

static CREATE_SCHEDULES: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(SCHEDULES))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(JOB_ID))
            .col(text_col(KIND))
            .col(text_col(NAME))
            .col(text_col(ARGS))
            .col(integer_col(DUE_TIME))
            .col(text_col(STATE))
            .col(nullable_integer_col(LEASE_UNTIL))
            .col(integer_col(CREATED_TIME))
            .col(integer_col(UPDATED_TIME))
            .primary_key(Index::create().col(alias(IDENTITY_KEY)).col(alias(JOB_ID)))
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_SCHEDULE: LazyLock<String> = LazyLock::new(|| {
    write(
        SCHEDULES,
        [
            IDENTITY_KEY,
            JOB_ID,
            KIND,
            NAME,
            ARGS,
            DUE_TIME,
            STATE,
            LEASE_UNTIL,
            CREATED_TIME,
            UPDATED_TIME,
        ],
        10,
        true,
    )
});
static SCHEDULE_LEASE_READ: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    schedule_select(&mut query);
    query
        .from(alias(SCHEDULES))
        .cond_where(merge(
            expr(eq(IDENTITY_KEY)),
            any([
                all([eq(STATE), lte(DUE_TIME)]),
                all([eq(STATE), lt(LEASE_UNTIL)]),
            ]),
        ))
        .order_by(alias(DUE_TIME), SqlOrder::Asc)
        .order_by(alias(JOB_ID), SqlOrder::Asc);
    query.build(SqliteQueryBuilder).0
});
static READ_SCHEDULES: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    schedule_select(&mut query);
    query
        .from(alias(SCHEDULES))
        .cond_where(eq(IDENTITY_KEY))
        .order_by(alias(DUE_TIME), SqlOrder::Asc)
        .order_by(alias(JOB_ID), SqlOrder::Asc);
    query.build(SqliteQueryBuilder).0
});
static READ_SCHEDULE: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    schedule_select(&mut query);
    query
        .from(alias(SCHEDULES))
        .cond_where(all([eq(IDENTITY_KEY), eq(JOB_ID)]));
    pin_pk_autoindex(&query.build(SqliteQueryBuilder).0, SCHEDULES)
});

static CREATE_SCHEDULES_STATE_INDEX: LazyLock<String> = LazyLock::new(|| {
    Index::create()
        .name("ix__embedded_schedules__by_state_due")
        .table(alias(SCHEDULES))
        .col(alias(IDENTITY_KEY))
        .col(alias(STATE))
        .col(alias(DUE_TIME))
        .col(alias(LEASE_UNTIL))
        .to_string(SqliteQueryBuilder)
});

static SCHEDULE_NEXT_STATE_DUE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT MIN(\"{DUE_TIME}\") FROM \"{SCHEDULES}\" WHERE \"{IDENTITY_KEY}\" = ? AND \"{STATE}\" = ?"
    )
});

/// Earliest `lease_until_ms` among this identity's rows in one state, the companion to
/// [`SCHEDULE_NEXT_STATE_DUE`] for leases that must be reclaimed once they expire.
static SCHEDULE_NEXT_STATE_LEASE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT MIN(\"{LEASE_UNTIL}\") FROM \"{SCHEDULES}\" WHERE \"{IDENTITY_KEY}\" = ? AND \"{STATE}\" = ?"
    )
});
static WRITE_SCHEDULE_STATE: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    query
        .table(alias(SCHEDULES))
        .value(alias(STATE), placeholder())
        .value(alias(UPDATED_TIME), placeholder())
        .value(alias(LEASE_UNTIL), placeholder())
        .cond_where(all([eq(IDENTITY_KEY), eq(JOB_ID), eq(STATE)]));
    query.build(SqliteQueryBuilder).0
});
static SCHEDULE_LEASE_WRITE: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    query
        .table(alias(SCHEDULES))
        .value(alias(STATE), placeholder())
        .value(alias(UPDATED_TIME), placeholder())
        .value(alias(LEASE_UNTIL), placeholder())
        .cond_where(merge(
            all([eq(IDENTITY_KEY), eq(JOB_ID)]),
            any([
                all([eq(STATE), lte(DUE_TIME)]),
                all([eq(STATE), lt(LEASE_UNTIL)]),
            ]),
        ));
    query.build(SqliteQueryBuilder).0
});
static CLEAR_SCHEDULES: LazyLock<String> =
    LazyLock::new(|| delete_where(SCHEDULES, [eq(IDENTITY_KEY)]));

/// Column names every document table owns; user-declared columns may not collide with them.
pub(crate) const RESERVED: [&str; 4] = [ID, IDENTITY_KEY, CREATION_TIME, DATA];

pub(crate) fn create_commits() -> &'static str {
    &CREATE_COMMITS
}

pub(crate) fn create_commits_mutation_index() -> &'static str {
    &CREATE_COMMITS_MUTATION_INDEX
}

pub(crate) fn create_meta() -> &'static str {
    &CREATE_META
}

pub(crate) fn read_meta() -> &'static str {
    &READ_META
}

pub(crate) fn write_meta() -> &'static str {
    &WRITE_META
}

pub(crate) fn write_commit() -> &'static str {
    &WRITE_COMMIT
}

pub(crate) fn max_commit_seq() -> &'static str {
    &MAX_COMMIT_SEQ
}

pub(crate) fn commit_has() -> &'static str {
    &COMMIT_EXISTS
}

pub(crate) fn dirty_head_commit_has() -> &'static str {
    &DIRTY_HEAD_COMMIT_EXISTS
}

pub(crate) fn mutation_commit_has() -> &'static str {
    &MUTATION_COMMIT_EXISTS
}

pub(crate) fn delete_commits() -> &'static str {
    &DELETE_COMMITS
}

pub(crate) fn clear_commits() -> &'static str {
    &CLEAR_COMMITS
}

pub(crate) fn create_mutations() -> &'static str {
    &CREATE_MUTATIONS
}

pub(crate) fn write_mutation() -> &'static str {
    &WRITE_MUTATION
}

pub(crate) fn write_committed_mutation_ok() -> &'static str {
    &WRITE_COMMITTED_MUTATION_OK
}

pub(crate) fn write_failed_mutation() -> &'static str {
    &WRITE_FAILED_MUTATION
}

pub(crate) fn read_mutation() -> &'static str {
    &READ_MUTATION
}

pub(crate) fn read_mutation_call() -> &'static str {
    &READ_MUTATION_CALL
}

pub(crate) fn fail_mutation() -> &'static str {
    &FAIL_MUTATION
}

pub(crate) fn commit_mutation() -> &'static str {
    &COMMIT_MUTATION
}

pub(crate) fn delete_mutations() -> &'static str {
    &DELETE_MUTATIONS
}

pub(crate) fn clear_mutations() -> &'static str {
    &CLEAR_MUTATIONS
}

pub(crate) fn create_blobs() -> &'static str {
    &CREATE_BLOBS
}

pub(crate) fn read_blob() -> &'static str {
    &READ_BLOB
}

pub(crate) fn write_blob() -> &'static str {
    &WRITE_BLOB
}

pub(crate) fn delete_blob() -> &'static str {
    &DELETE_BLOB
}

pub(crate) fn clear_blobs() -> &'static str {
    &CLEAR_BLOBS
}

pub(crate) fn create_revs() -> &'static str {
    &CREATE_REVS
}

pub(crate) fn create_dirty_heads() -> &'static str {
    &CREATE_DIRTY_HEADS
}

pub(crate) fn create_dirty_heads_seq_index() -> &'static str {
    &CREATE_DIRTY_HEADS_SEQ_INDEX
}

pub(crate) fn write_dirty_head_from_projection() -> &'static str {
    &WRITE_DIRTY_HEAD_FROM_PROJECTION
}

pub(crate) fn write_dirty_head_fresh() -> &'static str {
    &WRITE_DIRTY_HEAD_FRESH
}

pub(crate) fn read_dirty_heads() -> &'static str {
    &READ_DIRTY_HEADS
}

pub(crate) fn read_dirty_head() -> &'static str {
    &READ_DIRTY_HEAD
}

pub(crate) fn dirty_head_has() -> &'static str {
    &DIRTY_HEAD_EXISTS
}

pub(crate) fn dirty_heads_has() -> &'static str {
    &DIRTY_HEADS_HAS
}

pub(crate) fn delete_dirty_head() -> &'static str {
    &DELETE_DIRTY_HEAD
}

pub(crate) fn clear_dirty_heads() -> &'static str {
    &CLEAR_DIRTY_HEADS
}

pub(crate) fn create_replicas() -> &'static str {
    &CREATE_REPLICAS
}

pub(crate) fn write_rev() -> &'static str {
    &WRITE_REV
}

pub(crate) fn read_rev() -> &'static str {
    &READ_REV
}

#[cfg(any(debug_assertions, test, feature = "testkit"))]
pub(crate) fn read_rev_frontiers() -> &'static str {
    &READ_REV_FRONTIERS
}

pub(crate) fn read_document_revs() -> &'static str {
    &READ_DOCUMENT_REVS
}

pub(crate) fn delete_rev() -> &'static str {
    &DELETE_REV
}

pub(crate) fn clear_revs() -> &'static str {
    &CLEAR_REVS
}

pub(crate) fn clear_replicas() -> &'static str {
    &CLEAR_REPLICAS
}

pub(crate) fn create_crdt_manifest() -> &'static str {
    &CREATE_CRDT_MANIFEST
}

pub(crate) fn create_crdt_change_versions() -> &'static str {
    &CREATE_CRDT_CHANGE_VERSIONS
}

pub(crate) fn create_crdt_refusals() -> &'static str {
    &CREATE_CRDT_REFUSALS
}

pub(crate) fn create_crdt_effects() -> &'static str {
    &CREATE_CRDT_EFFECTS
}

pub(crate) fn create_crdt_effects_cursor_index() -> &'static str {
    &CREATE_CRDT_EFFECTS_CURSOR_INDEX
}

pub(crate) fn create_crdt_checkpoint() -> &'static str {
    &CREATE_CRDT_CHECKPOINT
}

pub(crate) fn write_crdt_manifest() -> &'static str {
    &WRITE_CRDT_MANIFEST
}

pub(crate) fn read_crdt_manifest() -> &'static str {
    &READ_CRDT_MANIFEST
}

pub(crate) fn read_crdt_manifests_after() -> &'static str {
    &READ_CRDT_MANIFESTS_AFTER
}

pub(crate) fn delete_crdt_manifest() -> &'static str {
    &DELETE_CRDT_MANIFEST
}

pub(crate) fn clear_crdt_manifest() -> &'static str {
    &CLEAR_CRDT_MANIFEST
}

pub(crate) fn write_crdt_change_version() -> &'static str {
    &WRITE_CRDT_CHANGE_VERSION
}

pub(crate) fn write_crdt_change_after_image() -> &'static str {
    &WRITE_CRDT_CHANGE_AFTER_IMAGE
}

pub(crate) fn read_crdt_change_baseline() -> &'static str {
    &READ_CRDT_CHANGE_BASELINE
}

pub(crate) fn read_crdt_change_versions() -> &'static str {
    &READ_CRDT_CHANGE_VERSIONS
}

pub(crate) fn delete_crdt_change_versions_before() -> &'static str {
    &DELETE_CRDT_CHANGE_VERSIONS_BEFORE
}

pub(crate) fn clear_crdt_change_versions() -> &'static str {
    &CLEAR_CRDT_CHANGE_VERSIONS
}

pub(crate) fn write_crdt_refusal() -> &'static str {
    &WRITE_CRDT_REFUSAL
}

pub(crate) fn read_crdt_refusals() -> &'static str {
    &READ_CRDT_REFUSALS
}

pub(crate) fn count_crdt_refusals() -> &'static str {
    &COUNT_CRDT_REFUSALS
}

pub(crate) fn delete_crdt_refusal() -> &'static str {
    &DELETE_CRDT_REFUSAL
}

pub(crate) fn delete_crdt_effect() -> &'static str {
    &DELETE_CRDT_EFFECT
}

pub(crate) fn clear_crdt_refusals() -> &'static str {
    &CLEAR_CRDT_REFUSALS
}

pub(crate) fn write_crdt_effect() -> &'static str {
    &WRITE_CRDT_EFFECT
}

pub(crate) fn read_crdt_effects() -> &'static str {
    &READ_CRDT_EFFECTS
}

pub(crate) fn read_crdt_effect_by_id() -> &'static str {
    &READ_CRDT_EFFECT_BY_ID
}

pub(crate) fn read_crdt_effects_after_global() -> &'static str {
    &READ_CRDT_EFFECTS_AFTER_GLOBAL
}

pub(crate) fn has_crdt_pending() -> &'static str {
    &HAS_CRDT_PENDING
}

pub(crate) fn settle_crdt_effect() -> &'static str {
    &SETTLE_CRDT_EFFECT
}

pub(crate) fn reject_crdt_effect() -> &'static str {
    &REJECT_CRDT_EFFECT
}

pub(crate) fn clear_crdt_effects() -> &'static str {
    &CLEAR_CRDT_EFFECTS
}

pub(crate) fn write_crdt_checkpoint() -> &'static str {
    &WRITE_CRDT_CHECKPOINT
}

pub(crate) fn read_crdt_checkpoint() -> &'static str {
    &READ_CRDT_CHECKPOINT
}

pub(crate) fn read_crdt_checkpoints_after() -> &'static str {
    &READ_CRDT_CHECKPOINTS_AFTER
}

pub(crate) fn clear_crdt_checkpoint() -> &'static str {
    &CLEAR_CRDT_CHECKPOINT
}

pub(crate) fn create_local_fields() -> &'static str {
    &CREATE_LOCAL_FIELDS
}

pub(crate) fn read_local_fields() -> &'static str {
    &READ_LOCAL_FIELDS
}

pub(crate) fn write_local_field() -> &'static str {
    &WRITE_LOCAL_FIELD
}

pub(crate) fn delete_local_field() -> &'static str {
    &DELETE_LOCAL_FIELD
}

pub(crate) fn delete_local_fields_row() -> &'static str {
    &DELETE_LOCAL_FIELDS_ROW
}

pub(crate) fn clear_local_fields() -> &'static str {
    &CLEAR_LOCAL_FIELDS
}

pub(crate) fn rekey_local_fields() -> &'static str {
    &REKEY_LOCAL_FIELDS
}

pub(crate) fn create_projections() -> &'static str {
    &CREATE_PROJECTIONS
}

pub(crate) fn create_projections_server_index() -> &'static str {
    &CREATE_PROJECTIONS_SERVER_INDEX
}

pub(crate) fn write_projection() -> &'static str {
    &WRITE_PROJECTION
}

pub(crate) fn read_projection() -> &'static str {
    &READ_PROJECTION
}

pub(crate) fn delete_projection_row() -> &'static str {
    &DELETE_PROJECTION_ROW
}

pub(crate) fn clear_projections() -> &'static str {
    &CLEAR_PROJECTIONS
}

pub(crate) fn create_memberships() -> &'static str {
    &CREATE_MEMBERSHIPS
}

pub(crate) fn create_memberships_row_index() -> &'static str {
    &CREATE_MEMBERSHIPS_ROW_INDEX
}

pub(crate) fn read_membership() -> &'static str {
    &READ_MEMBERSHIP
}

/// Read one table's arbitrary result-disclosed rows through its server-id index. Grouping by table
/// avoids the poor VALUES/LEFT JOIN plan used by some `SQLite` runtimes for large projection sets.
pub(crate) fn read_result_projections(count: usize) -> String {
    let values = std::iter::repeat_n("?", count)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "SELECT {TABLE_NAME}, {SERVER_DOCUMENT_ID}, {DOCUMENT_ID}, \
         {CURRENT_REV_ID}, {PROJECTION_HASH}, {REV_ROOT_ID}, {REV_NODE_ID}, \
         {SERVER_BASE}, {SERVER_ROW}, {LOGICAL_CLOCK}, {UPDATED_TIME} \
         FROM {PROJECTIONS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? \
         AND {SERVER_DOCUMENT_ID} IN ({values}) \
         ORDER BY {SERVER_DOCUMENT_ID}"
    )
}

pub(crate) fn count_table_projections() -> String {
    format!("SELECT COUNT(*) FROM {PROJECTIONS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ?")
}

pub(crate) fn read_table_projections() -> String {
    format!(
        "SELECT {TABLE_NAME}, {SERVER_DOCUMENT_ID}, {DOCUMENT_ID}, \
         {CURRENT_REV_ID}, {PROJECTION_HASH}, {REV_ROOT_ID}, {REV_NODE_ID}, \
         {SERVER_BASE}, {SERVER_ROW}, {LOGICAL_CLOCK}, {UPDATED_TIME} \
         FROM {PROJECTIONS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? \
         ORDER BY {SERVER_DOCUMENT_ID}"
    )
}

/// Writes a bounded membership chunk in one statement. The subscription snapshot is deleted before
/// this runs, so a plain insert is sufficient and exposes accidental duplicates as an error.
pub(crate) fn write_memberships(count: usize) -> String {
    let values = std::iter::repeat_n("(?, ?, ?, ?, NULL, NULL, NULL)", count)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO {MEMBERSHIPS} \
         ({IDENTITY_KEY}, {SUBSCRIPTION}, {TABLE_NAME}, {SERVER_DOCUMENT_ID}, \
          {RANGE_LOWER}, {RANGE_UPPER}, {RANGE_ORDER}) VALUES {values}"
    )
}

pub(crate) fn read_subscriptions() -> &'static str {
    &READ_SUBSCRIPTIONS
}

pub(crate) fn write_membership() -> &'static str {
    &WRITE_MEMBERSHIP
}

pub(crate) fn delete_subscription_membership() -> &'static str {
    &DELETE_SUBSCRIPTION_MEMBERSHIP
}

pub(crate) fn membership_has_row() -> &'static str {
    &MEMBERSHIP_HAS_ROW
}

pub(crate) fn clear_memberships() -> &'static str {
    &CLEAR_MEMBERSHIPS
}

pub(crate) fn read_membership_subscriptions_for_row() -> &'static str {
    &READ_MEMBERSHIP_SUBSCRIPTIONS_FOR_ROW
}

pub(crate) fn read_membership_range() -> &'static str {
    &READ_MEMBERSHIP_RANGE
}

pub(crate) fn create_results() -> &'static str {
    &CREATE_RESULTS
}

pub(crate) fn write_result() -> &'static str {
    &WRITE_RESULT
}

pub(crate) fn read_result() -> &'static str {
    &READ_RESULT
}

pub(crate) fn read_result_write_gate() -> &'static str {
    &READ_RESULT_WRITE_GATE
}

pub(crate) fn read_result_paths() -> &'static str {
    &READ_RESULT_PATHS
}

pub(crate) fn result_stale_read() -> &'static str {
    &READ_RESULT_STALE
}

pub(crate) fn delete_result() -> &'static str {
    &DELETE_RESULT
}

pub(crate) fn clear_results() -> &'static str {
    &CLEAR_RESULTS
}

pub(crate) fn read_projection_by_server() -> &'static str {
    &READ_PROJECTION_BY_SERVER
}

pub(crate) fn read_projection_head_by_server() -> &'static str {
    &READ_PROJECTION_HEAD_BY_SERVER
}

pub(crate) fn read_replica() -> &'static str {
    &READ_REPLICA
}

pub(crate) fn read_replicas_after() -> &'static str {
    &READ_REPLICAS_AFTER
}

pub(crate) fn write_replica() -> &'static str {
    &WRITE_REPLICA
}

pub(crate) fn create_id_mappings() -> &'static str {
    &CREATE_ID_MAPPINGS
}

pub(crate) fn create_id_mappings_convex_index() -> &'static str {
    &CREATE_ID_MAPPINGS_CONVEX_INDEX
}

pub(crate) fn write_id_mapping() -> &'static str {
    &WRITE_ID_MAPPING
}

pub(crate) fn read_id_mapping() -> &'static str {
    &READ_ID_MAPPING
}

pub(crate) fn read_id_mappings() -> &'static str {
    &READ_ID_MAPPINGS
}

pub(crate) fn read_id_mapping_by_convex_id() -> &'static str {
    &READ_ID_MAPPING_BY_CONVEX_ID
}

pub(crate) fn create_id_mappings_deleted_index() -> &'static str {
    &CREATE_ID_MAPPINGS_DELETED_INDEX
}

pub(crate) fn read_deleted_id_mappings_by_convex_id() -> &'static str {
    &READ_DELETED_ID_MAPPINGS_BY_CONVEX_ID
}

pub(crate) fn delete_id_mapping() -> &'static str {
    &DELETE_ID_MAPPING
}

pub(crate) fn clear_id_mappings() -> &'static str {
    &CLEAR_ID_MAPPINGS
}

pub(crate) fn create_files() -> &'static str {
    &CREATE_FILES
}

pub(crate) fn write_file() -> &'static str {
    &WRITE_FILE
}

pub(crate) fn read_file() -> &'static str {
    &READ_FILE
}

pub(crate) fn delete_file() -> &'static str {
    &DELETE_FILE
}

pub(crate) fn clear_files() -> &'static str {
    &CLEAR_FILES
}

pub(crate) fn create_uploads() -> &'static str {
    &CREATE_UPLOADS
}

pub(crate) fn write_upload() -> &'static str {
    &PUSH_UPLOAD
}

pub(crate) fn read_uploads() -> &'static str {
    &READ_UPLOADS
}

pub(crate) fn uploads_has() -> &'static str {
    &HAS_UPLOADS
}

pub(crate) fn read_upload_pending() -> &'static str {
    &READ_UPLOAD_PENDING
}

pub(crate) fn read_upload() -> &'static str {
    &READ_UPLOAD
}

pub(crate) fn upload_lease_pending_read() -> &'static str {
    &UPLOAD_LEASE_PENDING_READ
}

pub(crate) fn upload_lease_next_claimed_write() -> &'static str {
    &UPLOAD_LEASE_NEXT_CLAIMED_WRITE
}

pub(crate) fn upload_lease_claimed_write() -> &'static str {
    &UPLOAD_LEASE_CLAIMED_WRITE
}

pub(crate) fn upload_lease_pending_write() -> &'static str {
    &UPLOAD_LEASE_PENDING_WRITE
}

pub(crate) fn delete_upload() -> &'static str {
    &DELETE_UPLOAD
}

pub(crate) fn complete_upload() -> &'static str {
    &COMPLETE_UPLOAD
}

pub(crate) fn clear_uploads() -> &'static str {
    &CLEAR_UPLOADS
}

pub(crate) fn create_remote() -> &'static str {
    &CREATE_REMOTE
}

pub(crate) fn read_remote_cursor() -> &'static str {
    &READ_REMOTE_CURSOR
}

pub(crate) fn read_remote_commit_seq() -> &'static str {
    &READ_REMOTE_COMMIT_SEQ
}

pub(crate) fn remote_progress_has() -> &'static str {
    &REMOTE_PROGRESS_HAS
}

pub(crate) fn write_remote_cursor() -> &'static str {
    &WRITE_REMOTE_CURSOR
}

pub(crate) fn delete_remote_cursor() -> &'static str {
    &DELETE_REMOTE_CURSOR
}

pub(crate) fn read_remote_push_envelopes() -> &'static str {
    &READ_REMOTE_PUSH_ENVELOPES
}

pub(crate) fn read_remote_pending() -> &'static str {
    &READ_REMOTE_PENDING
}

pub(crate) fn clear_remote() -> &'static str {
    &CLEAR_REMOTE
}

pub(crate) fn create_schedules() -> &'static str {
    &CREATE_SCHEDULES
}

pub(crate) fn write_schedule() -> &'static str {
    &WRITE_SCHEDULE
}

pub(crate) fn schedule_lease_read() -> &'static str {
    &SCHEDULE_LEASE_READ
}

pub(crate) fn read_schedules() -> &'static str {
    &READ_SCHEDULES
}

pub(crate) fn read_schedule() -> &'static str {
    &READ_SCHEDULE
}

pub(crate) fn write_schedule_state() -> &'static str {
    &WRITE_SCHEDULE_STATE
}

pub(crate) fn write_schedule_lease() -> &'static str {
    &SCHEDULE_LEASE_WRITE
}

pub(crate) fn create_schedules_state_index() -> &'static str {
    &CREATE_SCHEDULES_STATE_INDEX
}

pub(crate) fn schedule_next_state_due() -> &'static str {
    &SCHEDULE_NEXT_STATE_DUE
}

pub(crate) fn schedule_next_state_lease() -> &'static str {
    &SCHEDULE_NEXT_STATE_LEASE
}

pub(crate) fn clear_schedules() -> &'static str {
    &CLEAR_SCHEDULES
}

pub(crate) fn create_doc_table(def: &TableDef) -> String {
    let mut table = Table::create();
    table
        .table(alias(doc_table(&def.name)))
        .if_not_exists()
        .col(text_col(ID))
        .col(text_col(IDENTITY_KEY))
        .col(real_col(CREATION_TIME))
        .col(json_col(DATA))
        .primary_key(Index::create().col(alias(IDENTITY_KEY)).col(alias(ID)));
    for c in &def.columns {
        table.col(blob_col(&c.name));
    }
    strict(&table.to_string(SqliteQueryBuilder))
}

pub(crate) fn doc_table_name(table: &str) -> Result<String, StorageError> {
    validate_bare_ident(table)?;
    let name = doc_table(table);
    validate_bare_ident(&name)?;
    Ok(name)
}

pub(crate) fn read_doc_columns(table: &str) -> Result<String, StorageError> {
    validate_bare_ident(table)?;
    let table = doc_table(table);
    validate_bare_ident(&table)?;
    Ok(format!("PRAGMA table_info({})", quote_ident(&table)))
}

pub(crate) fn read_doc_indexes(table: &str) -> Result<String, StorageError> {
    let table = doc_table_name(table)?;
    Ok(format!("PRAGMA index_list({})", quote_ident(&table)))
}

pub(crate) fn read_doc_index_columns(table: &str, index: &str) -> Result<String, StorageError> {
    validate_bare_ident(table)?;
    validate_bare_ident(index)?;
    let name = format!("ix__{table}__{index}");
    validate_bare_ident(&name)?;
    Ok(format!("PRAGMA index_info({})", quote_ident(&name)))
}

pub(crate) fn create_doc_index(
    table: &str,
    index: &str,
    columns: &[String],
) -> Result<String, StorageError> {
    validate_bare_ident(table)?;
    validate_bare_ident(index)?;
    let name = format!("ix__{table}__{index}");
    let table = doc_table(table);
    validate_bare_ident(&name)?;
    validate_bare_ident(&table)?;

    let mut indexed_columns = Vec::with_capacity(columns.len() + 1);
    indexed_columns.push(IDENTITY_KEY);
    for column in columns {
        validate_bare_ident(column)?;
        indexed_columns.push(column);
    }

    Ok(format!(
        "CREATE INDEX IF NOT EXISTS {} ON {} ({})",
        quote_ident(&name),
        quote_ident(&table),
        indexed_columns
            .iter()
            .map(|column| quote_ident(column))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

pub(crate) fn read_doc(table: &str) -> String {
    let sql = select_where(
        doc_table(table),
        [
            Expr::col(alias(ID)),
            Expr::col(alias(CREATION_TIME)),
            Expr::col(alias(DATA)),
        ],
        [eq(IDENTITY_KEY), eq(ID)],
    );
    let doc = doc_table(table);
    pin_index(&sql, &doc, &format!("ix__{table}__by_id"))
}

pub(crate) fn write_doc(def: &TableDef) -> String {
    let columns = doc_write_columns(def);
    for column in &columns {
        debug_assert!(is_bare_ident(column));
    }
    let table = doc_table(&def.name);
    debug_assert!(is_bare_ident(&table));
    let placeholders = std::iter::repeat_n("?", columns.len())
        .collect::<Vec<_>>()
        .join(", ");
    let assignments = columns
        .iter()
        .filter(|column| column.as_str() != ID && column.as_str() != IDENTITY_KEY)
        .map(|column| format!("{column} = excluded.{column}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO {table} ({}) VALUES ({placeholders}) \
         ON CONFLICT({IDENTITY_KEY}, {ID}) DO UPDATE SET {assignments}",
        columns.join(", ")
    )
}

pub(crate) fn write_docs(def: &TableDef, count: usize) -> String {
    let columns = doc_write_columns(def);
    let row = format!(
        "({})",
        std::iter::repeat_n("?", columns.len())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let values = std::iter::repeat_n(row, count)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO {} ({}) VALUES {values}",
        doc_table(&def.name),
        columns.join(", ")
    )
}

pub(crate) fn write_id_mappings(count: usize) -> String {
    let values = std::iter::repeat_n("(?, ?, ?, ?, ?, ?, ?)", count)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO {ID_MAPPINGS} \
         ({IDENTITY_KEY}, {TABLE_NAME}, {LOCAL_ID}, {CONVEX_ID}, {STATE}, \
          {CREATED_TIME}, {UPDATED_TIME}) VALUES {values}"
    )
}

pub(crate) fn write_projections(count: usize) -> String {
    let values = std::iter::repeat_n("(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", count)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO {PROJECTIONS} \
         ({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}, {CURRENT_REV_ID}, \
          {SERVER_DOCUMENT_ID}, {PROJECTION_HASH}, {REV_ROOT_ID}, {REV_NODE_ID}, \
          {SERVER_BASE}, {SERVER_ROW}, {UPDATED_TIME}, {LOGICAL_CLOCK}) VALUES {values}"
    )
}

pub(crate) fn remote_seed_has_state() -> &'static str {
    "SELECT \
     EXISTS(SELECT 1 FROM __embedded_projections WHERE identity_key = ? LIMIT 1) OR \
     EXISTS(SELECT 1 FROM __embedded_id_mappings WHERE identity_key = ? LIMIT 1) OR \
     EXISTS(SELECT 1 FROM __embedded_dirty_heads WHERE identity_key = ? LIMIT 1)"
}

pub(crate) fn update_doc_data(table: &str) -> String {
    format!(
        "UPDATE {} INDEXED BY ix__{table}__by_id SET {DATA} = ? WHERE {IDENTITY_KEY} = ? AND {ID} = ?",
        doc_table(table)
    )
}

pub(crate) fn delete_doc(table: &str) -> String {
    delete_where(doc_table(table), [eq(IDENTITY_KEY), eq(ID)])
}

pub(crate) fn clear_docs(table: &str) -> String {
    delete_where(doc_table(table), [eq(IDENTITY_KEY)])
}

pub(crate) fn doc_watermark(table: &str) -> String {
    select_where(
        doc_table(table),
        [Expr::expr(Func::max(Expr::col(alias(CREATION_TIME))))],
        [eq(IDENTITY_KEY)],
    )
}

/// A compiled scan/count plan.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPlan {
    pub sql: String,
    /// The physical order columns (`index columns…, creation_time_ms, id`). Empty for counts.
    pub columns: Vec<String>,
    /// Whether the SQL bounds represent the requested bounds exactly. Widened bounds
    /// over-approximate: fine for scans (callers re-check), disqualifying for counts.
    pub exact: bool,
}

/// Whether a scan decodes documents or only their keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Projection {
    Docs,
    Keys,
}

/// Compile a paged scan. `resume` is true when the scan resumes from a cursor/key (the keyset
/// predicate is appended). User index columns are BLOB order-keys (never SQL NULL) and system
/// columns are NOT NULL, so the keyset predicate is the textbook lexicographic form with no
/// null-mask.
pub(crate) fn compile_page_read(
    spec: &ReadSpec,
    table: &TableDef,
    projection: Projection,
    resume: bool,
) -> Result<ReadPlan, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    let order_cols = order_columns(&cols);
    let bounds = bounds_condition(spec.bounds.as_deref().unwrap_or(&[]), &cols)?;

    let mut condition = all([eq(IDENTITY_KEY)]);
    condition = merge(condition, bounds.condition);
    if resume {
        condition = merge(condition, cursor_condition(&order_cols, spec.order));
    }

    let doc = doc_table(&table.name);
    let mut query = Query::select();
    for expr in select_list(projection, &order_cols) {
        query.expr(expr);
    }
    query.from(alias(&doc)).cond_where(condition);
    for column in &order_cols {
        query.order_by(
            alias(column),
            match spec.order {
                Order::Asc => SqlOrder::Asc,
                Order::Desc => SqlOrder::Desc,
            },
        );
    }
    query.limit(0);
    let mut sql = placeholder_limit_sql(&query.build(SqliteQueryBuilder).0);
    if let Some(index) = spec.index.as_deref() {
        validate_bare_ident(index)?;
        sql = pin_index(&sql, &doc, &format!("ix__{}__{index}", table.name));
    }
    Ok(ReadPlan {
        sql,
        columns: order_cols,
        exact: bounds.exact,
    })
}

/// Compile a count.
pub(crate) fn compile_count(spec: &CountSpec, table: &TableDef) -> Result<ReadPlan, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    let bounds = bounds_condition(spec.bounds.as_deref().unwrap_or(&[]), &cols)?;
    let doc = doc_table(&table.name);
    let mut query = Query::select();
    query
        .expr_as(Func::count(Expr::col(Asterisk)), alias("n"))
        .from(alias(&doc))
        .cond_where(merge(all([eq(IDENTITY_KEY)]), bounds.condition));
    let mut sql = query.build(SqliteQueryBuilder).0;
    if let Some(index) = spec.index.as_deref() {
        validate_bare_ident(index)?;
        sql = pin_index(&sql, &doc, &format!("ix__{}__{index}", table.name));
    }
    Ok(ReadPlan {
        sql,
        columns: Vec::new(),
        exact: bounds.exact,
    })
}

/// The bound params for a scan in placeholder order: bounds, cursor key values, page limit.
/// Mirrors the placeholder order produced by `compile_page_read`. The limit fetches one past the
/// page so the store can detect a next page and mint its cursor. User index columns bind as
/// BLOB order-keys; system columns bind native.
pub(crate) fn read_page_params(
    spec: &ReadSpec,
    table: &TableDef,
    cursor_values: Option<&[ColValue]>,
    page_size: usize,
) -> Result<Vec<Value>, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    let mut params = bounds_params(spec.bounds.as_deref().unwrap_or(&[]), &cols);
    if let Some(values) = cursor_values {
        params.extend(cursor_params(values, &order_columns(&cols)));
    }
    params.push(Value::from_i64(page_size as i64 + 1));
    Ok(params)
}

/// The bound params for a count.
pub(crate) fn read_count_params(
    spec: &CountSpec,
    table: &TableDef,
) -> Result<Vec<Value>, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    Ok(bounds_params(spec.bounds.as_deref().unwrap_or(&[]), &cols))
}

/// Bind a value for a target order column: user-extracted columns store BLOB order-keys; the
/// system columns `creation_time_ms` (REAL) and `id` (TEXT) bind native.
fn bind_col(col: &str, value: &ColValue) -> Value {
    if col == CREATION_TIME || col == ID {
        value.clone().into()
    } else {
        Value::Blob(value.encode_key())
    }
}

/// The canonical descriptor of a scan's plan shape: table, index, bounds shape AND values, order.
/// Baked into the cursor and checked on decode, so a cursor minted under one set of bound values
/// is rejected by a scan with different values of the same structural shape.
#[must_use]
pub(crate) fn read_page_shape(spec: &ReadSpec) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        spec.table,
        spec.index.as_deref().unwrap_or("@pk"),
        bounds_shape(spec.bounds.as_deref()),
        bounds_values(spec.bounds.as_deref()),
        order_tag(spec.order),
    )
}

/// Shape-keyed cache key for a scan plan. Includes order, projection, and whether the scan resumes
/// from a cursor: each changes the SQL text. The bound-value fingerprint is not in the cache key
/// — same-shape different-value scans reuse one cached statement (only the binds differ) — but it
/// IS in the cursor shape so cursors cannot cross value sets.
#[must_use]
pub(crate) fn read_page_key(spec: &ReadSpec, projection: Projection, resume: bool) -> String {
    let proj = match projection {
        Projection::Docs => "d",
        Projection::Keys => "k",
    };
    format!(
        "s|{}|{}|{}|{}|{proj}|{}",
        spec.table,
        spec.index.as_deref().unwrap_or("@pk"),
        bounds_shape(spec.bounds.as_deref()),
        order_tag(spec.order),
        if resume { "r" } else { "" },
    )
}

/// A fingerprint of the bound VALUES (order-key bytes, hex) folded into the cursor shape.
fn bounds_values(bounds: Option<&[Bound]>) -> String {
    let Some(bounds) = bounds else {
        return String::new();
    };
    let mut out = String::new();
    for b in bounds {
        match b {
            Bound::Eq { value } => push_value_hex(&mut out, value),
            Bound::Range { lower, upper, .. } => {
                if let Some(lo) = lower {
                    push_value_hex(&mut out, lo);
                }
                if let Some(hi) = upper {
                    push_value_hex(&mut out, hi);
                }
            }
        }
        out.push('|');
    }
    out
}

fn push_value_hex(out: &mut String, value: &ColValue) {
    use std::fmt::Write as _;
    for b in value.encode_key() {
        write!(out, "{b:02x}").expect("writing to a String cannot fail");
    }
    out.push('.');
}

/// Shape-keyed cache key for a count plan.
#[must_use]
pub(crate) fn read_count_key(spec: &CountSpec) -> String {
    format!(
        "c|{}|{}|{}",
        spec.table,
        spec.index.as_deref().unwrap_or("@pk"),
        bounds_shape(spec.bounds.as_deref()),
    )
}

fn plan_columns(index: Option<&str>, table: &TableDef) -> Result<Vec<String>, StorageError> {
    match index {
        None => Ok(Vec::new()),
        Some(name) => table
            .indexes
            .iter()
            .find(|i| i.name == name)
            .map(|def| def.columns.clone().unwrap_or_else(|| def.fields.clone()))
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!("unknown index {name} on {}", table.name))
            }),
    }
}

fn order_columns(cols: &[String]) -> Vec<String> {
    let mut out = cols.to_vec();
    for column in [CREATION_TIME, ID] {
        if !out.iter().any(|candidate| candidate == column) {
            out.push(column.to_owned());
        }
    }
    out
}

fn select_list(projection: Projection, order_cols: &[String]) -> Vec<Expr> {
    let mut out = match projection {
        Projection::Docs => vec![
            Expr::col(alias(ID)),
            Expr::col(alias(CREATION_TIME)),
            Expr::col(alias(DATA)),
        ],
        Projection::Keys => vec![Expr::col(alias(ID)), Expr::col(alias(CREATION_TIME))],
    };
    for col in order_cols {
        if col != ID && col != CREATION_TIME {
            out.push(Expr::col(alias(col)));
        }
    }
    out
}

fn order_tag(order: Order) -> &'static str {
    match order {
        Order::Asc => "asc",
        Order::Desc => "desc",
    }
}

struct BoundsCondition {
    condition: Cond,
    exact: bool,
}

fn bounds_condition(bounds: &[Bound], cols: &[String]) -> Result<BoundsCondition, StorageError> {
    let pk = [ID.to_owned()];
    let target: &[String] = if cols.is_empty() { &pk } else { cols };
    if bounds.len() > target.len() {
        return Err(StorageError::Unsatisfiable(
            "more bounds than indexed columns".to_owned(),
        ));
    }
    let mut condition = Cond::all();
    let mut seen_range = false;
    for (i, b) in bounds.iter().enumerate() {
        if seen_range {
            return Err(StorageError::Unsatisfiable(
                "bound follows a range bound".to_owned(),
            ));
        }
        let col = &target[i];
        match b {
            Bound::Eq { .. } => {
                condition = condition.add(eq(col));
            }
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                seen_range = true;
                if lower.is_some() {
                    condition = condition.add(if *lower_inclusive { gte(col) } else { gt(col) });
                }
                if upper.is_some() {
                    condition = condition.add(if *upper_inclusive { lte(col) } else { lt(col) });
                }
            }
        }
    }
    Ok(BoundsCondition {
        condition,
        exact: true,
    })
}

fn bounds_params(bounds: &[Bound], cols: &[String]) -> Vec<Value> {
    let pk = [ID.to_owned()];
    let target: &[String] = if cols.is_empty() { &pk } else { cols };
    let mut params = Vec::new();
    for (i, b) in bounds.iter().enumerate() {
        let col = &target[i];
        match b {
            Bound::Eq { value } => params.push(bind_col(col, value)),
            Bound::Range { lower, upper, .. } => {
                if let Some(lo) = lower {
                    params.push(bind_col(col, lo));
                }
                if let Some(hi) = upper {
                    params.push(bind_col(col, hi));
                }
            }
        }
    }
    params
}

fn bounds_shape(bounds: Option<&[Bound]>) -> String {
    let Some(bounds) = bounds else {
        return String::new();
    };
    bounds
        .iter()
        .map(|b| match b {
            Bound::Eq { value } => {
                if matches!(value, ColValue::Null) {
                    "eqn".to_owned()
                } else {
                    "eq".to_owned()
                }
            }
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                let lo = match lower {
                    Some(ColValue::Null) => "N",
                    Some(_) if *lower_inclusive => "L",
                    Some(_) => "l",
                    None => "",
                };
                let hi = match upper {
                    Some(ColValue::Null) => "N",
                    Some(_) if *upper_inclusive => "U",
                    Some(_) => "u",
                    None => "",
                };
                format!("r{lo}{hi}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[must_use]
pub(crate) fn encode_cursor(shape: &str, values: &[ColValue]) -> String {
    let mut out = format!("ec2:{}:{shape}", shape.len());
    for value in values {
        match value {
            ColValue::Undefined => out.push('u'),
            ColValue::Null => out.push('n'),
            ColValue::Integer(n) => {
                out.push('i');
                out.push_str(&n.to_string());
                out.push(';');
            }
            // A pending timestamp is never stored or returned as a cursor key. This defensive
            // projection only matters for an invalid direct binding call before commit.
            ColValue::PendingCommitTs => {
                out.push('i');
                out.push_str(&i64::MAX.to_string());
                out.push(';');
            }
            ColValue::Bool(b) => {
                out.push('b');
                out.push(if *b { '1' } else { '0' });
            }
            ColValue::Real(f) => {
                use std::fmt::Write;
                out.push('f');
                write!(out, "{:016x}", f.to_bits()).expect("writing to a String cannot fail");
            }
            ColValue::Text(s) => {
                out.push('s');
                out.push_str(&s.len().to_string());
                out.push(':');
                out.push_str(s);
            }
        }
    }
    out
}

pub(crate) fn decode_cursor(
    cursor: &str,
    expected_shape: &str,
) -> Result<Vec<ColValue>, StorageError> {
    let invalid = |what: &str| StorageError::InvalidCursor(what.to_owned());
    let rest = cursor
        .strip_prefix("ec2:")
        .ok_or_else(|| invalid("bad prefix"))?;
    let (len, rest) = rest
        .split_once(':')
        .ok_or_else(|| invalid("missing shape length"))?;
    let len: usize = len.parse().map_err(|_| invalid("bad shape length"))?;
    if rest.len() < len || !rest.is_char_boundary(len) {
        return Err(invalid("truncated shape"));
    }
    let (shape, mut rest) = rest.split_at(len);
    if shape != expected_shape {
        return Err(StorageError::InvalidCursor(format!(
            "cursor was minted for a different scan shape: {shape:?}"
        )));
    }
    let mut values = Vec::new();
    while !rest.is_empty() {
        let tag = rest.as_bytes()[0];
        if !rest.is_char_boundary(1) {
            return Err(invalid("unknown value tag"));
        }
        rest = &rest[1..];
        match tag {
            b'u' => values.push(ColValue::Undefined),
            b'n' => values.push(ColValue::Null),
            b'b' => {
                let value = match rest.as_bytes().first().copied() {
                    Some(b'1') => true,
                    Some(b'0') => false,
                    _ => return Err(invalid("bad bool")),
                };
                rest = &rest[1..];
                values.push(ColValue::Bool(value));
            }
            b'i' => {
                let (digits, tail) = rest
                    .split_once(';')
                    .ok_or_else(|| invalid("unterminated integer"))?;
                values.push(ColValue::Integer(
                    digits.parse().map_err(|_| invalid("bad integer"))?,
                ));
                rest = tail;
            }
            b'f' => {
                if rest.len() < 16 || !rest.is_char_boundary(16) {
                    return Err(invalid("truncated real"));
                }
                let (hex, tail) = rest.split_at(16);
                let bits = u64::from_str_radix(hex, 16).map_err(|_| invalid("bad real"))?;
                values.push(ColValue::Real(f64::from_bits(bits)));
                rest = tail;
            }
            b's' => {
                let (len, tail) = rest
                    .split_once(':')
                    .ok_or_else(|| invalid("missing text length"))?;
                let len: usize = len.parse().map_err(|_| invalid("bad text length"))?;
                if tail.len() < len || !tail.is_char_boundary(len) {
                    return Err(invalid("truncated text"));
                }
                let (text, tail) = tail.split_at(len);
                values.push(ColValue::Text(text.to_owned()));
                rest = tail;
            }
            _ => return Err(invalid("unknown value tag")),
        }
    }
    Ok(values)
}

/// The keyset "strictly after the cursor key" predicate, plus a redundant leading sargable bound
/// on the first column so the planner seeks the index near the cursor. No null revs: user
/// columns are BLOB order-keys and system columns are NOT NULL, so no order column is ever SQL
/// NULL. `cursor_params` mirrors this placeholder order exactly.
fn cursor_condition(cols: &[String], order: Order) -> Cond {
    let after = |col: &str| -> Cond {
        match order {
            Order::Asc => expr(gt(col)),
            Order::Desc => expr(lt(col)),
        }
    };
    let last = cols.len() - 1;
    let mut chain = after(&cols[last]);
    for i in (0..last).rev() {
        chain = any([after(&cols[i]), all([expr(eq(&cols[i])), chain])]);
    }
    let leading = match order {
        Order::Asc => expr(gte(&cols[0])),
        Order::Desc => expr(lte(&cols[0])),
    };
    all([leading, chain])
}

fn cursor_params(values: &[ColValue], cols: &[String]) -> Vec<Value> {
    let mut params = vec![bind_col(&cols[0], &values[0])];
    let last = values.len() - 1;
    for (i, value) in values.iter().enumerate() {
        params.push(bind_col(&cols[i], value));
        if i != last {
            params.push(bind_col(&cols[i], value));
        }
    }
    params
}

fn text_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("TEXT").not_null();
    col
}

fn nullable_text_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("TEXT");
    col
}

fn integer_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("INTEGER").not_null();
    col
}

fn nullable_integer_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("INTEGER");
    col
}

fn real_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("REAL").not_null();
    col
}

fn blob_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("BLOB").not_null();
    col
}

fn json_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("json").not_null();
    col
}

fn write<I, S>(table: S, columns: I, value_count: usize, replace: bool) -> String
where
    I: IntoIterator,
    I::Item: AsRef<str>,
    S: AsRef<str>,
{
    let mut query = Query::insert();
    if replace {
        query.replace();
    }
    query
        .into_table(alias(table.as_ref()))
        .columns(columns.into_iter().map(|c| alias(c.as_ref())))
        .values_panic(std::iter::repeat_with(placeholder).take(value_count));
    query.build(SqliteQueryBuilder).0
}

fn select_where<S, E, C>(table: S, select: E, conditions: C) -> String
where
    S: AsRef<str>,
    E: IntoIterator<Item = Expr>,
    C: IntoIterator<Item = Expr>,
{
    let mut query = Query::select();
    for expr in select {
        query.expr(expr);
    }
    query
        .from(alias(table.as_ref()))
        .cond_where(all(conditions));
    query.build(SqliteQueryBuilder).0
}

fn delete_where<S, C>(table: S, conditions: C) -> String
where
    S: AsRef<str>,
    C: IntoIterator<Item = Expr>,
{
    let mut query = Query::delete();
    query
        .from_table(alias(table.as_ref()))
        .cond_where(all(conditions));
    query.build(SqliteQueryBuilder).0
}

fn upload_select(query: &mut sea_query::SelectStatement) {
    query
        .expr(Expr::col(alias(LOCAL_STORAGE_ID)))
        .expr(Expr::col(alias(SHA256)))
        .expr(Expr::col(alias(SIZE)))
        .expr(Expr::col(alias(CONTENT_TYPE)))
        .expr(Expr::col(alias(STATE)))
        .expr(Expr::col(alias(OWNER)))
        .expr(Expr::col(alias(LEASE_UNTIL)))
        .expr(Expr::col(alias(CREATED_TIME)))
        .expr(Expr::col(alias(UPDATED_TIME)));
}

fn schedule_select(query: &mut sea_query::SelectStatement) {
    query
        .expr(Expr::col(alias(JOB_ID)))
        .expr(Expr::col(alias(KIND)))
        .expr(Expr::col(alias(NAME)))
        .expr(Expr::col(alias(ARGS)))
        .expr(Expr::col(alias(DUE_TIME)))
        .expr(Expr::col(alias(STATE)))
        .expr(Expr::col(alias(LEASE_UNTIL)))
        .expr(Expr::col(alias(CREATED_TIME)))
        .expr(Expr::col(alias(UPDATED_TIME)));
}

fn doc_write_columns(def: &TableDef) -> Vec<String> {
    let mut columns = vec![
        ID.to_owned(),
        IDENTITY_KEY.to_owned(),
        CREATION_TIME.to_owned(),
        DATA.to_owned(),
    ];
    columns.extend(def.columns.iter().map(|c| c.name.clone()));
    columns
}

fn strict(sql: &str) -> String {
    format!("{sql} STRICT")
}

fn doc_table(table: &str) -> String {
    format!("doc__{table}")
}

pub(crate) fn drop_table(table: &str) -> String {
    Table::drop()
        .table(alias(table))
        .if_exists()
        .to_string(SqliteQueryBuilder)
}

fn alias(name: impl AsRef<str>) -> Alias {
    Alias::new(name.as_ref())
}

fn quote_ident(name: &str) -> String {
    debug_assert!(is_bare_ident(name) && !is_sql_keyword(name));
    format!("\"{name}\"")
}

fn placeholder() -> Expr {
    Expr::val(0)
}

/// `SeaQuery` 1.0 only exposes literal SELECT limits; scans keep page size as a Turso bind value so
/// the same statement cache entry works across page sizes.
fn placeholder_limit_sql(sql: &str) -> String {
    sql.strip_suffix(" LIMIT 0")
        .map_or_else(|| sql.to_owned(), |prefix| format!("{prefix} LIMIT ?"))
}

/// Splice `INDEXED BY <index>` after a single-table `FROM "<from_table>"` clause (SELECT or DELETE).
/// `from_table` is the unaliased table name `SeaQuery` emits double-quoted; `index` is a bare,
/// already-validated identifier matching turso's unquoted `INDEXED BY` grammar.
fn pin_index(sql: &str, from_table: &str, index: &str) -> String {
    sql.replacen(
        &format!("FROM \"{from_table}\""),
        &format!("FROM \"{from_table}\" INDEXED BY {index}"),
        1,
    )
}

/// Pin the composite-PK auto-index for a point read/delete keyed on a PK prefix of `table`.
///
/// turso 0.7 otherwise mis-costs that auto-index against a FULL (non-partial) secondary index that
/// shares the PK's leading columns and seeks only the shared prefix, residual-filtering the remaining
/// PK columns across the whole `identity_key` partition.
///
/// `sqlite_autoindex_<table>_1` is `SQLite`'s stable name for the implicit index backing a composite
/// `PRIMARY KEY` (these tables carry rowids, so the PK is a separate unique index, not the rowid).
/// Pinning it adds no storage and needs no schema change, so the physical layout is untouched —
/// every database that ever created these tables already carries the auto-index. This differs from
/// the doc-table `by_id` fix, which builds an *explicit* index: that one is also reused by
/// `withIndex("by_id")` and its PK is only two columns, so duplication is cheap and earns its keep;
/// here an explicit index would duplicate the entire (often 5-column) PK for no extra reach.
///
/// The cost is coupling to the auto-index name. A future turso rename would fail `prepare` loudly
/// rather than silently regressing the plan, and `tests/explain.rs` pins the plan so the rename
/// surfaces at CI. `read_doc` keeps its own explicit-index pin (different index, different rationale).
fn pin_pk_autoindex(sql: &str, table: &str) -> String {
    pin_index(sql, table, &format!("sqlite_autoindex_{table}_1"))
}

fn validate_bare_ident(name: &str) -> Result<(), StorageError> {
    if is_bare_ident(name) && !is_sql_keyword(name) {
        Ok(())
    } else {
        Err(StorageError::InvalidIdent(name.to_owned()))
    }
}

fn is_bare_ident(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && !bytes[0].is_ascii_digit()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn is_sql_keyword(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "all"
            | "and"
            | "as"
            | "by"
            | "create"
            | "delete"
            | "drop"
            | "exists"
            | "from"
            | "group"
            | "if"
            | "in"
            | "index"
            | "insert"
            | "into"
            | "is"
            | "key"
            | "limit"
            | "not"
            | "null"
            | "on"
            | "or"
            | "order"
            | "primary"
            | "select"
            | "table"
            | "unique"
            | "update"
            | "values"
            | "where"
    )
}

fn eq(column: &str) -> Expr {
    Expr::col(alias(column)).eq(placeholder())
}

fn ne(column: &str) -> Expr {
    Expr::col(alias(column)).ne(placeholder())
}

fn gt(column: &str) -> Expr {
    Expr::col(alias(column)).gt(placeholder())
}

fn gte(column: &str) -> Expr {
    Expr::col(alias(column)).gte(placeholder())
}

fn lt(column: &str) -> Expr {
    Expr::col(alias(column)).lt(placeholder())
}

fn lte(column: &str) -> Expr {
    Expr::col(alias(column)).lte(placeholder())
}

fn expr(expression: Expr) -> Cond {
    expression.into_condition()
}

fn all<I>(conditions: I) -> Cond
where
    I: IntoIterator,
    I::Item: IntoCondition,
{
    conditions
        .into_iter()
        .fold(Cond::all(), sea_query::Condition::add)
}

fn any<I>(conditions: I) -> Cond
where
    I: IntoIterator,
    I::Item: IntoCondition,
{
    conditions
        .into_iter()
        .fold(Cond::any(), sea_query::Condition::add)
}

fn merge(left: Cond, right: Cond) -> Cond {
    all([left, right])
}

#[cfg(test)]
mod generation_tests {
    use super::{
        bootstrap_layout_manifest, generation_contract_manifest, generation_sql, CREATE_ORIGIN,
    };

    #[test]
    fn originated_ledger_has_no_codec_selector() {
        assert!(!CREATE_ORIGIN.contains("codec"));
        assert!(!bootstrap_layout_manifest().join("\n").contains("codec"));
    }

    #[test]
    fn bootstrap_and_generation_contracts_are_separate() {
        let bootstrap = bootstrap_layout_manifest().join("\n");
        let generation = generation_contract_manifest().join("\n");
        assert!(bootstrap.contains("__embedded_bootstrap"));
        assert!(bootstrap.contains("__embedded_origin"));
        assert!(!bootstrap.contains("g__"));
        assert!(generation.contains("g1__embedded_mutations"));
        assert!(generation.contains("g1__doc__contract_probe"));
        assert!(!generation.contains("__embedded_bootstrap"));
    }

    #[test]
    fn bootstrap_contract_uses_deleted_generation_keys() {
        let bootstrap = bootstrap_layout_manifest().join("\n");
        assert!(bootstrap.contains("bootstrap:deleted_generations=deferred-cleanup-set"));
        assert!(!bootstrap.contains("bootstrap:retired_generations=deferred-cleanup-set"));
    }

    #[test]
    fn generation_contract_hashes_the_strict_replica_layout() {
        let generation = generation_contract_manifest().join("\n");
        assert!(generation.contains("g1__embedded_replicas"));
        assert!(generation.contains("replica_id"));
        assert!(!generation.contains("__embedded_peers"));
    }

    #[test]
    fn generation_contract_includes_scheduler_state_index() {
        let generation = generation_contract_manifest().join("\n");
        assert!(generation.contains("g1__ix__embedded_schedules__by_state_due"));
        assert!(generation.contains("g1__embedded_schedules"));
    }

    #[test]
    fn namespaces_mutable_identifiers_only_once() {
        assert_eq!(
            generation_sql(
                "SELECT * FROM __embedded_mutations INDEXED BY ux__embedded_commits__mutation",
                7,
            ),
            "SELECT * FROM g7__embedded_mutations INDEXED BY g7__ux__embedded_commits__mutation"
        );
        assert_eq!(
            generation_sql("SELECT * FROM g7__embedded_mutations", 7),
            "SELECT * FROM g7__embedded_mutations"
        );
        assert_eq!(
            generation_sql("SELECT * FROM doc__issues INDEXED BY ix__issues__by_id", 7),
            "SELECT * FROM g7__doc__issues INDEXED BY g7__ix__issues__by_id"
        );
        assert_eq!(
            generation_sql(
                "SELECT * FROM __embedded_projections INDEXED BY sqlite_autoindex___embedded_projections_1",
                7,
            ),
            "SELECT * FROM g7__embedded_projections INDEXED BY sqlite_autoindex_g7__embedded_projections_1"
        );
    }

    #[test]
    fn leaves_the_frozen_plane_unqualified() {
        assert_eq!(
            generation_sql(
                "SELECT value FROM __embedded_bootstrap; SELECT * FROM __embedded_origin; SELECT * FROM __embedded_origin_payload",
                3,
            ),
            "SELECT value FROM __embedded_bootstrap; SELECT * FROM __embedded_origin; SELECT * FROM __embedded_origin_payload"
        );
    }
}
