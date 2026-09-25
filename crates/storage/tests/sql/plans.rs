//! Regression guard: every point read/delete keyed on a composite PRIMARY KEY must seek that key,
//! not scan the partition.
//!
//! turso 0.7 mis-costs the composite `PRIMARY KEY` auto-index against any FULL secondary index that
//! shares the PK's leading column(s): given a free choice it seeks only the shared prefix and
//! residual-filters the remaining key columns across the whole `identity_key` partition — an O(rows)
//! scan on the hottest paths.
//!
//! Every such statement pins the PK auto-index `sqlite_autoindex_<table>_1` with `INDEXED BY`:
//! doc tables (whose `by_v`, the always-present `by_creation_time`, … share `identity_key`) and
//! internal tables alike. These tests prepare the exact SQL and assert the plan seeks every
//! constrained key column and never falls back to the wrong index.
//!
//! Run with: `cargo test -p storage --test sql plans -- --nocapture`

use std::sync::Arc;

fn generation_sql(sql: &str) -> String {
    sql::bootstrap::generation_sql(sql, 1).into_owned()
}

use storage::testkit::sql;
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
    storage::testkit::Scratch::path(&format!("explain_diag_{tag}.db"))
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
            &CommitOptions::decode(
                Some("remote"),
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                false,
            )
            .expect("remote options"),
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
fn point_read_seeks_the_primary_key() {
    let path = db_path("point");
    let store = seeded(&path, 5_000);
    assert!(store.doc().read("vals", "r00002500").unwrap().is_some());

    let (io, _db, conn) = raw_conn(&path);

    let docs_table = generation_sql("doc__vals");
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

    let read_sql = generation_sql(&sql::documents::read_doc("vals"));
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

/// Every document write maintains every index, so one that repeats the primary key's columns costs
/// a second B-tree insert per row and buys no plan.
#[test]
fn no_document_index_duplicates_the_primary_key() {
    let path = db_path("duplicate-key");
    let _store = seeded(&path, 10);
    let (io, _db, conn) = raw_conn(&path);
    let table = generation_sql("doc__vals");
    let duplicates: Vec<String> = rows(
        &io,
        &conn,
        &format!("SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = '{table}'"),
    )
    .into_iter()
    .map(|row| row[0].clone())
    .filter(|name| {
        !name.starts_with("sqlite_autoindex")
            && rows(&io, &conn, &format!("PRAGMA index_info(\"{name}\")"))
                .into_iter()
                .map(|row| row[2].clone())
                .eq(["identity_key", "id"])
    })
    .collect();
    assert!(
        duplicates.is_empty(),
        "{table} keeps indexes that duplicate its primary key: {duplicates:?}"
    );
}

/// The store writes a document's data as `serde_json` already wrote it, so a column type that
/// re-encodes it would parse and reserialise every row on every write.
#[test]
fn document_data_is_plain_text() {
    let path = db_path("plain-data");
    let _store = seeded(&path, 10);
    let (io, _db, conn) = raw_conn(&path);
    let table = generation_sql("doc__vals");
    let data = rows(&io, &conn, &format!("PRAGMA table_info(\"{table}\")"))
        .into_iter()
        .find(|row| row[1] == "data")
        .map(|row| row[2].clone());
    assert_eq!(
        data.as_deref(),
        Some("TEXT"),
        "{table}.data is not plain text"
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
        let sql = generation_sql(&sql::documents::compile_count(&spec, &table).unwrap().sql);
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
            generation_sql(sql::projections::READ_PROJECTION),
            generation_sql("__embedded_projections"),
            &["identity_key=?", "table_name=?", "document_id=?"],
            generation_sql("ix__embedded_projections__seen"),
        ),
        (
            "DELETE_PROJECTION_ROW",
            generation_sql(sql::projections::DELETE_PROJECTION_ROW),
            generation_sql("__embedded_projections"),
            &["identity_key=?", "table_name=?", "document_id=?"],
            generation_sql("ix__embedded_projections__seen"),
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

/// The statements a remote page issues per adopted row. Each seeks the secondary index built for
/// its key; without the `INDEXED BY` pin turso seeks the PK prefix and filters the partition, so a
/// pull of N rows into a store of M costs N×M.
#[test]
fn page_adoption_statements_seek_their_row_index() {
    let path = db_path("adoption");
    let store = setup_only(&path);
    drop(store);
    let (io, _db, conn) = raw_conn(&path);

    let cases = [
        (
            "READ_ID_MAPPING_BY_CONVEX_ID",
            generation_sql(sql::replication::READ_ID_MAPPING_BY_CONVEX_ID),
            generation_sql("ux__embedded_id_mappings__convex"),
            "convex_id=?",
        ),
        (
            "READ_MEMBERSHIP_SUBSCRIPTIONS_FOR_ROW",
            generation_sql(sql::projections::READ_MEMBERSHIP_SUBSCRIPTIONS_FOR_ROW),
            generation_sql("ix__embedded_memberships__row"),
            "server_document_id=?",
        ),
        (
            "READ_PROJECTION_HEAD_BY_SERVER",
            generation_sql(sql::projections::READ_PROJECTION_HEAD_BY_SERVER),
            generation_sql("ix__embedded_projections__server"),
            "server_document_id=?",
        ),
        (
            "DELETE_DOC",
            generation_sql(&sql::documents::delete_doc("vals")),
            generation_sql("sqlite_autoindex_doc__vals_1"),
            "id=?",
        ),
    ];
    for (label, sql, index, key) in cases {
        let p = plan(&io, &conn, &sql);
        println!("\n{label}:\n  {sql}\n  -> {p}");
        let lower = p.to_lowercase();
        assert!(
            lower.contains(&index.to_lowercase()) && lower.contains(key),
            "{label} does not seek {key} through {index}: {p}"
        );
    }
}

#[test]
fn deleted_id_mapping_read_seeks_the_deleted_partial_index() {
    let path = db_path("deleted-mapping");
    let _store = seeded(&path, 100);
    let (io, _db, conn) = raw_conn(&path);
    let read_sql = generation_sql(sql::replication::READ_DELETED_ID_MAPPINGS_BY_CONVEX_ID);
    let point = plan(&io, &conn, &read_sql);
    println!("\ndeleted-mapping read plan:\n  {read_sql}\n  -> {point}");
    let lower = point.to_lowercase();
    assert!(
        lower.contains(&generation_sql("ix__embedded_id_mappings__convex_deleted")),
        "deleted-mapping read does not seek the deleted partial index: {point}"
    );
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
    let sql = generation_sql(sql::schedules::READ_SCHEDULES);
    let read_plan = plan(&io, &conn, &sql);
    println!("\nREAD_SCHEDULES:\n  {sql}\n  -> {read_plan}");
    assert!(
        read_plan.to_lowercase().contains("identity_key=?"),
        "the devtools schedule read stopped seeking the identity partition: {read_plan}"
    );
}

/// Virtual-machine steps the per-field expired count takes, with `queued` other pushes queued.
fn expired_count_rows_read(queued: usize) -> (u64, String, String) {
    let path = db_path(&format!("expired-{queued}"));
    drop(setup_only(&path));
    let (io, _db, conn) = raw_conn(&path);
    let effects = generation_sql("__embedded_merge_effects");
    let remote = generation_sql("__embedded_remote");
    rows(
        &io,
        &conn,
        &format!(
            "INSERT INTO {effects} VALUES ('k', 'issues', 'a', 'body', 0, 'e', NULL, 'text', \
             '00', NULL, 'pending', NULL, X'00', 7)"
        ),
    );
    rows(
        &io,
        &conn,
        &format!("INSERT INTO {remote} VALUES ('k', 'push_envelope:z', 7, '{{}}', 1)"),
    );
    for index in 0..queued {
        let seq = 100 + index;
        rows(
            &io,
            &conn,
            &format!(
                "INSERT INTO {remote} VALUES ('k', 'push_envelope:o{index}', {seq}, '{{}}', 1)"
            ),
        );
    }
    let sql = generation_sql(sql::merge_state::COUNT_EXPIRED);
    let mut bound = String::new();
    let mut params = [
        "'k'",
        "'issues'",
        "'a'",
        "'body'",
        "0",
        "1000",
        "'push_envelope:'",
        "'push_envelope;'",
    ]
    .into_iter();
    for part in sql.split('?') {
        bound.push_str(part);
        if let Some(param) = params.next() {
            bound.push_str(param);
        }
    }
    let mut stmt = conn.prepare(&bound).unwrap();
    let mut count = String::new();
    loop {
        match stmt.step().unwrap() {
            StepResult::Done => break,
            StepResult::IO | StepResult::Yield => io.step().unwrap(),
            StepResult::Row => count = text_of(stmt.row().unwrap().get_value(0)),
            _ => panic!("the expired count was interrupted"),
        }
    }
    let read = stmt.stmt_status(turso_core::StatementStatusCounter::VmStep);
    (read, count, plan(&io, &conn, &bound))
}

/// A field's expired count reads that field's pending groups and their own pushes, however long
/// the queue of other pushes grows.
#[test]
fn the_expired_count_reads_only_its_fields_pushes() {
    let (small, count, plan) = expired_count_rows_read(8);
    let (large, larger_count, _) = expired_count_rows_read(2_000);
    println!("\nexpired count plan: {plan}\nsteps: {small} with 8 queued, {large} with 2000");
    assert_eq!(count, larger_count);
    assert!(count.contains("Integer(1)"), "{count}");
    assert_eq!(
        small, large,
        "the count takes the same steps whatever the queue holds"
    );
    assert!(
        plan.to_lowercase()
            .contains(&generation_sql("ix__embedded_remote__queued")),
        "{plan}"
    );
}
