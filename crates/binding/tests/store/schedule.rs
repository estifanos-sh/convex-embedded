use std::collections::BTreeMap;

use binding::{CommitOptions, DocWrite, Handler, JobCompletion, Value, WriteBatch};
use storage::{
    EmbeddedStore, PendingUpload, ScheduledFunctionKind, ScheduledJob, ScheduledState, StoreSchema,
    TableDef, TablePlacement, UploadLease,
};

fn store(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store
        .setup(&StoreSchema {
            hash: "c".repeat(64),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "t".into(),
                placement: TablePlacement::Replicated,
                columns: vec![],
                merge_fields: vec![],
                document: None,
                indexes: vec![],
            }],
        })
        .unwrap();
    store
}

fn options() -> CommitOptions {
    CommitOptions {
        commit_ts: false,
        include_changes: false,
        source: None,
        mutation_id: None,
        mutation_name: None,
        mutation_args: None,
        mutation_result: None,
        mutation_is_fresh: false,
        mutation_result_commit_ts: false,
        push_envelope: None,
        push_envelope_now_ms: None,
        push_after_images_commit_ts: false,
    }
}

/// A batch committed across the call table as a job's mutation writes its rows and completes the
/// job in the same commit.
#[test]
fn a_batch_across_the_call_table_completes_the_job_it_runs() {
    let store = store("binding_schedule_complete.db");
    store
        .schedule()
        .write(&ScheduledJob {
            job_id: "job:1".into(),
            kind: ScheduledFunctionKind::Mutation,
            name: "tasks:run".into(),
            args: storage::json::parse("{}").unwrap(),
            due_time: 1,
            state: ScheduledState::Pending,
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
    let leased = store
        .schedule_lease_write(5, false)
        .unwrap()
        .expect("a due job");
    assert_eq!(leased.job_id, "job:1");
    store
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "t".into(),
                    id: "row".into(),
                    data: Value::Object(BTreeMap::new()),
                    cols: vec![],
                    creation_time: 1.0,
                    pending_commit_ts: false,
                }],
                deletes: vec![],
                merge_ops: vec![],
                merge_seeds: vec![],
                fresh_ids: vec![],
                data_only_ids: vec![],
                id_mappings: vec![],
                schedules: vec![],
                completes: Some(JobCompletion {
                    job_id: "job:1".into(),
                    now_ms: 9,
                }),
                cancels: vec![],
            },
            options(),
        )
        .unwrap();
    let jobs = store.schedule().page(None, usize::MAX).unwrap();
    assert_eq!(jobs[0].state, ScheduledState::Complete);
    assert_eq!(jobs[0].updated_time, 9);
    assert!(store.doc().read("t", "row").unwrap().is_some());
}

/// The pending uploads a store holds list across the call table, each with its state.
#[test]
fn the_pending_uploads_list_across_the_call_table() {
    let store = store("binding_upload_list.db");
    store
        .upload()
        .write(&PendingUpload {
            local_storage_id: "_storage|local".into(),
            sha256: "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81".into(),
            size: 3,
            content_type: None,
            lease: UploadLease::Pending,
            created_time: 4,
            updated_time: 4,
        })
        .unwrap();
    let listed = store.upload_list(None, u32::MAX).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].local_storage_id, "_storage|local");
    assert_eq!(listed[0].state, binding::UploadState::Pending);
}
