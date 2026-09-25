use super::documents;
use super::merge_state::{MERGE_CHECKPOINT, MERGE_EFFECTS, MERGE_MANIFEST};
use super::replication::REPLICAS;
use super::{Plan, Stmt};
use crate::types::{ColumnDef, TableDef, TablePlacement};
use std::borrow::Cow;

#[cfg_attr(
    feature = "lsm",
    expect(dead_code, reason = "the engine keeps no SQL connection to tune")
)]
pub(crate) const PRAGMAS: [&str; 5] = [
    "PRAGMA journal_mode = WAL",
    "PRAGMA synchronous = NORMAL",
    "PRAGMA cache_size = -16384",
    "PRAGMA temp_store = MEMORY",
    "PRAGMA locking_mode = EXCLUSIVE",
];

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
pub(crate) const ACTIVE_SETUP_HASH_KEY: &str = "active_setup_hash";
pub(crate) const CANDIDATE_GENERATION_KEY: &str = "candidate_generation";
pub(crate) const CANDIDATE_SOURCE_KEY: &str = "candidate_source";
pub(crate) const CANDIDATE_CONTRACT_KEY: &str = "candidate_contract";
pub(crate) const CANDIDATE_SETUP_HASH_KEY: &str = "candidate_setup_hash";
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
pub(crate) const COMMIT_TS_FLOOR_KEY: &str = "commit_ts_floor_ns";
pub(crate) const LEADER_FENCE_KEY: &str = "leader_fence";
pub(crate) const CREATION_TIME_FLOOR_PREFIX: &str = "creation_time_floor_ms:";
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
pub(crate) const DELETE_ORIGIN_GENERATION_PAGE: Stmt = Stmt::new(
    "\
DELETE FROM __embedded_origin WHERE rowid IN (\
SELECT rowid FROM __embedded_origin WHERE generation = ? LIMIT 512\
)",
    Plan::DeleteOriginGenerationPage,
);
pub(crate) const HAS_ORIGIN_GENERATION: &str =
    "SELECT 1 FROM __embedded_origin WHERE generation = ? LIMIT 1";
pub(crate) const DELETE_ORIGIN_KIND_PAGE: Stmt = Stmt::new(
    "\
DELETE FROM __embedded_origin WHERE rowid IN (\
SELECT rowid FROM __embedded_origin WHERE generation = ? AND kind = ? LIMIT 256\
)",
    Plan::DeleteOriginKindPage,
);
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
pub(crate) const DELETE_UNREACHABLE_ORIGIN_PAYLOAD_PAGE: Stmt = Stmt::new(
    "\
DELETE FROM __embedded_origin_payload WHERE rowid IN (\
SELECT payload.rowid FROM __embedded_origin_payload AS payload \
LEFT JOIN temp.__embedded_origin_payload_reachable AS reachable \
ON reachable.hash = payload.hash \
WHERE reachable.hash IS NULL LIMIT 512\
)",
    Plan::DeleteUnreachablePayloadPage,
);
pub(crate) const HAS_UNREACHABLE_ORIGIN_PAYLOAD: Stmt = Stmt::new(
    "\
SELECT 1 FROM __embedded_origin_payload AS payload \
LEFT JOIN temp.__embedded_origin_payload_reachable AS reachable \
ON reachable.hash = payload.hash \
WHERE reachable.hash IS NULL LIMIT 1",
    Plan::HasUnreachablePayload,
);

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
        merge_fields: Vec::new(),
        local_fields: Vec::new(),
        document: None,
        indexes: Vec::new(),
    };
    manifest.push(generation_sql(&documents::create_doc_table(&probe), 1).into_owned());
    manifest.push(
        generation_sql(
            &documents::create_doc_index(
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

pub(crate) fn generation_layout_manifest() -> Vec<&'static str> {
    vec![
        super::ledger::CREATE_COMMITS,
        super::ledger::CREATE_META,
        super::ledger::CREATE_MUTATIONS,
        super::ledger::CREATE_COMMITS_MUTATION_INDEX,
        super::ledger::CREATE_BLOBS,
        super::revisions::CREATE_REVS,
        super::revisions::CREATE_DIRTY_HEADS,
        super::revisions::CREATE_DIRTY_HEADS_SEQ_INDEX,
        super::merge_state::CREATE_MANIFEST,
        super::merge_state::CREATE_CHANGE_VERSIONS,
        super::merge_state::CREATE_EFFECTS,
        super::merge_state::CREATE_CHECKPOINT,
        super::merge_state::CREATE_LOCAL_FIELDS,
        super::merge_state::CREATE_PROJECTION_ROOTS,
        super::merge_state::CREATE_PROJECTION_PAGES,
        super::merge_state::CREATE_PROJECTION_INDEX,
        super::merge_state::CREATE_PROJECTION_INDEX_LABEL,
        super::projections::CREATE_PROJECTIONS,
        super::projections::CREATE_PROJECTIONS_SERVER_INDEX,
        super::projections::CREATE_MEMBERSHIPS,
        super::projections::CREATE_MEMBERSHIPS_ROW_INDEX,
        super::projections::CREATE_RESULTS,
        super::replication::CREATE_REPLICAS,
        super::assets::CREATE_FILES,
        super::replication::CREATE_ID_MAPPINGS,
        super::replication::CREATE_ID_MAPPINGS_CONVEX_INDEX,
        super::replication::CREATE_ID_MAPPINGS_DELETED_INDEX,
        super::assets::CREATE_UPLOADS,
        super::replication::CREATE_REMOTE,
        super::replication::CREATE_REMOTE_PAGE_RECEIPTS,
        super::replication::CREATE_REMOTE_PAGE_ATTEMPTS,
        super::schedules::CREATE_SCHEDULES,
        super::schedules::CREATE_SCHEDULES_STATE_INDEX,
    ]
}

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
            } else if let Some(table) = token.strip_prefix("sqlite_autoindex_doc__") {
                output.push_str("sqlite_autoindex_");
                output.push_str(&prefix);
                output.push_str("doc__");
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

pub(crate) fn merge_repository_tables(generation: i64) -> [String; 3] {
    [
        generation_identifier(MERGE_MANIFEST, generation),
        generation_identifier(MERGE_EFFECTS, generation),
        generation_identifier(MERGE_CHECKPOINT, generation),
    ]
}

pub(crate) fn replica_table(generation: i64) -> String {
    generation_identifier(REPLICAS, generation)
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
            generation_sql(
                "SELECT * FROM doc__issues INDEXED BY ix__issues__by_state",
                7
            ),
            "SELECT * FROM g7__doc__issues INDEXED BY g7__ix__issues__by_state"
        );
        assert_eq!(
            generation_sql(
                "SELECT * FROM doc__issues INDEXED BY sqlite_autoindex_doc__issues_1",
                7,
            ),
            "SELECT * FROM g7__doc__issues INDEXED BY sqlite_autoindex_g7__doc__issues_1"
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
