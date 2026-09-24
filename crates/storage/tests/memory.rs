//! memory — native heap-residency harness behind the `testkit` feature. A net-tracking global
//! allocator records live bytes and peak per thread across four modeled scenarios (boot, steady
//! N=100, heavy pull of 10k rows, and the document-residency verdict at 500 docs) plus the page-cache
//! bound the `cache_size` pragma enforces. Counters are thread-local, so scenarios stay isolated
//! under `cargo test`'s default parallelism (each test measures its own thread), matching the
//! `read.rs` allocator: `cargo test -p storage --features testkit --test memory -- --nocapture`.

mod support;
use ::testkit::Heap;
use storage::*;
use support::*;

#[global_allocator]
static HEAP: Heap = Heap::new();

/// Net live growth and peak-above-start (KiB) on this thread while `f` runs, plus its result.
fn measure<R>(f: impl FnOnce() -> R) -> (usize, usize, R) {
    let (usage, result) = HEAP.measure(f);
    let kib = |bytes: u64| usize::try_from(bytes / 1024).expect("KiB");
    (
        kib(usage.live.max(0).cast_unsigned()),
        kib(usage.peak),
        result,
    )
}

fn record(scenario: &str, net_kb: usize, peak_kb: usize) {
    eprintln!("MEMBENCH scenario={scenario} netKB={net_kb} peakKB={peak_kb}");
}

fn merge_schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![ColumnDef {
                name: "status".into(),
                field: None,
            }],
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind: MergeFieldKind::Text,
                optional: false,
                paged: false,
                projection: None,
                member: None,
            }],
            document: None,
            indexes: vec![IndexDef {
                name: "by_status".into(),
                fields: vec!["status".into()],
                columns: None,
            }],
        }],
    }
}

fn seed_merge_docs(store: &EmbeddedStore, count: usize) {
    let doc_writes = (0..count)
        .map(|i| DocWrite {
            table: "issues".into(),
            id: format!("doc{i:05}"),
            data: r#"{"body":"","title":"t"}"#.into(),
            cols: vec![("status".into(), ColValue::Text("open".into()))],
            creation_time: store.clock().read().unwrap(),
        })
        .collect();
    let merge_ops = (0..count)
        .map(|i| MergeOp {
            row: RowKey {
                table: "issues".into(),
                document_id: format!("doc{i:05}"),
            },
            field: "body".into(),
            seed: None,
            operation: MergeOperation::TextSplice {
                index: 0,
                delete: 0,
                insert: "the quick brown fox jumps over the lazy dog".into(),
            },
        })
        .collect();
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes,
                merge_ops,
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
}

fn seed_plain_rows(store: &EmbeddedStore, count: usize) {
    let doc_writes = (0..count)
        .map(|i| DocWrite {
            table: "vals".into(),
            id: format!("r{i:06}"),
            data: r#"{"v":0}"#.into(),
            cols: vec![("v".into(), ColValue::Integer(i64::try_from(i).unwrap()))],
            creation_time: store.clock().read().unwrap(),
        })
        .collect();
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes,
                ..WriteBatch::default()
            },
            &remote_options(),
        )
        .unwrap();
}

fn full_scan(store: &EmbeddedStore) -> usize {
    let spec = ReadSpec {
        table: "vals".into(),
        index: Some("by_v".into()),
        order: Order::Asc,
        page_size: Some(1_024),
        ..Default::default()
    };
    let mut cursor: Option<String> = None;
    let mut seen = 0;
    loop {
        let page = store
            .doc()
            .page()
            .read(&ReadSpec {
                cursor: cursor.clone(),
                ..spec.clone()
            })
            .unwrap();
        seen += doc_ids(&page).len();
        match page.cursor {
            Some(next) => cursor = Some(next),
            None => return seen,
        }
    }
}

#[test]
fn scenario_boot_reopen_existing_store() {
    let path = storage::testkit::Scratch::path("mem_boot.db");
    let path_str = path.to_str().unwrap();
    {
        let store = EmbeddedStore::open(path_str, "", "").unwrap();
        store.setup(&merge_schema()).unwrap();
        seed_merge_docs(&store, 100);
        store.wal().write().unwrap();
    }
    let (net, peak, store) = measure(|| {
        let store = EmbeddedStore::open(path_str, "", "").unwrap();
        store.setup(&merge_schema()).unwrap();
        store
    });
    record("boot_reopen_100docs", net, peak);
    assert!(
        net <= 20 * 1024,
        "boot of an existing 100-doc store retained {net} KiB (>20 MiB): page cache unbounded?"
    );
    drop(store);
}

#[test]
fn scenario_steady_state_100_docs() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("mem_steady.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    let (net, peak, ()) = measure(|| {
        seed_merge_docs(&store, 100);
        for i in 0..100 {
            let id = format!("doc{i:05}");
            read_doc(&store, "issues", &id);
        }
    });
    record("steady_state_100docs", net, peak);
    assert!(
        net <= 20 * 1024,
        "steady state with 100 materialized docs retained {net} KiB (>20 MiB)"
    );
}

#[test]
fn scenario_heavy_pull_10k_rows() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("mem_pull.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&vals_schema()).unwrap();
    let (net, peak, ()) = measure(|| {
        seed_plain_rows(&store, 10_000);
        full_scan(&store);
    });
    record("heavy_pull_10k_rows", net, peak);
    assert!(
        peak <= 64 * 1024,
        "heavy pull of 10k rows peaked at {peak} KiB (>64 MiB): the 16 MiB cache bound is not holding"
    );
}

/// The document-residency verdict. `EmbeddedStore` holds no resident document: every merge field is
/// materialized transiently per read and dropped (`merge::field` builds a fresh engine then
/// imports on each call). So the live heap of a store must not scale with the number of docs kept
/// "open" — there is no open. A 500-doc store's retained heap stays within a small constant of a
/// 100-doc store (both dominated by the bounded page cache, not per-doc merge state), and reading one
/// doc 500 times is flat.
#[test]
fn scenario_document_residency_flat_across_doc_count() {
    let small = EmbeddedStore::open(
        storage::testkit::Scratch::path("mem_resident_100.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    small.setup(&merge_schema()).unwrap();
    let (small_net, _, ()) = measure(|| {
        seed_merge_docs(&small, 100);
        for i in 0..100 {
            read_doc(&small, "issues", &format!("doc{i:05}"));
        }
    });
    record("residency_100docs", small_net, 0);

    let large = EmbeddedStore::open(
        storage::testkit::Scratch::path("mem_resident_500.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    large.setup(&merge_schema()).unwrap();
    let (large_net, _, ()) = measure(|| {
        seed_merge_docs(&large, 500);
        for i in 0..500 {
            read_doc(&large, "issues", &format!("doc{i:05}"));
        }
    });
    record("residency_500docs", large_net, 0);

    let (reread_net, _, ()) = measure(|| {
        for _ in 0..500 {
            read_doc(&large, "issues", "doc00000");
        }
    });
    record("residency_reread_one_500x", reread_net, 0);

    assert!(
        reread_net <= 512,
        "re-reading one doc 500 times grew live heap {reread_net} KiB: a per-doc merge cache is \
         accumulating"
    );
    assert!(
        large_net <= small_net.saturating_mul(3) + 4 * 1024,
        "500-doc store retained {large_net} KiB vs {small_net} KiB for 100 docs: residency scales \
         with doc count, so documents are being held resident"
    );
}

#[test]
#[ignore = "release text-journal memory measurement"]
fn text_journal_neighbour_allocations_do_not_materialize_history() {
    use merge::{
        change::{ChangeOrigin, OrdinaryKindTag, OrdinaryOrigin, OriginSource},
        protocol::{Container, ContainerKind, Group, Operation},
        Engine,
    };

    let actor = "a1".repeat(16);
    let edit = |counter: usize| Group {
        id: format!("{actor}:{counter}"),
        actor_id: actor.clone(),
        counter: counter.to_string(),
        epoch: "1".to_owned(),
        dependency_group_ids: counter
            .checked_sub(1)
            .map(|previous| format!("{actor}:{previous}"))
            .into_iter()
            .collect(),
        context_root: None,
        context: Vec::new(),
        operations: vec![Operation::TextInsert {
            id: format!("{actor}:{counter}:0"),
            container_id: "text".to_owned(),
            after_scalar_id: counter
                .checked_sub(1)
                .map(|previous| format!("{actor}:{previous}:0/0")),
            text: "x".to_owned(),
        }],
    };
    for groups in [4_000, 100_000] {
        let mut engine = Engine::new(
            "1",
            &[Container {
                id: "text".to_owned(),
                kind: ContainerKind::Text,
            }],
        )
        .expect("open engine");
        for counter in 0..groups {
            engine.deliver(&edit(counter)).expect("seed history");
        }
        let group = edit(groups);
        let baseline = engine
            .changes()
            .baseline(std::slice::from_ref(&group))
            .expect("baseline");
        engine.deliver(&group).expect("append");
        let origin = ChangeOrigin::Ordinary(OrdinaryOrigin {
            source: OriginSource::Authoring,
            group_kind: OrdinaryKindTag::Ordinary,
            group_id: group.id,
        });
        let (net, peak, change) = measure(|| {
            engine
                .changes()
                .since(&baseline, origin, 1, None)
                .expect("text journal")
        });
        record(&format!("text_journal_{groups}"), net, peak);
        assert_eq!(change.len(), 1);
        assert!(peak < 8, "journal at {groups} groups allocated {peak} KiB");
    }
}

/// A store reopened on one path keeps the live heap flat: whatever one open and close leaves
/// behind, every later one adds to, and in the browser that growth is linear memory never returned.
#[test]
fn reopening_a_store_leaves_the_heap_where_it_was() {
    let path = storage::testkit::Scratch::path("mem_reopen.db");
    let path = path.to_str().unwrap();
    let cycle = || {
        let store = EmbeddedStore::open(path, "", "").unwrap();
        store.setup(&vals_schema()).unwrap();
        seed_plain_rows(&store, 50);
        store.wal().write().unwrap();
        store.close().unwrap();
    };
    for _ in 0..2 {
        cycle();
    }
    let (usage, ()) = HEAP.measure(|| {
        for _ in 0..8 {
            cycle();
        }
    });
    eprintln!("MEMBENCH scenario=reopen_8_cycles liveBytes={}", usage.live);
    assert!(
        usage.live <= 0,
        "8 open/close cycles retained {} bytes: a closed store leaves state behind",
        usage.live
    );
}

/// A checkpoint releases everything it built. Each one used to strand its completion group in an
/// `Arc` cycle, about 1.2 KiB a checkpoint for the life of the process.
#[test]
fn a_checkpoint_leaves_the_heap_where_it_was() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("mem_checkpoint.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&vals_schema()).unwrap();
    for _ in 0..2 {
        seed_plain_rows(&store, 50);
        store.wal().write().unwrap();
    }
    let (usage, ()) = HEAP.measure(|| {
        for _ in 0..8 {
            store.wal().write().unwrap();
        }
    });
    eprintln!(
        "MEMBENCH scenario=checkpoint_8_times liveBytes={}",
        usage.live
    );
    assert!(
        usage.live <= 0,
        "8 checkpoints retained {} bytes: checkpoint IO outlives the checkpoint",
        usage.live
    );
}
