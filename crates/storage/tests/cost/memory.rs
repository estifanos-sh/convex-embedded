//! memory — native heap-residency harness behind the `testkit` feature. A net-tracking global
//! allocator records live bytes and peak per thread across four modeled scenarios (boot, steady
//! N=100, heavy pull of 10k rows, and the document-residency verdict at 500 docs) plus the page-cache
//! bound the `cache_size` pragma enforces. Counters are thread-local, so scenarios stay isolated
//! under `cargo test`'s default parallelism (each test measures its own thread), matching the
//! `store/read.rs` allocator: `cargo test -p storage --features testkit --test cost memory:: -- --nocapture`.

use crate::support;
use ::testkit::{Dimension, Scaling, Shape, Work};
use storage::*;
use support::*;

use crate::HEAP;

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

fn seed_merge_docs(store: &EmbeddedStore, count: usize) {
    let doc_writes = (0..count)
        .map(|i| DocWrite {
            table: "issues".into(),
            id: format!("doc{i:05}"),
            data: storage::testkit::data(r#"{"body":"","title":"t"}"#),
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
            operation: support::insert_text("start", "the quick brown fox jumps over the lazy dog"),
        })
        .collect();
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes,
                merge_ops,
                fresh_ids: (0..count)
                    .map(|i| RowKey {
                        table: "issues".into(),
                        document_id: format!("doc{i:05}"),
                    })
                    .collect(),
                ..WriteBatch::default()
            },
            &inserting("m-seed"),
        )
        .unwrap();
}

fn seed_plain_rows(store: &EmbeddedStore, count: usize) {
    let doc_writes = (0..count)
        .map(|i| DocWrite {
            table: "vals".into(),
            id: format!("r{i:06}"),
            data: storage::testkit::data(r#"{"v":0}"#),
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

/// The live heap a store retains after seeding `docs` merge documents and reading each, and after
/// re-reading one of them as many times.
fn resident(shape: &Shape) -> Work {
    let docs = shape.count("docs");
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("mem_resident.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    let (net, _, ()) = measure(|| {
        seed_merge_docs(&store, docs);
        for i in 0..docs {
            read_doc(&store, "issues", &format!("doc{i:05}"));
        }
    });
    record(&format!("residency_{docs}docs"), net, 0);
    let (reread, _, ()) = measure(|| {
        for _ in 0..docs {
            read_doc(&store, "issues", "doc00000");
        }
    });
    record(&format!("residency_reread_one_{docs}x"), reread, 0);
    assert!(
        reread <= 512,
        "re-reading one doc {docs} times grew live heap {reread} KiB: a per-doc merge cache is \
         accumulating"
    );
    Work::new().with("retained KiB", u64::try_from(net).expect("KiB"))
}

/// The document-residency verdict. `EmbeddedStore` holds no resident document: every merge field is
/// materialized transiently per read and dropped (`merge::field` builds a fresh engine then
/// imports on each call). So the live heap of a store must not scale with the number of docs kept
/// "open" — there is no open: its retained heap grows only as far as the 16 MiB page cache it is
/// bounded by, whatever the docs, never with per-doc merge state, and reading one doc as many
/// times is flat.
#[test]
fn scenario_document_residency_flat_across_doc_count_as_it_scales() {
    Scaling::new(&[Dimension::flat("docs", 50, 100)])
        .slack("retained KiB", 16 * 1024)
        .run(support::settings(2), resident);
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
        lineage: [0; 32],
        id: format!("{actor}:{counter}"),
        actor_id: actor.clone(),
        counter: counter.to_string(),
        dependency_group_ids: counter
            .checked_sub(1)
            .map(|previous| format!("{actor}:{previous}"))
            .into_iter()
            .collect(),
        context_root: None,
        witness: merge::witness::Witness::default(),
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
        let mut engine = Engine::new(&[Container {
            id: "text".to_owned(),
            kind: ContainerKind::Text,
        }])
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
