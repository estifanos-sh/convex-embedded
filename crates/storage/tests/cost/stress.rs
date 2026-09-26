//! Candidate migration and result-path gates, counted in SQL engine keys.
#![cfg(feature = "testkit")]

use std::time::Instant;

use crate::support;
use storage::{
    AuthoritativeRow, ColumnDef, CountSpec, DocWrite, EmbeddedStore, RemoteMember, RemotePageWrite,
    ResultEntry, StoreSchema, TableDef, TablePlacement,
};
use support::device_options;
use support::doc_writes;

fn schema(indexed_value: bool) -> StoreSchema {
    StoreSchema {
        hash: if indexed_value { "b" } else { "a" }.repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "documents".to_owned(),
            placement: TablePlacement::Device,
            columns: if indexed_value {
                vec![ColumnDef {
                    name: "value".to_owned(),
                    field: None,
                }]
            } else {
                vec![]
            },
            merge_fields: vec![],
            local_fields: vec![],
            document: None,
            indexes: vec![],
        }],
    }
}

fn result_schema() -> StoreSchema {
    StoreSchema {
        hash: "c".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![],
            merge_fields: vec![],
            local_fields: vec![],
            document: None,
            indexes: vec![],
        }],
    }
}

struct CandidateMigrationTiming {
    cold_ms: f64,
    copied_records: usize,
    copy_steps: usize,
    materialized_records: usize,
    materialize_steps: usize,
}

fn seed_candidate_stress_store(rows: usize) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(&format!("candidate_stress_{rows}.db"));
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema(false)).unwrap();
    let first = rows / 3;
    let second = rows * 2 / 3;
    for (identity, range) in [
        ("unauthenticated", 0..first),
        ("stress:a", first..second),
        ("stress:b", second..rows),
    ] {
        write_candidate_stress_partition(&store, identity, range);
    }
    store
}

fn write_candidate_stress_partition(
    store: &EmbeddedStore,
    identity: &str,
    range: std::ops::Range<usize>,
) {
    store.identity().write(identity, None).unwrap();
    let end_limit = range.end;
    for start in range.step_by(1_000) {
        let end = end_limit.min(start + 1_000);
        let writes = (start..end)
            .map(|index| DocWrite {
                table: "documents".to_owned(),
                id: format!("documents|{index:032x}"),
                data: storage::testkit::data(&format!(r#"{{"value":{index}}}"#)),
                cols: vec![],
                creation_time: f64::from(u32::try_from(index).unwrap()) + 1.0,
            })
            .collect();
        store
            .doc()
            .commit(doc_writes(writes), &device_options())
            .unwrap();
    }
}

fn run_candidate_cold_migration(
    store: &EmbeddedStore,
    target: &StoreSchema,
) -> CandidateMigrationTiming {
    let cold_started = Instant::now();
    let candidate = store.migration().prepare(target).unwrap();
    assert!(candidate.required);
    let mut copy_steps = 0_usize;
    let mut copied_records = 0_usize;
    loop {
        let step = store
            .migration()
            .copy()
            .step(candidate.candidate_generation)
            .unwrap();
        copy_steps += 1;
        copied_records += step.records;
        if step.done {
            break;
        }
    }
    assert!(store
        .migration()
        .policy()
        .write(
            candidate.candidate_generation,
            r#"{"collectComplete":true,"thresholds":[]}"#,
        )
        .unwrap());
    store
        .migration()
        .finalize(target, candidate.candidate_generation)
        .unwrap();
    store
        .migration()
        .bind(target, candidate.candidate_generation)
        .unwrap();
    let mut materialize_steps = 0_usize;
    let mut materialized_records = 0_usize;
    loop {
        let step = store
            .migration()
            .materialize()
            .step(candidate.candidate_generation)
            .unwrap();
        materialize_steps += 1;
        materialized_records += step.records;
        if step.done {
            break;
        }
    }
    store.migration().unbind().unwrap();
    store
        .migration()
        .cutover(target, candidate.candidate_generation)
        .unwrap();
    CandidateMigrationTiming {
        cold_ms: cold_started.elapsed().as_secs_f64() * 1_000.0,
        copied_records,
        copy_steps,
        materialized_records,
        materialize_steps,
    }
}

fn result_path_projections(rows: usize) -> Vec<AuthoritativeRow> {
    (0..rows)
        .map(|index| {
            let server_id = format!("{index:032x}");
            AuthoritativeRow {
                table: "issues".to_owned(),
                local_document_id: None,
                server_document_id: server_id.clone(),
                plain_hash: format!("plain:{index}"),
                projection_hash: format!("projection:{index}"),
                current_root_id: None,
                current_node_id: None,
                row: Some(format!(
                    r#"{{"_id":"{server_id}","_creationTime":1,"value":{index}}}"#
                )),
                logical_clock: Some(f64::from(u32::try_from(index).unwrap())),
                received_time: 1,
            }
        })
        .collect()
}

fn result_path_paths(rows: usize) -> Vec<u8> {
    serde_json::to_vec(
        &(0..rows)
            .map(|index| {
                serde_json::json!({
                    "path": format!("/items/{index}"),
                    "rowId": format!("{index:032x}"),
                    "table": "issues",
                })
            })
            .collect::<Vec<_>>(),
    )
    .unwrap()
}

#[test]
#[ignore = "release-only 1k/10k candidate throughput gate"]
fn candidate_cold_and_warm_stress_preserves_every_row() {
    // The merge copy drains checkpoints, manifests, effects and replicas in turn, and each
    // advances with one step that copies nothing.
    const MERGE_COPY_PHASE_TRANSITIONS: usize = 4;
    // One replica per identity the store holds: its own and the two the stress writes as,
    // copied in pages of 256 apart from the origins' pages of 512.
    const REPLICAS: usize = 3;
    let mut measurements = Vec::new();
    for rows in [1_000_usize, 10_000] {
        let store = seed_candidate_stress_store(rows);
        let first = rows / 3;
        let second = rows * 2 / 3;
        let target = schema(true);
        let timing = run_candidate_cold_migration(&store, &target);
        for (identity, expected) in [
            ("unauthenticated", first),
            ("stress:a", second - first),
            ("stress:b", rows - second),
        ] {
            store.identity().write(identity, None).unwrap();
            let count = store
                .doc()
                .count()
                .read(&CountSpec {
                    table: "documents".to_owned(),
                    ..CountSpec::default()
                })
                .unwrap();
            assert_eq!(count, Some(i64::try_from(expected).unwrap()));
        }

        let warm_started = store.work();
        let warm = support::prepare_migration(&store, &target).unwrap();
        assert!(!warm.required);
        store.setup(&target).unwrap();
        let warm_steps = store.work() - warm_started;
        assert!(
            timing.copied_records >= rows,
            "candidate copy omitted originated documents"
        );
        assert!(
            timing.materialized_records >= rows,
            "candidate materialization omitted originated documents"
        );
        assert_eq!(
            timing.copy_steps,
            (timing.copied_records - REPLICAS).div_ceil(512)
                + REPLICAS.div_ceil(256)
                + 1
                + MERGE_COPY_PHASE_TRANSITIONS
        );
        assert_eq!(
            timing.materialize_steps,
            timing.materialized_records.div_ceil(512) + 1
        );
        eprintln!(
            "cost matrix: candidate open rows={rows} cold_ms={:.2} warm_work={warm_steps} copy_steps={} materialize_steps={} rows_per_second={:.0}",
            timing.cold_ms,
            timing.copy_steps,
            timing.materialize_steps,
            f64::from(u32::try_from(rows).unwrap()) / (timing.cold_ms / 1_000.0)
        );
        measurements.push((rows, warm_steps));
    }
    let (_, small_warm) = measurements[0];
    let (_, large_warm) = measurements[1];
    assert!(
        large_warm <= small_warm * 2,
        "10k warm-open growth regressed beyond the checked 1k baseline: {small_warm} -> {large_warm} SQL steps"
    );
}

#[test]
#[ignore = "release-only 1k/10k result-path batching gate"]
fn result_only_cursor_updates_batch_projection_dependencies() {
    let mut measurements = Vec::new();
    for rows in [1_000_usize, 10_000] {
        let seed_started = Instant::now();
        let store = EmbeddedStore::open(
            storage::testkit::Scratch::path(&format!("result_path_stress_{rows}.db"))
                .to_str()
                .unwrap(),
            "",
            "",
        )
        .unwrap();
        store.setup(&result_schema()).unwrap();
        let projections = result_path_projections(rows);
        let paths = result_path_paths(rows);
        let result = |revision: usize| ResultEntry {
            key: "issues:result-only".to_owned(),
            function: "issues:list".to_owned(),
            args: "{}".to_owned(),
            schema_hash: "c".repeat(64),
            module_hash: "module".to_owned(),
            skeleton: br#"{"items":[]}"#.to_vec(),
            paths: paths.clone(),
            skeleton_hash: format!("skeleton:{revision}"),
            clock: f64::from(u32::try_from(revision).unwrap()),
        };
        store
            .remote()
            .page()
            .write(&RemotePageWrite {
                subscription: "issues:result-only".to_owned(),
                members: (0..rows)
                    .map(|index| RemoteMember {
                        table: "issues".to_owned(),
                        server_document_id: format!("{index:032x}"),
                    })
                    .collect(),
                projections,
                merge: vec![],
                blobs: vec![],
                cursor: Some("cursor:seed".to_owned()),
                received_time: 1,
                result: Some(Box::new(result(0))),
            })
            .unwrap();
        eprintln!(
            "result_path_stress rows={rows} projection_seed_ms={:.2}",
            seed_started.elapsed().as_secs_f64() * 1_000.0
        );
        store
            .remote()
            .page()
            .write(&RemotePageWrite {
                subscription: "issues:result-only".to_owned(),
                members: vec![],
                projections: vec![],
                merge: vec![],
                blobs: vec![],
                cursor: Some("cursor:result-only".to_owned()),
                received_time: 2,
                result: Some(Box::new(result(0))),
            })
            .unwrap();
        eprintln!(
            "result_path_stress rows={rows} seed_ms={:.2}",
            seed_started.elapsed().as_secs_f64() * 1_000.0
        );

        let started = store.work();
        for revision in 1..=3 {
            store
                .remote()
                .page()
                .write(&RemotePageWrite {
                    subscription: "issues:result-only".to_owned(),
                    members: vec![],
                    projections: vec![],
                    merge: vec![],
                    blobs: vec![],
                    cursor: Some(format!("cursor:{revision}")),
                    received_time: i64::try_from(revision).unwrap() + 1,
                    result: Some(Box::new(result(revision))),
                })
                .unwrap();
        }
        let steps = store.work() - started;
        eprintln!("cost matrix: result-path cursor updates rows={rows} updates=3 work={steps}");
        measurements.push((rows, steps));
    }
    let (_, small) = measurements[0];
    let (_, large) = measurements[1];
    assert!(
        large / 10_000 <= (small / 1_000) * 3,
        "10k per-path cursor validation regressed beyond 3x the checked 1k baseline: {small} -> {large} SQL steps"
    );
}
