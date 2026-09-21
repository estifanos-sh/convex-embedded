//! Coverage probe: a production-shaped session over the public store API only (no testkit).
//! Open + setup, authenticated identity, local mutations with push envelopes, indexed and
//! paginated reads, counts, read-your-writes, the replication tick (push settlement, receipts,
//! ledger trim, pull pages, cursors), result cache, blobs, reopen, and sign-out clear.

use storage::{
    AuthoritativeRow, Bound, ColValue, CommitOptions, CommitPush, CountSpec, DeleteIn, DocWrite,
    EmbeddedStore, MutationCall, Order, ReadSpec, RemoteIdMapping, RemoteMember, RemotePageWrite,
    RemoteSettlementOutcome, RemoteSettlementWrite, ResultEntry, RowKey, StoreSchema, WriteBatch,
};
use storage::{ColumnDef, IndexDef, TableDef, TablePlacement};

const TABLE: &str = "messages";

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "1".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: TABLE.into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![
                ColumnDef {
                    name: "channel".into(),
                    field: None,
                },
                ColumnDef {
                    name: "sequence".into(),
                    field: None,
                },
            ],
            merge_fields: vec![],
            document: None,
            indexes: vec![
                IndexDef {
                    name: "by_channel".into(),
                    fields: vec!["channel".into()],
                    columns: None,
                },
                IndexDef {
                    name: "by_channel_and_sequence".into(),
                    fields: vec!["channel".into(), "sequence".into()],
                    columns: None,
                },
            ],
        }],
    }
}

fn server_id(index: usize) -> String {
    format!("j575pnjjhzf95ze91djp5v26b1{index:06}")
}

fn message(store: &EmbeddedStore, id: &str, channel: &str, sequence: i64) -> DocWrite {
    DocWrite {
        table: TABLE.into(),
        id: id.into(),
        data: format!(r#"{{"body":"m-{sequence}","channel":"{channel}","sequence":{sequence}}}"#),
        cols: vec![
            ("channel".into(), ColValue::Text(channel.into())),
            ("sequence".into(), ColValue::Integer(sequence)),
        ],
        creation_time: store.clock().read().unwrap(),
    }
}

fn insert_batch(writes: Vec<DocWrite>) -> WriteBatch {
    let fresh_ids = writes
        .iter()
        .map(|write| RowKey {
            table: write.table.clone(),
            document_id: write.id.clone(),
        })
        .collect();
    WriteBatch {
        doc_writes: writes,
        fresh_ids,
        ..WriteBatch::default()
    }
}

fn mutation_options(mutation_id: &str, now_ms: i64) -> CommitOptions {
    CommitOptions::terminal(
        MutationCall {
            args: r#"{"channel":"general"}"#.into(),
            mutation_id: mutation_id.into(),
            name: "messages:send".into(),
        },
        "null",
        true,
        Some(CommitPush {
            mutation_id: mutation_id.into(),
            json: format!(r#"{{"mutationId":"{mutation_id}","commitSeq":0,"merge":[]}}"#),
            now_ms,
            after_images_commit_ts: false,
        }),
    )
}

fn projection(local_id: Option<&str>, server: &str, sequence: i64, seq: f64) -> AuthoritativeRow {
    AuthoritativeRow {
        table: TABLE.into(),
        local_document_id: local_id.map(str::to_owned),
        server_document_id: server.into(),
        plain_hash: format!("plain:{server}:{seq}"),
        projection_hash: format!("sha256:{server}:{seq}"),
        current_root_id: None,
        current_node_id: None,
        row: Some(format!(
            r#"{{"_id":"{server}","_creationTime":1,"body":"m-{sequence}","channel":"general","sequence":{sequence}}}"#
        )),
        logical_clock: Some(seq),
        received_time: 5,
    }
}

#[allow(clippy::too_many_lines)]
fn main() {
    let name = format!("workload_{}.db", std::process::id());
    let path = std::env::temp_dir().join(&name);
    for suffix in ["", "-wal", "-shm"] {
        std::fs::remove_file(path.with_file_name(format!("{name}{suffix}"))).ok();
    }
    let path = path.to_str().unwrap().to_owned();

    let store = EmbeddedStore::open(&path, "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
        .identity()
        .write("user:workload", Some(r#"{"subject":"user:workload"}"#))
        .unwrap();
    let (identity, _) = store.identity().read().unwrap();
    assert_eq!(identity, "user:workload");

    // Seed mutation: one commit carrying many inserts, as a bulk seed mutation would.
    let seed_writes: Vec<DocWrite> = (0..200)
        .map(|i| message(&store, &format!("local{i:08}"), "general", i))
        .collect();
    let seed = store
        .doc()
        .commit(insert_batch(seed_writes), &mutation_options("mut-seed", 1))
        .unwrap();

    // Fifty single-insert mutations on a second channel.
    let mut insert_seqs = Vec::new();
    for i in 0..50i64 {
        let write = message(&store, &format!("side{i:08}"), "side", i);
        let committed = store
            .doc()
            .commit(
                insert_batch(vec![write]),
                &mutation_options(&format!("mut-ins-{i}"), 2 + i),
            )
            .unwrap();
        insert_seqs.push(committed.commit_seq);
    }

    // Read-your-writes: point reads and the mutation ledger cache.
    assert!(store.doc().read(TABLE, "local00000007").unwrap().is_some());
    assert!(store.doc().read(TABLE, "side00000003").unwrap().is_some());
    let _ = store.doc().version().read(TABLE, "local00000007").unwrap();
    let cached = store
        .mutation()
        .cache()
        .read(&MutationCall {
            args: r#"{"channel":"general"}"#.into(),
            mutation_id: "mut-ins-3".into(),
            name: "messages:send".into(),
        })
        .unwrap();
    assert_eq!(cached.mutation_id, "mut-ins-3");

    // Indexed reads: eq bound, range bound, both orders, full keyset pagination, key pages, counts.
    let eq_bounds = Some(vec![Bound::Eq {
        value: ColValue::Text("general".into()),
    }]);
    let mut cursor = None;
    let mut pages = 0;
    loop {
        let page = store
            .doc()
            .page()
            .read(&ReadSpec {
                table: TABLE.into(),
                index: Some("by_channel".into()),
                bounds: eq_bounds.clone(),
                order: Order::Asc,
                page_size: Some(32),
                cursor,
                resume_after_key: None,
                merge: None,
            })
            .unwrap();
        pages += 1;
        cursor = page.cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert!(pages >= 6);
    let range = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: TABLE.into(),
            index: Some("by_channel_and_sequence".into()),
            bounds: Some(vec![
                Bound::Eq {
                    value: ColValue::Text("general".into()),
                },
                Bound::Range {
                    lower: Some(ColValue::Integer(10)),
                    lower_inclusive: true,
                    upper: Some(ColValue::Integer(20)),
                    upper_inclusive: false,
                },
            ]),
            order: Order::Desc,
            page_size: Some(100),
            cursor: None,
            resume_after_key: None,
            merge: None,
        })
        .unwrap();
    assert!(range.text.contains("m-10"));
    let keys = store
        .doc()
        .keys()
        .read(&ReadSpec {
            table: TABLE.into(),
            index: Some("by_channel".into()),
            bounds: eq_bounds.clone(),
            order: Order::Asc,
            page_size: Some(50),
            cursor: None,
            resume_after_key: None,
            merge: None,
        })
        .unwrap();
    assert!(!keys.text.is_empty());
    let count = store
        .doc()
        .count()
        .read(&CountSpec {
            table: TABLE.into(),
            index: Some("by_channel".into()),
            bounds: eq_bounds,
        })
        .unwrap();
    assert_eq!(count, Some(200));

    // Patch and delete mutations.
    let patched = message(&store, "side00000001", "side", 1);
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![patched],
                ..WriteBatch::default()
            },
            &mutation_options("mut-patch", 60),
        )
        .unwrap();
    store
        .doc()
        .commit(
            WriteBatch {
                deletes: vec![DeleteIn {
                    table: TABLE.into(),
                    id: "side00000002".into(),
                }],
                ..WriteBatch::default()
            },
            &mutation_options("mut-del", 61),
        )
        .unwrap();
    assert!(store.doc().read(TABLE, "side00000002").unwrap().is_none());

    // Result cache write + readback, as the query pipeline retains authored results.
    let entry = ResultEntry {
        key: "resultkey:messages:list".into(),
        function: "messages:list".into(),
        args: r#"{"channel":"general"}"#.into(),
        schema_hash: "1".repeat(64),
        module_hash: "2".repeat(64),
        skeleton: vec![1, 2, 3, 4],
        paths: vec![5, 6],
        skeleton_hash: "3".repeat(64),
        clock: store.clock().read().unwrap(),
    };
    assert!(store.result().write(&entry).unwrap());
    assert!(store
        .result()
        .read("resultkey:messages:list")
        .unwrap()
        .is_some());

    // Replication tick, push side: pending work, envelope drain, settlements, receipts, trim.
    let pending = store.remote().pending().read().unwrap();
    assert!(pending.mutations >= 50);
    let envelopes = store.remote().envelope().list(4).unwrap();
    assert!(!envelopes.is_empty());
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "mut-seed".into(),
            expected_commit_seq: seed.commit_seq,
            now_ms: 70,
            outcome: RemoteSettlementOutcome::Applied {
                ids: vec![RemoteIdMapping {
                    table: TABLE.into(),
                    server_document_id: server_id(0),
                    local_document_id: "local00000000".into(),
                }],
                schedules: Vec::new(),
                projections: vec![projection(Some("local00000000"), &server_id(0), 0, 1.0)],
                merge: Vec::new(),
            },
        })
        .unwrap();
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "mut-ins-0".into(),
            expected_commit_seq: insert_seqs[0],
            now_ms: 71,
            outcome: RemoteSettlementOutcome::Applied {
                ids: vec![RemoteIdMapping {
                    table: TABLE.into(),
                    server_document_id: server_id(1),
                    local_document_id: "side00000000".into(),
                }],
                schedules: Vec::new(),
                projections: vec![projection(Some("side00000000"), &server_id(1), 0, 2.0)],
                merge: Vec::new(),
            },
        })
        .unwrap();
    store.ledger().delete(seed.commit_seq).unwrap();

    // Replication tick, pull side: authoritative pages, membership, cursor progress.
    let subscription = "messages:list:{\"channel\":\"general\"}";
    let page_rows: Vec<AuthoritativeRow> = (10..20_u32)
        .map(|i| {
            let index = usize::try_from(i).unwrap();
            projection(None, &server_id(index), i64::from(i), f64::from(i) + 3.0)
        })
        .collect();
    let members: Vec<RemoteMember> = page_rows
        .iter()
        .map(|row| RemoteMember {
            table: row.table.clone(),
            server_document_id: row.server_document_id.clone(),
        })
        .collect();
    store
        .remote()
        .page()
        .write(&RemotePageWrite {
            subscription: subscription.into(),
            members,
            projections: page_rows,
            merge: Vec::new(),
            blobs: Vec::new(),
            cursor: Some("c:1:20".into()),
            received_time: 80,
            result: None,
        })
        .unwrap();
    assert_eq!(
        store
            .remote()
            .cursor()
            .read(subscription)
            .unwrap()
            .as_deref(),
        Some("c:1:20")
    );
    let subscriptions = store.remote().subscription().list().unwrap();
    assert!(!subscriptions.is_empty());
    assert!(store.remote().progress().has().unwrap());

    // File payload blobs.
    store.blob().write("file:avatar", vec![7u8; 4096]).unwrap();
    assert_eq!(
        store.blob().read("file:avatar").unwrap().unwrap().len(),
        4096
    );
    store.blob().delete("file:avatar").unwrap();

    drop(store);

    // App restart: reopen, idempotent setup, and the first reads of a new session.
    let reopened = EmbeddedStore::open(&path, "", "user:workload").unwrap();
    reopened.setup(&schema()).unwrap();
    assert!(reopened
        .doc()
        .read(TABLE, "local00000007")
        .unwrap()
        .is_some());
    assert!(reopened.remote().progress().has().unwrap());

    // Sign-out.
    reopened.identity().clear().unwrap();
    assert!(reopened
        .doc()
        .read(TABLE, "local00000007")
        .unwrap()
        .is_none());

    println!("workload: ok ({pages} pages)");
}
