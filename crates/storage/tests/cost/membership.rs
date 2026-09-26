//! A live pull result names every row it holds, so a page write carries the result's whole
//! membership. What it changes should cost what changed: a result of N rows in which one row
//! moved, or one row entered, costs the same at 1x and 10x N, and a list that grows one row per
//! result costs linear total work to reach N. Red until the page write stops reading and
//! rewriting the whole membership (`membership_snapshot_write`, `remote_page_disclosure_verify`).

use storage::testkit::schema;
use storage::{AuthoritativeRow, EmbeddedStore, RemoteMember, RemotePageWrite};

const SUBSCRIPTION: &str = "issues:list";

fn server_id(row: usize) -> String {
    format!("j{row:07}hzf95ze91djp5v26b188xreb")
}

fn projection(row: usize, clock: f64) -> AuthoritativeRow {
    let server_id = server_id(row);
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

fn page(rows: usize, projections: Vec<AuthoritativeRow>, clock: f64) -> RemotePageWrite {
    RemotePageWrite {
        subscription: SUBSCRIPTION.to_owned(),
        members: (0..rows)
            .map(|row| RemoteMember {
                table: "issues".into(),
                server_document_id: server_id(row),
            })
            .collect(),
        projections,
        merge: Vec::new(),
        blobs: Vec::new(),
        cursor: Some(format!("cursor:{clock}")),
        received_time: 10,
        result: None,
    }
}

fn open(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    store
}

fn write(store: &EmbeddedStore, page: &RemotePageWrite) -> u64 {
    let before = store.work();
    store.remote().page().write(page).expect("page write");
    store.work() - before
}

/// Engine work of the next result after a subscription holds `rows`: one row's value moved, and
/// then one new row entered.
fn one_change(rows: usize) -> (u64, u64) {
    let store = open(&format!("membership_change_{rows}.db"));
    write(
        &store,
        &page(
            rows,
            (0..rows).map(|row| projection(row, 1.0)).collect(),
            1.0,
        ),
    );
    let moved = write(&store, &page(rows, vec![projection(rows / 2, 2.0)], 2.0));
    let entered = write(&store, &page(rows + 1, vec![projection(rows, 3.0)], 3.0));
    (moved, entered)
}

/// Engine work to grow a live list to `rows`, one entering row per result.
fn grown(rows: usize) -> u64 {
    let store = open(&format!("membership_grow_{rows}.db"));
    (1..=rows)
        .map(|size| {
            let clock = f64::from(u32::try_from(size).expect("size"));
            write(
                &store,
                &page(size, vec![projection(size - 1, clock)], clock),
            )
        })
        .sum()
}

/// `large / small` to one decimal, for the cost matrix line.
fn ratio(small: u64, large: u64) -> String {
    let tenths = large * 10 / small.max(1);
    format!("{}.{}x", tenths / 10, tenths % 10)
}

#[test]
fn a_result_with_one_changed_row_costs_the_change_not_the_membership() {
    let (moved_1, entered_1) = one_change(200);
    let (moved_10, entered_10) = one_change(2_000);
    println!(
        "cost matrix: live result, one row changed, work 200={moved_1} 2000={moved_10} \
         ({}); one row entered 200={entered_1} 2000={entered_10} ({})",
        ratio(moved_1, moved_10),
        ratio(entered_1, entered_10),
    );
    assert!(
        moved_10 <= moved_1 * 2,
        "one moved row costs the membership: 200={moved_1} 2000={moved_10} (measured 9.6x)"
    );
    assert!(
        entered_10 <= entered_1 * 2,
        "one entering row rewrites the membership: 200={entered_1} 2000={entered_10} \
         (measured 9.8x)"
    );
}

#[test]
fn a_list_grown_one_row_per_result_costs_linear_total_work() {
    let small = grown(50);
    let large = grown(500);
    println!(
        "cost matrix: live list grown one row per result, total work 50={small} \
         500={large} ({})",
        ratio(small, large),
    );
    assert!(
        large <= small * 20,
        "growing a list is quadratic in its length: 50={small} 500={large} (measured 87x)"
    );
}
