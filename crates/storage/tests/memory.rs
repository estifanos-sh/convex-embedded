//! memory — native heap-residency harness behind the `testkit` feature. A net-tracking global
//! allocator records live bytes and peak per thread across four modeled scenarios (boot, steady
//! N=100, heavy pull of 10k rows, and the document-residency verdict at 500 docs) plus the page-cache
//! bound the `cache_size` pragma enforces. Counters are thread-local, so scenarios stay isolated
//! under `cargo test`'s default parallelism (each test measures its own thread), matching the
//! `read.rs` allocator: `cargo test -p storage --features testkit --test memory -- --nocapture`.
#![cfg(feature = "testkit")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fmt::Write;
use storage::FieldAt;

use sha2::{Digest, Sha256};
use storage::testkit::*;
use storage::*;

thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
}

struct Tracking;

unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.with(|live| {
            let now = live.get().wrapping_add(layout.size());
            live.set(now);
            PEAK.with(|peak| peak.set(peak.get().max(now)));
        });
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.with(|live| live.set(live.get().wrapping_sub(layout.size())));
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Tracking = Tracking;

fn live_kb() -> usize {
    LIVE.with(Cell::get) / 1024
}

/// Net live growth and peak-above-start (KiB) on this thread while `f` runs, plus its result.
fn measure<R>(f: impl FnOnce() -> R) -> (usize, usize, R) {
    let start = LIVE.with(Cell::get);
    PEAK.with(|peak| peak.set(start));
    let result = f();
    let end = LIVE.with(Cell::get);
    let peak = PEAK.with(Cell::get);
    (
        end.saturating_sub(start) / 1024,
        peak.saturating_sub(start) / 1024,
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
            &CommitOptions::remote(),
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
    let path = tmp_path("mem_boot.db");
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
    let store = EmbeddedStore::open(tmp_path("mem_steady.db").to_str().unwrap(), "", "").unwrap();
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
fn merge_values_materialize_at_read_without_a_durable_document_projection() {
    let path = tmp_path("merge_bytes_only.db");
    let path_str = path.to_str().expect("temporary path is UTF-8");
    {
        let store = EmbeddedStore::open(path_str, "", "").expect("open store");
        store.setup(&merge_schema()).expect("setup merge schema");
        seed_merge_docs(&store, 1);

        let durable: serde_json::Value = serde_json::from_str(
            &store
                .doc()
                .data()
                .read("issues", "doc00000")
                .expect("read durable ordinary row")
                .expect("ordinary row exists"),
        )
        .expect("ordinary row JSON");
        assert!(
            durable.get("body").is_none(),
            "ordinary row retained a duplicate merge projection: {durable}"
        );

        let visible = read_doc(&store, "issues", "doc00000").expect("materialized row");
        assert_eq!(
            visible["body"],
            "the quick brown fox jumps over the lazy dog"
        );
    }

    let reopened = EmbeddedStore::open(path_str, "", "").expect("reopen store");
    reopened
        .setup(&merge_schema())
        .expect("setup persisted schema");
    assert_eq!(
        read_doc(&reopened, "issues", "doc00000").expect("replayed causal bytes")["body"],
        "the quick brown fox jumps over the lazy dog"
    );
}

#[test]
fn fresh_insert_turns_a_declared_merge_value_into_one_causal_effect() {
    let store =
        EmbeddedStore::open(tmp_path("merge_initial_value.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&merge_schema()).unwrap();
    let result = store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".into(),
                    id: "initial".into(),
                    data: r#"{"body":"authored","title":"t"}"#.into(),
                    cols: vec![("status".into(), ColValue::Text("open".into()))],
                    creation_time: store.clock().read().unwrap(),
                }],
                fresh_ids: vec![RowKey {
                    table: "issues".into(),
                    document_id: "initial".into(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();

    assert_eq!(result.merge_ops.len(), 1);
    assert_eq!(result.merge_ops[0].field, "body");
    assert_eq!(
        read_doc(&store, "issues", "initial").unwrap()["body"],
        "authored"
    );
    assert!(!serde_json::from_str::<serde_json::Value>(
        &store
            .doc()
            .data()
            .read("issues", "initial")
            .unwrap()
            .unwrap()
    )
    .unwrap()
    .as_object()
    .unwrap()
    .contains_key("body"));
}

#[test]
fn revision_row_state_omits_the_materialized_merge_projection() {
    let store = EmbeddedStore::open(
        tmp_path("merge_revision_bytes_only.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&merge_schema()).unwrap();
    seed_merge_docs(&store, 1);

    let revisions = store
        .rev()
        .read(&RowKey {
            table: "issues".into(),
            document_id: "doc00000".into(),
        })
        .unwrap();
    let row = rev_doc_read(&revisions[0], "doc00000").unwrap().unwrap();
    let durable: serde_json::Value = serde_json::from_str(&row).unwrap();
    assert!(durable.get("body").is_none());
}

#[test]
fn scenario_heavy_pull_10k_rows() {
    let store = EmbeddedStore::open(tmp_path("mem_pull.db").to_str().unwrap(), "", "").unwrap();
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
    let small =
        EmbeddedStore::open(tmp_path("mem_resident_100.db").to_str().unwrap(), "", "").unwrap();
    small.setup(&merge_schema()).unwrap();
    let (small_net, _, ()) = measure(|| {
        seed_merge_docs(&small, 100);
        for i in 0..100 {
            read_doc(&small, "issues", &format!("doc{i:05}"));
        }
    });
    record("residency_100docs", small_net, 0);

    let large =
        EmbeddedStore::open(tmp_path("mem_resident_500.db").to_str().unwrap(), "", "").unwrap();
    large.setup(&merge_schema()).unwrap();
    let (large_net, _, ()) = measure(|| {
        seed_merge_docs(&large, 500);
        for i in 0..500 {
            read_doc(&large, "issues", &format!("doc{i:05}"));
        }
    });
    record("residency_500docs", large_net, 0);

    let base = live_kb();
    let (reread_net, _, ()) = measure(|| {
        for _ in 0..500 {
            read_doc(&large, "issues", "doc00000");
        }
    });
    record(
        "residency_reread_one_500x",
        reread_net,
        base.saturating_sub(base),
    );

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

/// The tuning is native-verifiable only by readback: turso backs page buffers with an `mmap` arena on
/// native (`buffer_pool::arena`, `MAP_PRIVATE | MAP_ANONYMOUS`), invisible to the Rust global
/// allocator, but with `std::alloc::alloc_zeroed` on wasm, where it lives in linear memory. So the
/// bound is applied here (readback `== -16384`) and its Rust-heap scan peak is insensitive to
/// `cache_size` on native — the cache's heap effect is a wasm `memory.buffer` fact the browser probe
/// records, not this harness.
#[test]
fn cache_size_pragma_is_applied_and_is_off_rust_heap_on_native() {
    let store = EmbeddedStore::open(tmp_path("mem_cache.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&vals_schema()).unwrap();
    seed_plain_rows(&store, 10_000);

    assert_eq!(
        store.probe().pragma("PRAGMA cache_size").unwrap(),
        Some(-16_384),
        "the tuned cache_size bound is not applied to the connection"
    );

    let wide =
        EmbeddedStore::open(tmp_path("mem_cache_wide.db").to_str().unwrap(), "", "").unwrap();
    wide.setup(&vals_schema()).unwrap();
    seed_plain_rows(&wide, 10_000);
    wide.probe().pragma("PRAGMA cache_size = 100000").unwrap();
    let (_, wide_peak, _) = measure(|| full_scan(&wide));
    record("scan_cache_100000pages", 0, wide_peak);

    let (_, tuned_peak, _) = measure(|| full_scan(&store));
    record("scan_cache_16MiB", 0, tuned_peak);

    assert!(
        tuned_peak.abs_diff(wide_peak) <= 256,
        "native Rust-heap scan peak moved {} KiB between a 400 MiB and a 16 MiB cache ({tuned_peak} \
         vs {wide_peak}): the page cache is unexpectedly on the Rust heap on native",
        tuned_peak.abs_diff(wide_peak)
    );
}

#[test]
fn immutable_effect_repository_pages_causal_bytes_through_a_field_manifest() {
    let store =
        EmbeddedStore::open(tmp_path("effect_repository.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&merge_schema()).unwrap();
    let payload = b"opaque causal bytes".to_vec();
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(&payload) {
        write!(hash, "{byte:02x}").unwrap();
    }
    store
        .merge()
        .manifest()
        .write(&MergeFieldManifest {
            table: "issues".into(),
            row_id: "row-1".into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
            epoch: 0,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        })
        .unwrap();
    let effect = MergeEffectRecord {
        effect_id: "effect-1".into(),
        actor_id: Some("00000000000000000000000000000007".into()),
        table: "issues".into(),
        row_id: "row-1".into(),
        field: "body".into(),
        kind: MergeFieldKind::Text,
        epoch: 0,
        payload: payload.clone(),
        hash,
        intent: Some(serde_json::json!({ "op": "splice", "index": 0, "delete": 0, "insert": "x" })),
        status: MergeEffectStatus::Pending,
        append_cursor: None,
        created_time: 1,
    };
    store.merge().effect().push(&effect).unwrap();
    let page = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", "row-1", "body"), 0, None, 1)
        .map(|page| page.entries)
        .unwrap();
    assert_eq!(page, vec![effect]);
}
