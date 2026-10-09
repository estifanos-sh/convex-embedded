//! A live pull result names every row it holds, so a page write carries the result's whole
//! membership. What it changes costs what changed: in a result of N rows, one row moving or one
//! row entering costs the same whatever N, and a list that grows one row per result costs linear
//! total work to reach N.

use storage::testkit::schema;
use storage::{AuthoritativeRow, EmbeddedStore, RemoteMember, RemotePageWrite};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;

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
        row: Some(storage::json::parse(&format!(
            r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"row {row} at {clock}"}}"#
        )).unwrap()),
        logical_clock: Some(clock),
        received_time: 10,
    }
}

fn page(rows: usize, projections: Vec<AuthoritativeRow>) -> RemotePageWrite {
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
    store
        .remote()
        .page()
        .write(page.clone())
        .expect("page write");
    store.work() - before
}

/// Engine work of the next result after a subscription holds `rows`: one row's value moved, and
/// then one new row entered.
fn one_change(shape: &Shape) -> Work {
    let rows = shape.count("rows");
    let store = open("membership_change");
    write(
        &store,
        &page(rows, (0..rows).map(|row| projection(row, 1.0)).collect()),
    );
    let moved = write(&store, &page(rows, vec![projection(rows / 2, 2.0)]));
    let entered = write(&store, &page(rows + 1, vec![projection(rows, 3.0)]));
    Work::new().with("moved", moved).with("entered", entered)
}

/// Engine work to grow a live list to `rows`, one entering row per result.
fn grown(shape: &Shape) -> Work {
    let store = open("membership_grow");
    let work = (1..=shape.count("rows"))
        .map(|size| {
            let clock = f64::from(u32::try_from(size).expect("size"));
            write(&store, &page(size, vec![projection(size - 1, clock)]))
        })
        .sum();
    Work::new().with("work", work)
}

#[test]
fn a_result_with_one_changed_row_costs_the_change_not_the_membership_as_it_scales() {
    Scaling::new(&[Dimension::flat("rows", 20, 200)])
        .slack("moved", 8)
        .slack("entered", 8)
        .run(support::settings(4), one_change);
}

#[test]
fn a_list_grown_one_row_per_result_costs_linear_total_work_as_it_scales() {
    Scaling::new(&[Dimension::linear("rows", 5, 50)])
        .slack("work", 64)
        .run(support::settings(4), grown);
}

/// Settles one queued write whose deployment run wrote `settled` rows no page lists, at clock 5.
fn settle(store: &EmbeddedStore, settled: usize) {
    use crate::support::{doc_writes, issue, terminal_options};
    let local = "issues|00000000000000000000000000000fff";
    let call = storage::MutationCall {
        args: storage::json::parse("{}").unwrap(),
        mutation_id: "write".into(),
        name: "issues:write".into(),
    };
    store.mutation().cache().read(&call).expect("cache");
    let seq = store
        .doc()
        .commit(
            doc_writes(vec![issue(store, local, "settled", "open")]),
            &terminal_options(
                call,
                "null",
                false,
                Some((
                    r#"{"mutationId":"write","commitSeq":0,"merge":[]}"#.to_owned(),
                    5,
                )),
            ),
        )
        .expect("commit")
        .commit_seq;
    store
        .remote()
        .settlement()
        .write(&storage::RemoteSettlementWrite {
            mutation_id: "write".into(),
            expected_commit_seq: seq,
            now_ms: 5,
            outcome: storage::RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                refused: Vec::new(),
                dropped: Vec::new(),
                schedules: Vec::new(),
                committed_at: Some(5.0),
                projections: (0..settled)
                    .map(|row| projection(1_000_000 + row, 5.0))
                    .collect(),
                merge: Vec::new(),
            },
        })
        .expect("settle");
}

/// Engine work of releasing settled rows over a store holding `rows` page rows and `rows`
/// settled ones: a release before the settlement's time, which frees nothing, and one after it,
/// which frees them all, per row freed.
fn release(rows: usize) -> (u64, u64) {
    let store = open(&format!("membership_release_{rows}.db"));
    write(
        &store,
        &page(rows, (0..rows).map(|row| projection(row, 1.0)).collect()),
    );
    settle(&store, rows);
    let before = store.work();
    store
        .remote()
        .settled()
        .release(4.0, 256, 6)
        .expect("release");
    let early = store.work() - before;
    let before = store.work();
    let mut left = true;
    while left {
        left = store
            .remote()
            .settled()
            .release(6.0, 256, 6)
            .expect("release")
            .1;
    }
    let freed = (store.work() - before) / rows as u64;
    (early, freed)
}

/// A release reads only the settled rows that are due: one before any is due costs the same at
/// 1x and 10x the rows held and settled, and freeing them costs the same per row freed.
#[test]
fn a_settled_row_release_costs_the_rows_it_frees() {
    let (early_1, freed_1) = release(50);
    let (early_10, freed_10) = release(500);
    println!("settled release: early {early_1}/{early_10}, per freed row {freed_1}/{freed_10}");
    // A seek into a store ten times larger reads a level or two more: a log factor, never N.
    assert!(early_10 <= early_1 * 2, "early {early_1}/{early_10}");
    assert!(
        freed_10 <= freed_1 * 2,
        "per freed row {freed_1}/{freed_10}"
    );
}
