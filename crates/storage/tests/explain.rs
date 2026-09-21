//! Regression guard: every point read/delete keyed on a composite PRIMARY KEY must seek that key,
//! not scan the partition.
//!
//! turso 0.7 mis-costs the composite `PRIMARY KEY` auto-index against any FULL secondary index that
//! shares the PK's leading column(s): given a free choice it seeks only the shared prefix and
//! residual-filters the remaining key columns across the whole `identity_key` partition — an O(rows)
//! scan on the hottest paths.
//!
//! Two fixes share one mechanism (`INDEXED BY`). Doc tables (`by_v`, the always-present
//! `by_creation_time`, …) build an explicit `by_id` index that `read_doc` pins — storage format 18.
//! Internal tables with overlapping secondary indexes pin the PK auto-index
//! `sqlite_autoindex_<table>_1` directly, with no schema change. These tests prepare the exact SQL
//! and assert the plan seeks every constrained key column and never falls back to the wrong index.
//!
//! Run with: `cargo test -p storage --features testkit --test explain -- --nocapture`
#![cfg(feature = "testkit")]

use std::sync::Arc;

use storage::testkit;
use storage::{
    Bound, ColValue, ColumnDef, CommitOptions, CountSpec, DocWrite, EmbeddedStore, IndexDef,
    ScheduledFunctionKind, ScheduledJob, ScheduledState, StoreSchema, TableDef, TablePlacement,
    WriteBatch,
};
use turso_core::{
    Connection, Database, DatabaseOpts, OpenFlags, PlatformIO, StepResult, Value, IO,
};

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "vals".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![ColumnDef {
                name: "v".into(),
                field: None,
            }],
            merge_fields: vec![],
            document: None,
            indexes: vec![IndexDef {
                name: "by_v".into(),
                fields: vec!["v".into()],
                columns: None,
            }],
        }],
    }
}

fn db_path(tag: &str) -> std::path::PathBuf {
    let name = format!("explain_diag_{}_{tag}.db", std::process::id());
    let path = std::env::temp_dir().join(&name);
    for suffix in ["", "-wal", "-shm"] {
        std::fs::remove_file(path.with_file_name(format!("{name}{suffix}"))).ok();
    }
    path
}

fn seeded(path: &std::path::Path, rows: usize) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let doc_writes: Vec<DocWrite> = (0..rows)
        .map(|i| DocWrite {
            table: "vals".into(),
            id: format!("r{i:08}"),
            data: r#"{"v":0}"#.into(),
            cols: vec![("v".into(), ColValue::Integer(i64::try_from(i).unwrap()))],
            creation_time: store.clock().read().unwrap(),
        })
        .collect();
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: Vec::new(),
                merge_restores: vec![],
                local_field_writes: vec![],
                local_field_deletes: vec![],
                doc_writes,
                deletes: vec![],
                fresh_ids: vec![],
                data_only_ids: vec![],
                commit_ts_doc_writes: vec![],
                commit_ts_local_field_writes: vec![],
                id_mappings: vec![],
                schedules: vec![],
            },
            &CommitOptions::remote(),
        )
        .unwrap();
    store
}

/// A raw turso connection to the db file the store just wrote (reads its WAL).
fn raw_conn(path: &std::path::Path) -> (Arc<dyn IO>, Arc<Database>, Arc<Connection>) {
    let io: Arc<dyn IO> = Arc::new(PlatformIO::new().unwrap());
    let db = Database::open_file_with_flags(
        io.clone(),
        path.to_str().unwrap(),
        OpenFlags::Create,
        DatabaseOpts::new().with_custom_types(true),
        None,
    )
    .unwrap();
    let conn = db.connect().unwrap();
    (io, db, conn)
}

fn rows(io: &Arc<dyn IO>, conn: &Arc<Connection>, sql: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut stmt = conn.prepare(sql).unwrap();
    loop {
        match stmt.step().unwrap() {
            StepResult::Done => break,
            StepResult::IO | StepResult::Yield => {
                io.step().unwrap();
            }
            StepResult::Row => {
                let row = stmt.row().expect("row");
                out.push(
                    (0..stmt.num_columns())
                        .map(|i| text_of(row.get_value(i)))
                        .collect(),
                );
            }
            StepResult::Interrupt | StepResult::Busy => panic!("busy/interrupt on: {sql}"),
        }
    }
    out
}

fn text_of(v: &Value) -> String {
    match v {
        Value::Text(t) => t.as_str().to_owned(),
        other => format!("{other:?}"),
    }
}

/// The `detail` column (index 3) of every `EXPLAIN QUERY PLAN` row, joined.
fn plan(io: &Arc<dyn IO>, conn: &Arc<Connection>, sql: &str) -> String {
    rows(io, conn, &format!("EXPLAIN QUERY PLAN {sql}"))
        .into_iter()
        .map(|r| r.into_iter().last().unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" / ")
}

#[test]
fn point_read_seeks_by_id_index() {
    let path = db_path("point");
    let store = seeded(&path, 5_000);
    assert!(store.doc().read("vals", "r00002500").unwrap().is_some());

    let (io, _db, conn) = raw_conn(&path);

    let docs_table = testkit::generation_sql("doc__vals");
    println!("\nindexes on {docs_table}:");
    for r in rows(
        &io,
        &conn,
        &format!(
            "SELECT type, name FROM sqlite_master WHERE tbl_name = '{docs_table}' AND type IN ('index','table') ORDER BY type, name"
        ),
    ) {
        println!("  {}", r.join("  "));
    }

    let read_sql = testkit::generation_sql(&testkit::read_doc_sql("vals"));
    let point = plan(&io, &conn, &read_sql);
    println!("\npoint read plan:\n  {read_sql}\n  -> {point}");

    let lower = point.to_lowercase();
    assert!(
        lower.contains("id=?") && lower.contains("identity_key=?"),
        "point read no longer seeks (identity_key, id): {point}"
    );
    assert!(
        !lower.contains("scan doc__vals"),
        "point read fell back to a table scan: {point}"
    );
}

#[test]
fn count_plans_stay_index_backed() {
    let path = db_path("count");
    let store = seeded(&path, 5_000);
    assert_eq!(
        store
            .doc()
            .count()
            .read(&CountSpec {
                table: "vals".into(),
                index: Some("by_v".into()),
                bounds: None,
            })
            .unwrap(),
        Some(5_000)
    );

    let (io, _db, conn) = raw_conn(&path);
    let table = schema().tables.into_iter().next().unwrap();
    let cases = [
        (
            "COUNT_NO_INDEX",
            CountSpec {
                table: "vals".into(),
                index: None,
                bounds: None,
            },
            None,
        ),
        (
            "COUNT_BY_V_ALL",
            CountSpec {
                table: "vals".into(),
                index: Some("by_v".into()),
                bounds: None,
            },
            Some("ix__vals__by_v"),
        ),
        (
            "COUNT_BY_V_SELECTIVE",
            CountSpec {
                table: "vals".into(),
                index: Some("by_v".into()),
                bounds: Some(vec![Bound::Range {
                    lower: Some(ColValue::Integer(2_000)),
                    lower_inclusive: true,
                    upper: Some(ColValue::Integer(2_050)),
                    upper_inclusive: false,
                }]),
            },
            Some("ix__vals__by_v"),
        ),
    ];

    for (label, spec, expected_index) in cases {
        let sql = testkit::generation_sql(&testkit::count_plan(&spec, &table).unwrap().sql);
        let p = plan(&io, &conn, &sql);
        println!("\n{label}:\n  {sql}\n  -> {p}");
        let lower = p.to_lowercase();
        assert!(
            !lower.contains("scan doc__vals"),
            "{label} count fell back to a table scan: {p}"
        );
        if let Some(index) = expected_index {
            assert!(
                lower.contains(index),
                "{label} did not use the requested index {index}: {p}"
            );
        }
    }
}

/// A store with the internal tables (and their secondary indexes) created but no rows. The turso
/// planner chooses an index from schema heuristics, not row counts (no `ANALYZE` is run), and the
/// `INDEXED BY` hint forces the choice regardless — so an empty store exercises the exact plan that
/// ships.
fn setup_only(path: &std::path::Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
}

#[test]
fn internal_point_reads_seek_pk_autoindex() {
    let path = db_path("internal");
    let store = setup_only(&path);
    drop(store);

    let (io, _db, conn) = raw_conn(&path);

    let cases = [
        (
            "READ_PROJECTION",
            testkit::generation_sql(testkit::read_projection_sql()),
            testkit::generation_sql("__embedded_projections"),
            &["identity_key=?", "table_name=?", "document_id=?"],
            testkit::generation_sql("ix__embedded_projections__seen"),
        ),
        (
            "DELETE_PROJECTION_ROW",
            testkit::generation_sql(testkit::delete_projection_row_sql()),
            testkit::generation_sql("__embedded_projections"),
            &["identity_key=?", "table_name=?", "document_id=?"],
            testkit::generation_sql("ix__embedded_projections__seen"),
        ),
    ];

    for (label, sql, table, keys, wrong_index) in cases {
        let autoindex = format!("sqlite_autoindex_{table}_1");
        let p = plan(&io, &conn, &sql);
        println!("\n{label}:\n  {sql}\n  -> {p}");
        let lower = p.to_lowercase();
        assert!(
            lower.contains(&autoindex),
            "{label} does not seek the PK auto-index {autoindex}: {p}"
        );
        for key in keys {
            assert!(
                lower.contains(key),
                "{label} no longer constrains {key} in the seek: {p}"
            );
        }
        assert!(
            !lower.contains(&wrong_index.to_lowercase()),
            "{label} still uses the mis-costed secondary index {wrong_index}: {p}"
        );
        assert!(
            !lower.contains(&format!("scan {table}")),
            "{label} fell back to a partition scan: {p}"
        );
    }
}

#[test]
fn deleted_id_mapping_read_seeks_the_deleted_partial_index() {
    let path = db_path("deleted-mapping");
    let _store = seeded(&path, 100);
    let (io, _db, conn) = raw_conn(&path);
    let read_sql = testkit::generation_sql(testkit::read_deleted_id_mappings_sql());
    let point = plan(&io, &conn, &read_sql);
    println!("\ndeleted-mapping read plan:\n  {read_sql}\n  -> {point}");
    let lower = point.to_lowercase();
    assert!(
        lower.contains(&testkit::generation_sql(
            "ix__embedded_id_mappings__convex_deleted"
        )),
        "deleted-mapping read does not seek the deleted partial index: {point}"
    );
}

/// The open path's two watermark reads. `MAX(creation_time_ms)` is the reason `EmbeddedStore`
/// keeps a durable creation-time floor instead of recomputing one: no doc index leads with
/// `creation_time_ms` (`by_id` is `(identity_key, id)`, a user index is
/// `(identity_key, …fields, creation_time_ms, id)`), so the aggregate seeks only the
/// `identity_key` prefix and then walks every entry in that partition — O(rows) on every open.
/// `max_commit_seq` shared the shape and has its own durable mark for the same reason. Three of
/// its four terms are safe because the column they take the MAX of leads an index:
/// `embedded_commits` PK `(identity_key, commit_seq)`, `ix__embedded_dirty_heads__seq`
/// `(identity_key, updated_commit_seq, …)`, and `embedded_remote` PK `(identity_key, watermark)`
/// under a bounded watermark range. `embedded_mutations` was the exception — its PK is
/// `(identity_key, mutation_id)`, so `commit_seq` is a payload column and the aggregate visited
/// every mutation in the partition, 15.8 ms over 40k against 0.3 ms at zero.
///
/// The union no longer runs on open (`tests/ledger.rs` asserts that on the statements issued), but
/// it is still the answer `ledger_delete` needs — the newest sequence a row currently holds, which
/// is a different question from the highest this store has handed out. The index assertion below
/// therefore stays: it does not bless the mutation walk, it records that no index has been added
/// to answer it, which is what keeps the durable mark the right mechanism rather than a workaround
/// for a schema someone could change without noticing.
#[test]
fn open_watermark_reads_keep_their_planned_shape() {
    let path = db_path("watermark");
    let store = seeded(&path, 5_000);
    drop(store);
    let (io, _db, conn) = raw_conn(&path);

    let doc_sql = testkit::generation_sql(&testkit::doc_watermark_sql("vals"));
    let doc_plan = plan(&io, &conn, &doc_sql);
    println!("\nDOC_WATERMARK:\n  {doc_sql}\n  -> {doc_plan}");
    let lower = doc_plan.to_lowercase();
    assert!(
        lower.contains("identity_key=?"),
        "doc watermark no longer seeks the identity partition: {doc_plan}"
    );
    assert!(
        !lower.contains("creation_time_ms=?") && !lower.contains("creation_time_ms>"),
        "an index now answers MAX(creation_time_ms); the durable floor could become a scan again \
         only if this is re-evaluated deliberately: {doc_plan}"
    );

    let seq_sql = testkit::generation_sql(testkit::max_commit_seq_sql());
    let seq_plan = plan(&io, &conn, &seq_sql);
    println!("\nMAX_COMMIT_SEQ:\n  {seq_sql}\n  -> {seq_plan}");
    let indexes = rows(
        &io,
        &conn,
        &format!(
            "SELECT name, sql FROM sqlite_master WHERE tbl_name = '{}' AND type = 'index'",
            testkit::generation_sql("__embedded_mutations")
        ),
    );
    println!(
        "\nindexes on {}: {indexes:#?}",
        testkit::generation_sql("__embedded_mutations")
    );
    assert!(
        !indexes.iter().any(|row| {
            row.last().is_some_and(|sql| {
                sql.to_lowercase()
                    .contains("(\"identity_key\", \"commit_seq\"")
            })
        }),
        "an index now leads with (identity_key, commit_seq); max_commit_seq's mutation walk is \
         fixed and this comment and test should be retired: {indexes:#?}"
    );

    let seq_lower = seq_plan.to_lowercase();
    for table in [
        testkit::generation_sql("__embedded_commits"),
        testkit::generation_sql("__embedded_dirty_heads"),
        testkit::generation_sql("__embedded_mutations"),
        testkit::generation_sql("__embedded_remote"),
    ] {
        assert!(
            !seq_lower.contains(&format!("scan {table}")),
            "max_commit_seq fell back to a table scan on {table}: {seq_plan}"
        );
    }
}

/// Seeds `terminal` finished jobs plus one pending and one running job, the shape a long-lived
/// store reaches: the actionable set stays tiny while finished rows accumulate without bound.
fn seeded_schedules(path: &std::path::Path, terminal: usize) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let mut schedules: Vec<ScheduledJob> = (0..terminal)
        .map(|i| ScheduledJob {
            job_id: format!("done:{i:08}"),
            kind: ScheduledFunctionKind::Mutation,
            name: "tasks:run".into(),
            args: "{}".into(),
            due_time: 1_000_000 + i64::try_from(i).unwrap(),
            state: if i % 2 == 0 {
                ScheduledState::Complete
            } else {
                ScheduledState::Failed
            },
            created_time: 80,
            updated_time: 80,
        })
        .collect();
    schedules.push(ScheduledJob {
        job_id: "zpending".into(),
        kind: ScheduledFunctionKind::Mutation,
        name: "tasks:run".into(),
        args: "{}".into(),
        due_time: 9_000_000,
        state: ScheduledState::Pending,
        created_time: 80,
        updated_time: 80,
    });
    schedules.push(ScheduledJob {
        job_id: "zrunning".into(),
        kind: ScheduledFunctionKind::Mutation,
        name: "tasks:run".into(),
        args: "{}".into(),
        due_time: 8_000_000,
        state: ScheduledState::Running {
            lease_until: 8_500_000,
        },
        created_time: 80,
        updated_time: 80,
    });
    for chunk in schedules.chunks(2_000) {
        store
            .doc()
            .commit(
                WriteBatch {
                    schedules: chunk.to_vec(),
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .unwrap();
    }
    store
}

#[test]
fn scheduler_wake_queries_seek_the_state_partition() {
    let path = db_path("schedule_wake");
    let store = seeded_schedules(&path, 5_000);
    assert_eq!(store.schedule().wake().unwrap(), Some(8_500_001));

    let (io, _db, conn) = raw_conn(&path);
    let schedules_table = testkit::generation_sql("__embedded_schedules");
    println!("\nindexes on {schedules_table}:");
    let mut state_index = String::new();
    for r in rows(
        &io,
        &conn,
        &format!(
            "SELECT name, sql FROM sqlite_master WHERE tbl_name = '{schedules_table}' AND type = 'index' ORDER BY name"
        ),
    ) {
        println!("  {}", r.join("  "));
        if r[0].contains("by_state_due") {
            state_index = r[1].clone();
        }
    }

    // A plan naming the index proves only that the equality prefix is seekable. What makes the
    // minimum a seek rather than a walk of the state partition is where the aggregated column
    // sits: `due_time_ms` and `lease_until_ms` have to follow `(identity_key, state)` immediately,
    // so the first row of the seek range already carries the answer. Reorder them behind another
    // column and both wake queries silently become partition walks with an unchanged plan.
    assert!(
        state_index.contains(r#"("identity_key", "state", "due_time_ms", "lease_until_ms")"#),
        "the scheduler state index no longer orders the aggregated columns behind the equality prefix: {state_index}"
    );

    for (label, sql) in [
        (
            "SCHEDULE_NEXT_STATE_DUE",
            testkit::schedule_next_state_due_sql(),
        ),
        (
            "SCHEDULE_NEXT_STATE_LEASE",
            testkit::schedule_next_state_lease_sql(),
        ),
    ] {
        let statement = testkit::generation_sql(sql);
        let wake = plan(&io, &conn, &statement);
        println!("\n{label}:\n  {statement}\n  -> {wake}");
        let lower = wake.to_lowercase();
        assert!(
            lower.contains(&testkit::generation_sql(
                "ix__embedded_schedules__by_state_due"
            )),
            "{label} stopped using the scheduler state index: {wake}"
        );
        assert!(
            lower.contains("identity_key=?") && lower.contains("state=?"),
            "{label} no longer seeks (identity_key, state); it walks the partition again: {wake}"
        );
        assert!(
            !lower.contains(&format!("scan {schedules_table}")),
            "{label} fell back to a table scan: {wake}"
        );
    }

    // The state index leads with identity_key, the same column the composite PK leads with, which
    // is the shape this file's header records turso mis-costing. The point read pins the PK
    // auto-index so it keeps seeking both key columns.
    let point = testkit::generation_sql(testkit::read_schedule_sql());
    let point_plan = plan(&io, &conn, &point);
    println!("\nREAD_SCHEDULE:\n  {point}\n  -> {point_plan}");
    let point_lower = point_plan.to_lowercase();
    assert!(
        point_lower.contains("identity_key=?") && point_lower.contains("job_id=?"),
        "the schedule point read no longer seeks (identity_key, job_id): {point_plan}"
    );
    assert!(
        !point_lower.contains("ix__embedded_schedules__by_state_due"),
        "the schedule point read was captured by the state index: {point_plan}"
    );
}

#[test]
fn the_devtools_schedule_read_still_returns_every_row() {
    // The full read is deliberately unchanged: terminal rows are durable status the devtools
    // scheduler view renders, so this walk is the cost of showing them, not a defect to index away.
    let path = db_path("schedule_read_all");
    let store = seeded_schedules(&path, 1_000);
    let jobs = store.schedule().list().unwrap();
    assert_eq!(jobs.len(), 1_002);
    assert_eq!(
        jobs.iter()
            .filter(|job| matches!(job.state, ScheduledState::Complete | ScheduledState::Failed))
            .count(),
        1_000
    );

    let (io, _db, conn) = raw_conn(&path);
    let sql = testkit::generation_sql(testkit::read_schedules_sql());
    let read_plan = plan(&io, &conn, &sql);
    println!("\nREAD_SCHEDULES:\n  {sql}\n  -> {read_plan}");
    assert!(
        read_plan.to_lowercase().contains("identity_key=?"),
        "the devtools schedule read stopped seeking the identity partition: {read_plan}"
    );
}
