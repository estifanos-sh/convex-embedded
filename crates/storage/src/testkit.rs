#![allow(clippy::must_use_candidate)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::crdt::CrdtField;
use crate::{
    ColValue, ColumnDef, CommitOptions, CommitResult, CountSpec, CrdtFieldKind,
    CrdtMaterializedReadRequest, CrdtMaterializedReadResult, DocWrite, EmbeddedStore, IndexDef,
    MigrationCandidate, Page, ReadSpec, RevState, StorageError, StoreSchema, TableDef,
    TablePlacement, WriteBatch,
};

/// A logical clock far above any wall-minted HLC value, for records that must win LWW in tests.
pub const DOMINATING_CLOCK: f64 = 4.0e15;

pub fn prepare_migration(
    store: &EmbeddedStore,
    schema: &StoreSchema,
) -> Result<MigrationCandidate, StorageError> {
    let mut candidate = store.migration_prepare(schema)?;
    while let Some(generation) = candidate.cleanup_generation {
        while !store.migration_delete_step(generation)?.done {}
        candidate = store.migration_prepare(schema)?;
    }
    if candidate.required {
        while !store
            .migration_copy_step(candidate.candidate_generation)?
            .done
        {}
    }
    Ok(candidate)
}

pub fn bind_migration(
    store: &EmbeddedStore,
    schema: &StoreSchema,
    generation: i64,
) -> Result<(), StorageError> {
    store.migration_bind_prepare(schema, generation)?;
    while !store.migration_materialize_step(generation)?.done {}
    Ok(())
}

pub fn cutover_migration(
    store: &EmbeddedStore,
    schema: &StoreSchema,
    generation: i64,
) -> Result<(), StorageError> {
    store.migration_finalize_prepare(schema, generation)?;
    store.migration_bind_prepare(schema, generation)?;
    let materialization: Result<(), StorageError> = (|| {
        while !store.migration_materialize_step(generation)?.done {}
        Ok(())
    })();
    let unbind = store.migration_unbind();
    materialization?;
    unbind?;
    store.migration_cutover(schema, generation)
}

pub fn crdt_lineage_ensure(
    store: &EmbeddedStore,
    table: &str,
    row_id: &str,
    field: &str,
) -> Result<merge::checkpoint::CausalScope, StorageError> {
    store.crdt_lineage_ensure(table, row_id, field)
}

pub fn crdt_lineage_read(
    store: &EmbeddedStore,
    table: &str,
    row_id: &str,
    field: &str,
) -> Result<Option<merge::checkpoint::CausalScope>, StorageError> {
    store.crdt_lineage_read(table, row_id, field)
}

pub fn crdt_lineage_rekey(
    store: &EmbeddedStore,
    table: &str,
    from: &str,
    to: &str,
) -> Result<(), StorageError> {
    store.crdt_lineage_rekey_for_testkit(table, from, to)
}

pub fn crdt_hydrated_cache_clear(store: &EmbeddedStore) {
    store.crdt_hydrated_cache_clear_for_testkit();
}

pub fn crdt_hydrated_cache_len(store: &EmbeddedStore) -> usize {
    store.crdt_hydrated_cache_len_for_testkit()
}

/// Full hydrations the store has performed since it opened.
#[must_use]
pub fn crdt_hydrations(store: &EmbeddedStore) -> usize {
    store.crdt_hydrations_for_testkit()
}

pub fn replica_id_read(store: &EmbeddedStore) -> Result<[u8; 16], StorageError> {
    store.replica_id()
}

pub fn replica_raw_read(store: &EmbeddedStore) -> Result<Option<Vec<u8>>, StorageError> {
    store.replica_raw_read_for_testkit()
}

pub fn replica_raw_write(store: &EmbeddedStore, bytes: &[u8]) -> Result<(), StorageError> {
    store.replica_raw_write_for_testkit(bytes)
}

pub fn replica_raw_delete(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.replica_raw_delete_for_testkit()
}

pub fn crdt_read_transaction(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.crdt_read_transaction_for_testkit()
}

pub fn crdt_read_metadata(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.crdt_read_metadata_for_testkit()
}

pub fn crdt_forked_field(
    store: &EmbeddedStore,
    table: &str,
    row_id: &str,
    field: &str,
) -> Result<Option<CrdtField>, StorageError> {
    store.crdt_forked_field_for_testkit(table, row_id, field)
}

pub struct CrdtMaterializedReaderFixture {
    field: CrdtField,
    kind: CrdtFieldKind,
    scope: merge::checkpoint::CausalScope,
    version: i64,
}

impl CrdtMaterializedReaderFixture {
    pub fn execute(
        &self,
        request: CrdtMaterializedReadRequest,
    ) -> Result<CrdtMaterializedReadResult, StorageError> {
        crate::crdt::CrdtMaterializedReader::new(
            &self.field,
            self.kind,
            self.scope,
            self.version,
            [0x71; 32],
        )
        .execute(request)
    }
}

pub fn crdt_materialized_reader_fixture(
    store: &EmbeddedStore,
    table: &str,
    row_id: &str,
    field: &str,
) -> Result<Option<CrdtMaterializedReaderFixture>, StorageError> {
    let Some(manifest) = store.crdt_manifest_read(table, row_id, field)? else {
        return Ok(None);
    };
    let Some(scope) = crdt_lineage_read(store, table, row_id, field)? else {
        return Ok(None);
    };
    let Some(field) = store.crdt_field_hydrate(table, row_id, field, 128, 1024 * 1024)? else {
        return Ok(None);
    };
    Ok(Some(CrdtMaterializedReaderFixture {
        field,
        kind: manifest.kind,
        scope,
        version: manifest.version,
    }))
}

pub fn install_crdt_insert_provenance(
    store: &EmbeddedStore,
    table: &str,
    row_id: &str,
    field: &str,
    identity_key: &[u8; 32],
    mutation_id: &str,
    insert_ordinal: u32,
) -> Result<(), StorageError> {
    store.install_crdt_insert_provenance_for_testkit(
        table,
        row_id,
        field,
        identity_key,
        mutation_id,
        insert_ordinal,
    )
}

pub fn dominating_clock() -> Option<f64> {
    Some(DOMINATING_CLOCK)
}

/// A unique temp db path, with any stale WAL/SHM sidecar files removed first. The process id plus a
/// monotonic counter make the name collision-free even when concurrent tests across crates pass the
/// same `name`.
pub fn tmp_path(name: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let unique = format!(
        "{}-{}-{name}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let p = std::env::temp_dir().join(&unique);
    for suffix in ["", "-wal", "-shm"] {
        std::fs::remove_file(p.with_file_name(format!("{unique}{suffix}"))).ok();
    }
    p
}

/// `issues` with a `by_status` index, plus a column-less `t`.
pub fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![
            TableDef {
                name: "issues".into(),
                placement: TablePlacement::Replicated,
                local_fields: vec![],
                columns: vec![ColumnDef {
                    name: "status".into(),
                    field: None,
                }],
                crdt_fields: vec![],
                document: None,
                indexes: vec![IndexDef {
                    name: "by_status".into(),
                    fields: vec!["status".into()],
                    columns: None,
                }],
            },
            TableDef {
                name: "t".into(),
                placement: TablePlacement::Replicated,
                local_fields: vec![],
                columns: vec![],
                crdt_fields: vec![],
                document: None,
                indexes: vec![],
            },
        ],
    }
}

/// A single `flags` table with a boolean `active` column/index.
pub fn bool_schema() -> StoreSchema {
    StoreSchema {
        hash: "1".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "flags".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![ColumnDef {
                name: "active".into(),
                field: None,
            }],
            crdt_fields: vec![],
            document: None,
            indexes: vec![IndexDef {
                name: "by_active".into(),
                fields: vec!["active".into()],
                columns: None,
            }],
        }],
    }
}

/// A `users` table whose index columns are aliased to Convex field paths.
pub fn alias_schema() -> StoreSchema {
    StoreSchema {
        hash: "2".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "users".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![ColumnDef {
                name: "idx_profile_email".into(),
                field: Some("profile.email".into()),
            }],
            crdt_fields: vec![],
            document: None,
            indexes: vec![
                IndexDef {
                    name: "by_email".into(),
                    fields: vec!["profile.email".into(), "_creationTime".into()],
                    columns: Some(vec!["idx_profile_email".into(), "creation_time_ms".into()]),
                },
                IndexDef {
                    name: "by_creation_time".into(),
                    fields: vec!["_creationTime".into()],
                    columns: Some(vec!["creation_time_ms".into()]),
                },
                IndexDef {
                    name: "by_id".into(),
                    fields: vec!["_id".into()],
                    columns: Some(vec!["id".into()]),
                },
            ],
        }],
    }
}

/// A two-column `issues` table used by the SQL-shape tests.
pub fn sql_table() -> TableDef {
    TableDef {
        name: "issues".to_owned(),
        placement: TablePlacement::Replicated,
        local_fields: vec![],
        columns: vec![
            ColumnDef {
                field: None,
                name: "status".to_owned(),
            },
            ColumnDef {
                field: None,
                name: "rank".to_owned(),
            },
        ],
        crdt_fields: vec![],
        document: None,
        indexes: vec![IndexDef {
            columns: None,
            fields: vec!["status".to_owned(), "rank".to_owned()],
            name: "by_status_rank".to_owned(),
        }],
    }
}

/// A single `vals` table with one indexed `v` column — for total-order/key tests.
pub fn vals_schema() -> StoreSchema {
    StoreSchema {
        hash: "3".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "vals".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![ColumnDef {
                name: "v".into(),
                field: None,
            }],
            crdt_fields: vec![],
            document: None,
            indexes: vec![IndexDef {
                name: "by_v".into(),
                fields: vec!["v".into()],
                columns: None,
            }],
        }],
    }
}

/// Parse a page's JSON text into documents.
pub fn parse_docs(page: &Page) -> Vec<serde_json::Value> {
    serde_json::from_str(&page.text).expect("doc page text is valid JSON")
}

/// The `_id`s of a page, in page order.
pub fn doc_ids(page: &Page) -> Vec<String> {
    parse_docs(page)
        .into_iter()
        .map(|doc| doc["_id"].as_str().expect("doc has _id").to_owned())
        .collect()
}

/// Read a single document as JSON.
pub fn read_doc(store: &EmbeddedStore, table: &str, id: &str) -> Option<serde_json::Value> {
    store
        .doc_read(table, id)
        .unwrap()
        .map(|text| serde_json::from_str(&text).expect("doc text is valid JSON"))
}

/// Commit a batch with default (local) options.
pub fn commit(store: &EmbeddedStore, batch: WriteBatch) -> CommitResult {
    store.commit(batch, &CommitOptions::default()).unwrap()
}

/// A `users` `doc_write` carrying a profile email.
pub fn user(store: &EmbeddedStore, id: &str, email: &str) -> DocWrite {
    DocWrite {
        table: "users".into(),
        id: id.into(),
        data: format!(r#"{{"profile":{{"email":"{email}"}}}}"#),
        cols: vec![("idx_profile_email".into(), ColValue::Text(email.into()))],
        creation_time: store.clock_read().unwrap(),
    }
}

/// A `users` `doc_write` with no email column.
pub fn user_without_email(store: &EmbeddedStore, id: &str) -> DocWrite {
    DocWrite {
        table: "users".into(),
        id: id.into(),
        data: r#"{"profile":{}}"#.into(),
        cols: vec![],
        creation_time: store.clock_read().unwrap(),
    }
}

/// An `issues` `doc_write` with a fresh monotonic creation time.
pub fn issue(store: &EmbeddedStore, id: &str, title: &str, status: &str) -> DocWrite {
    DocWrite {
        table: "issues".into(),
        id: id.into(),
        data: format!(r#"{{"title":"{title}"}}"#),
        cols: vec![("status".into(), ColValue::Text(status.into()))],
        creation_time: store.clock_read().unwrap(),
    }
}

/// A `flags` `doc_write` with the given boolean column value.
pub fn flag(store: &EmbeddedStore, id: &str, active: ColValue) -> DocWrite {
    DocWrite {
        table: "flags".into(),
        id: id.into(),
        data: r#"{"active":true}"#.into(),
        cols: vec![("active".into(), active)],
        creation_time: store.clock_read().unwrap(),
    }
}

/// A write batch of `doc_writes` only.
pub fn doc_writes(rows: Vec<DocWrite>) -> WriteBatch {
    WriteBatch {
        doc_writes: rows,
        local_field_writes: vec![],
        local_field_deletes: vec![],
        crdt_ops: vec![],
        crdt_restores: vec![],
        deletes: vec![],
        fresh_ids: vec![],
        data_only_ids: vec![],
        commit_ts_doc_writes: vec![],
        commit_ts_local_field_writes: vec![],
        id_mappings: vec![],
        schedules: vec![],
    }
}

/// Walk an entire scan through its cursor chain at the given page size, returning every id in page
/// order and asserting page-size invariants along the way.
pub fn paged_ids(store: &EmbeddedStore, spec: &ReadSpec, page_size: usize) -> Vec<String> {
    let mut ids = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = store
            .doc_page_read(&ReadSpec {
                page_size: Some(page_size),
                cursor: cursor.clone(),
                ..spec.clone()
            })
            .unwrap();
        let page_ids = doc_ids(&page);
        assert!(page_ids.len() <= page_size);
        if page.cursor.is_some() {
            assert_eq!(page_ids.len(), page_size);
        }
        ids.extend(page_ids);
        match page.cursor {
            Some(next) => cursor = Some(next),
            None => return ids,
        }
    }
}

/// Arm the driver to fail the next commit — fault injection for rollback tests.
pub fn fail_next_commit() {
    crate::driver::fail_next_commit();
}

pub fn fail_next_crdt_publish() {
    crate::store::fail_next_crdt_publish();
}

pub struct CrdtGroupRequest {
    pub effect_id: String,
    pub actor_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: CrdtFieldKind,
    pub created_time: i64,
}

pub struct CrdtGroupDraft(crate::store::CrdtGroupDraft);

pub struct CrdtPublishedGroup {
    pub group_id: merge::GroupId,
    pub operation_ids: Vec<merge::OperationId>,
}

impl CrdtGroupDraft {
    pub const fn group_id(&self) -> &merge::GroupId {
        self.0.group_id()
    }

    pub fn container_create(
        &mut self,
        kind: merge::protocol::ContainerKind,
    ) -> Result<merge::ContainerId, StorageError> {
        self.0.container_create(kind)
    }

    pub fn container_value(
        &self,
        container: &merge::ContainerId,
    ) -> Result<merge::protocol::CanonicalValue, StorageError> {
        self.0.container_value(container)
    }

    pub fn map_assign(
        &mut self,
        container: Option<&merge::ContainerId>,
        key: impl Into<String>,
        value: merge::protocol::CanonicalValue,
    ) -> Result<merge::OperationId, StorageError> {
        self.0.map_assign(container, key, value)
    }

    pub fn tree_insert(
        &mut self,
        container: &merge::ContainerId,
        parent: Option<&merge::NodeId>,
        after: Option<&merge::NodeId>,
        value: merge::protocol::CanonicalValue,
    ) -> Result<merge::NodeId, StorageError> {
        self.0.tree_insert(container, parent, after, value)
    }

    pub fn text_insert(
        &mut self,
        container: &merge::ContainerId,
        after: Option<&merge::ScalarId>,
        text: impl Into<String>,
    ) -> Result<merge::TextInsertion, StorageError> {
        self.0.text_insert(container, after, text)
    }

    pub fn text_mark_assign(
        &mut self,
        container: &merge::ContainerId,
        scalars: &[merge::ScalarId],
        key: impl Into<String>,
        value: merge::protocol::CanonicalValue,
        affinity: merge::protocol::TextMarkAffinity,
    ) -> Result<merge::OperationId, StorageError> {
        self.0
            .text_mark_assign(Some(container), scalars, key, value, affinity)
    }
}

pub fn crdt_group_begin(
    store: &EmbeddedStore,
    request: CrdtGroupRequest,
) -> Result<CrdtGroupDraft, StorageError> {
    store
        .crdt_group_begin(crate::store::CrdtGroupRequest {
            effect_id: request.effect_id,
            actor_id: request.actor_id,
            table: request.table,
            row_id: request.row_id,
            field: request.field,
            kind: request.kind,
            created_time: request.created_time,
        })
        .map(CrdtGroupDraft)
}

pub fn crdt_group_publish(
    store: &EmbeddedStore,
    draft: CrdtGroupDraft,
) -> Result<CrdtPublishedGroup, StorageError> {
    store
        .crdt_group_publish(draft.0)
        .map(|published| CrdtPublishedGroup {
            group_id: published.group_id,
            operation_ids: published.operation_ids,
        })
}

pub fn crdt_encoded_group(group_id: crate::CrdtToken, update: Vec<u8>) -> crate::CrdtEncodedGroup {
    crate::CrdtEncodedGroup::new(group_id, update)
}

pub fn set_crdt_actor_draws(draws: Vec<[u8; 16]>) {
    crate::store::set_crdt_actor_draws(draws);
}

pub fn crdt_writer_record_encode(actor: [u8; 16], next_counter: Option<u64>) -> (Vec<u8>, String) {
    crate::store::crdt_writer_record_encode(actor, next_counter)
}

pub fn crdt_writer_record_read(
    store: &EmbeddedStore,
    table: &str,
    row_id: &str,
    field: &str,
    epoch: i64,
) -> Result<Option<(Vec<u8>, String)>, StorageError> {
    store.crdt_writer_record_read_for_testkit(table, row_id, field, epoch)
}

pub fn crdt_writer_record_write(
    store: &EmbeddedStore,
    table: &str,
    row_id: &str,
    field: &str,
    epoch: i64,
    actor: [u8; 16],
    next_counter: Option<u64>,
) -> Result<(), StorageError> {
    store.crdt_writer_record_write_for_testkit(table, row_id, field, epoch, actor, next_counter)
}

pub fn crdt_writer_record_raw_read(
    store: &EmbeddedStore,
    table: &str,
    row_id: &str,
    field: &str,
    epoch: i64,
) -> Result<Option<Vec<u8>>, StorageError> {
    store.crdt_writer_record_raw_read_for_testkit(table, row_id, field, epoch)
}

pub fn crdt_writer_record_raw_write(
    store: &EmbeddedStore,
    table: &str,
    row_id: &str,
    field: &str,
    epoch: i64,
    encoded: &[u8],
) -> Result<(), StorageError> {
    store.crdt_writer_record_raw_write_for_testkit(table, row_id, field, epoch, encoded)
}

/// Materialize the document a rev projects to, or `None` for a tombstone (crdt internals).
pub fn rev_doc_read(state: &RevState, document_id: &str) -> Result<Option<String>, StorageError> {
    crate::crdt::rev_doc_read(state, document_id)
}

/// Decode a keyset cursor against an expected scan shape (sql internals).
pub fn decode_cursor(cursor: &str, expected_shape: &str) -> Result<Vec<ColValue>, StorageError> {
    crate::sql::documents::decode_cursor(cursor, expected_shape)
}

/// Encode a keyset cursor for the given scan shape (sql internals) — paired with [`decode_cursor`]
/// for round-trip property tests.
pub fn encode_cursor(shape: &str, values: &[ColValue]) -> String {
    crate::sql::documents::encode_cursor(shape, values)
}

/// A read-only view of a compiled plan: the SQL text and whether its bounds are exact.
pub struct ReadPlanView {
    pub sql: String,
    pub exact: bool,
}

pub fn create_commits() -> &'static str {
    crate::sql::ledger::create_commits()
}

pub fn create_commits_mutation_index() -> &'static str {
    crate::sql::ledger::create_commits_mutation_index()
}

pub fn create_doc_table(def: &TableDef) -> String {
    crate::sql::documents::create_doc_table(def)
}

pub fn create_doc_index(
    table: &str,
    name: &str,
    columns: &[String],
) -> Result<String, StorageError> {
    crate::sql::documents::create_doc_index(table, name, columns)
}

pub fn write_doc(def: &TableDef) -> String {
    crate::sql::documents::write_doc(def)
}

pub fn read_deleted_id_mappings_sql() -> &'static str {
    crate::sql::replication::read_deleted_id_mappings_by_convex_id()
}

pub fn read_doc_sql(table: &str) -> String {
    crate::sql::documents::read_doc(table)
}

pub fn generation_sql(sql: &str) -> String {
    crate::sql::bootstrap::generation_sql(sql, 1).into_owned()
}

/// Point-read SQL on the internal tables that share the composite-PK mis-planning hazard, exposed so
/// the `explain` regression test can assert their query plans seek the intended index.
pub fn read_projection_sql() -> &'static str {
    crate::sql::projections::read_projection()
}

/// Scheduler pump SQL, exposed so the `explain` regression test can assert the wake-time queries
/// seek the state partition instead of walking the identity partition, and that the point read
/// still seeks the composite primary key now that a secondary index shares its leading column.
pub fn schedule_next_state_due_sql() -> &'static str {
    crate::sql::schedules::schedule_next_state_due()
}

pub fn schedule_next_state_lease_sql() -> &'static str {
    crate::sql::schedules::schedule_next_state_lease()
}

pub fn read_schedule_sql() -> &'static str {
    crate::sql::schedules::read_schedule()
}

pub fn read_schedules_sql() -> &'static str {
    crate::sql::schedules::read_schedules()
}

pub fn delete_projection_row_sql() -> &'static str {
    crate::sql::projections::delete_projection_row()
}

/// Compile a page read and return its SQL view (Docs projection).
pub fn page_plan(
    spec: &ReadSpec,
    table: &TableDef,
    resume: bool,
) -> Result<ReadPlanView, StorageError> {
    let plan = crate::sql::documents::compile_page_read(
        spec,
        table,
        crate::sql::documents::Projection::Docs,
        resume,
    )?;
    Ok(ReadPlanView {
        sql: plan.sql,
        exact: plan.exact,
    })
}

/// Compile a count read and return its SQL view.
pub fn count_plan(spec: &CountSpec, table: &TableDef) -> Result<ReadPlanView, StorageError> {
    let plan = crate::sql::documents::compile_count(spec, table)?;
    Ok(ReadPlanView {
        sql: plan.sql,
        exact: plan.exact,
    })
}

/// Open-path watermark SQL, exposed so the `explain` regression test can assert these reads never
/// degrade back into an `identity_key`-partition scan.
pub fn doc_watermark_sql(table: &str) -> String {
    crate::sql::documents::doc_watermark(table)
}

pub fn max_commit_seq_sql() -> &'static str {
    crate::sql::ledger::max_commit_seq()
}
