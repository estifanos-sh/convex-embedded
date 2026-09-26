//! A pull adopts rows at a fixed per-row cost that does not grow with the store. Release-only
//! gate: the thresholds are physical and fail in debug on purpose.
#![cfg(feature = "testkit")]

use std::time::Instant;

use storage::testkit::*;
use storage::*;

const PAGES: usize = 10;
const ROWS: usize = 500;

fn server_id(page: usize, row: usize) -> String {
    format!("j{page:02}{row:04}hzf95ze91djp5v26b188xreb")
}

fn projection(page: usize, row: usize, clock: f64) -> AuthoritativeRow {
    let server_id = server_id(page, row);
    AuthoritativeRow {
        table: "issues".into(),
        local_document_id: None,
        server_document_id: server_id.clone(),
        plain_hash: format!("plain:{server_id}:{clock}"),
        projection_hash: format!("projection:{server_id}:{clock}"),
        current_root_id: None,
        current_node_id: None,
        row: Some(format!(
            r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"row {row} at {clock}"}}"#
        )),
        logical_clock: Some(clock),
        received_time: 10,
    }
}

fn page(page: usize, clock: f64) -> RemotePageWrite {
    RemotePageWrite {
        subscription: format!("issues:page:{page}"),
        members: (0..ROWS)
            .map(|row| RemoteMember {
                table: "issues".into(),
                server_document_id: server_id(page, row),
            })
            .collect(),
        projections: (0..ROWS).map(|row| projection(page, row, clock)).collect(),
        merge: Vec::new(),
        blobs: Vec::new(),
        cursor: Some(format!("cursor:{page}:{clock}")),
        received_time: 10,
        result: None,
    }
}

/// SQL instructions per row over every page, after asserting the last page cost no more than
/// twice the first: a per-row statement that scans the partition shows up here as linear growth.
fn write_pages(store: &EmbeddedStore, clock: f64, label: &str) -> u64 {
    let mut page_steps = Vec::with_capacity(PAGES);
    for index in 0..PAGES {
        let before = store.work();
        store
            .remote()
            .page()
            .write(&page(index, clock))
            .expect("page write");
        page_steps.push(store.work() - before);
    }
    let total: u64 = page_steps.iter().sum();
    let per_row = total / (PAGES * ROWS) as u64;
    println!(
        "cost matrix: remote page write {label} rows={ROWS} pages={PAGES} work={page_steps:?} per_row={per_row}"
    );
    assert!(
        page_steps[PAGES - 1] <= page_steps[0] * 2,
        "{label}: page cost grows with the store: {page_steps:?}"
    );
    per_row
}

#[test]
fn a_pull_adopts_rows_at_a_fixed_cost_whether_cold_warm_or_changed() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("remote-page-bench.db")
            .to_str()
            .expect("utf-8 path"),
        "",
        "",
    )
    .expect("open");
    store.setup(&schema()).expect("setup");

    let cold = write_pages(&store, 1.0, "cold");
    let warm = write_pages(&store, 1.0, "warm");
    let changed = write_pages(&store, 2.0, "changed");

    // A warm re-pull and a change adopt rows at no more than a cold pull's per-row work.
    assert!(
        warm <= cold * 2,
        "a warm re-pull costs {warm} steps per row, cold {cold}"
    );
    assert!(
        changed <= cold * 2,
        "changed rows cost {changed} steps per row, cold {cold}"
    );
}

#[test]
#[ignore = "manual page attempt transaction comparison"]
fn page_attempt_staging_cost_at_one_and_four_page_units() {
    const SAMPLES: usize = 8;
    for rows_per_page in [64, 256] {
        for staged in [false, true] {
            let path = storage::testkit::Scratch::path(&format!(
                "remote-page-attempt-bench-{rows_per_page}-{staged}.db"
            ));
            let store =
                EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
            store.setup(&schema()).expect("setup");
            let started = Instant::now();
            for index in 0..SAMPLES {
                let mut pull = page(index, 1.0);
                pull.members.truncate(rows_per_page);
                pull.projections.truncate(rows_per_page);
                if staged {
                    let receipt = RemotePageReceipt {
                        page_id: format!("{index:064x}"),
                    };
                    store
                        .remote()
                        .page()
                        .attempt()
                        .write(&pull.subscription, &receipt.page_id)
                        .expect("stage");
                    store
                        .remote()
                        .page()
                        .receipt()
                        .write(&pull, &receipt)
                        .expect("apply");
                } else {
                    store.remote().page().write(&pull).expect("apply");
                }
            }
            println!(
                "rows_per_page={rows_per_page} staged={staged} pages={SAMPLES} transactions={} elapsed_us={}",
                SAMPLES * if staged { 2 } else { 1 },
                started.elapsed().as_micros()
            );
        }
    }
}

mod rows {
    use sha2::{Digest, Sha256};
    use storage::testkit::Cell as Value;
    use storage::{EmbeddedStore, ReadSpec, StoreSchema};

    /// JSON payloads are compared by content, and the origin journal's payload hash is left out:
    /// `serde_json` keeps object key order only when some crate in the build turns that feature
    /// on, so the bytes differ between `-p storage` and `--workspace --all-features` builds.
    fn canonical(value: &serde_json::Value, out: &mut String) {
        match value {
            serde_json::Value::Object(map) => {
                let mut keys = map.keys().collect::<Vec<_>>();
                keys.sort();
                out.push('{');
                for (index, key) in keys.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(&serde_json::Value::String((*key).clone()).to_string());
                    out.push(':');
                    canonical(&map[*key], out);
                }
                out.push('}');
            }
            serde_json::Value::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    canonical(item, out);
                }
                out.push(']');
            }
            scalar => out.push_str(&scalar.to_string()),
        }
    }

    fn text_of(value: &Value) -> String {
        match value {
            Value::Text(text) => text.as_str().to_owned(),
            Value::Blob(bytes) => match serde_json::from_slice::<serde_json::Value>(bytes) {
                Ok(json) if json.is_object() => {
                    let mut out = String::new();
                    canonical(&json, &mut out);
                    out
                }
                _ => format!("{bytes:?}"),
            },
            other => format!("{other:?}"),
        }
    }

    fn rows(store: &EmbeddedStore, sql: &str) -> Vec<Vec<String>> {
        storage::testkit::rows(store, sql)
            .expect("rows")
            .iter()
            .map(|row| row.iter().map(text_of).collect())
            .collect()
    }

    /// Every row of every table, sorted, as one digest: the physical outcome of a sequence of
    /// page writes, independent of the statements that produced it. The replica identity is
    /// drawn at random on open and the active contract names the layout; neither is an outcome.
    pub(crate) fn digest(path: &std::path::Path, schema: &StoreSchema) -> String {
        let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
        store.setup(schema).expect("setup");
        let mut tables = rows(
            &store,
            "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
        );
        tables.sort();
        let mut hash = Sha256::new();
        for table in tables.into_iter().flatten() {
            if table.ends_with("__embedded_replicas") {
                continue;
            }
            let columns = if table == "__embedded_origin" {
                "generation, identity_key, kind, record_key, flags, payload"
            } else {
                "*"
            };
            let mut lines = rows(&store, &format!("SELECT {columns} FROM \"{table}\""));
            lines.sort();
            hash.update(table.as_bytes());
            hash.update(lines.len().to_string().as_bytes());
            for line in lines {
                if line.first().is_some_and(|key| key == "active_contract") {
                    continue;
                }
                hash.update(line.join("\u{1f}").as_bytes());
                hash.update(b"\n");
            }
        }
        for table in &schema.tables {
            let mut lines = Vec::new();
            let mut cursor = None;
            loop {
                let page = store
                    .doc()
                    .page()
                    .read(&ReadSpec {
                        table: table.name.clone(),
                        cursor,
                        ..ReadSpec::default()
                    })
                    .expect("documents");
                let docs: serde_json::Value =
                    serde_json::Value::Array(storage::testkit::parse_docs(&page));
                for doc in docs.as_array().into_iter().flatten() {
                    let mut line = String::new();
                    canonical(doc, &mut line);
                    lines.push(line);
                }
                cursor = page.cursor;
                if cursor.is_none() {
                    break;
                }
            }
            lines.sort();
            hash.update(table.name.as_bytes());
            hash.update(lines.len().to_string().as_bytes());
            for line in lines {
                hash.update(line.as_bytes());
                hash.update(b"\n");
            }
        }
        format!("{:x}", hash.finalize())
    }
}

/// The rows a sequence of page writes leaves — membership, projection, mapping, journal, ledger
/// — pinned by digest. A change to how a page is adopted must not change what it leaves.
#[test]
fn a_page_write_leaves_the_same_rows() {
    let path = storage::testkit::Scratch::path("remote-page-rows.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    let mut pages: Vec<RemotePageWrite> = (0..3)
        .map(|index| {
            let mut page = page(index, 1.0);
            page.members.truncate(24);
            page.projections.truncate(24);
            page
        })
        .collect();
    pages[1].projections[3].local_document_id = Some(format!("issues|{}", "b".repeat(32)));
    for page in &pages {
        store.remote().page().write(page).expect("cold");
    }
    for page in &pages {
        store.remote().page().write(page).expect("warm");
    }
    for (index, page) in pages.iter_mut().enumerate() {
        for (row, record) in page.projections.iter_mut().enumerate() {
            *record = projection(index, row, 2.0);
        }
    }
    pages[2].projections.remove(5);
    pages[2].members.remove(5);
    for page in &pages {
        store.remote().page().write(page).expect("changed");
    }
    store.wal().write().expect("checkpoint");
    drop(store);
    let digest = rows::digest(&path, &schema());
    insta::assert_snapshot!("page_write_rows_digest", digest);
}
