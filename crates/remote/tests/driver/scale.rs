//! A pull turn costs the pages it re-runs, not the pages it holds: taking up one dirty page
//! allocates the same however many pages are held, and taking up every held page once allocates
//! linearly. A pulled page carries every member it names but a document only for a row that
//! changed, so planning one is linear in its rows; each row the store already holds costs one
//! projection read and one document probe in one snapshot, never a document materialized.

use super::deployment::*;
use super::*;

use crate::HEAP;
use testkit::{Dimension, Scaling, Shape, Work};

fn subscription(index: usize) -> RemoteSubscription {
    RemoteSubscription {
        pull_fn: "documents:read".to_owned(),
        pull_args: remote::sync::decode(serde_json::json!({ "id": format!("srv{index}") }))
            .unwrap(),
        result_cache_key: format!("documents:read:srv{index}"),
        cursor: None,
        end: None,
    }
}

/// A connected driver whose scope holds `count` queries, and their keys.
fn subscribed(count: usize) -> (RemoteDriver, Vec<String>) {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let mut driver = test_driver(
        documents_merge_store(&format!("remote-scale-{count}.db")),
        TraceTransport { trace },
    );
    driver.session.connected = true;
    let subscriptions = (0..count).map(subscription).collect::<Vec<_>>();
    let keys = subscriptions
        .iter()
        .map(remote::driver::testkit::remote_subscription_key)
        .collect();
    driver.subscriptions.scope = keyed(subscriptions);
    (driver, keys)
}

/// Allocations to take up one dirty page, and to take up every held page once, with `pages`
/// pages held.
fn taken(shape: &Shape) -> (u64, u64) {
    let pages = u8::try_from(shape.get("pages")).expect("pages");
    let mut device = Device::new("remote-scale-pages.db", seeded(pages, B));
    for group in 0..pages {
        device.scope.push(super::deployment::subscription(group, B));
    }
    device.write_scope();
    let rows = device
        .model()
        .rows
        .iter()
        .map(|(id, row)| (id.clone(), row.group))
        .collect::<Vec<_>>();
    let (id, group) = rows[rows.len() / 2].clone();
    device.model().write(&id, Some(Row::new(group, "moved")));
    let (one, _) = HEAP.measure(|| device.settle());
    for (id, group) in &rows {
        device.model().write(id, Some(Row::new(*group, "every")));
    }
    let (every, _) = HEAP.measure(|| device.settle());
    assert_eq!(
        device.model().counters.rerun_pages,
        rows.len() + 1,
        "each dirty page re-ran once"
    );
    (one.blocks, every.blocks)
}

#[test]
fn a_pull_turn_costs_the_pages_it_re_runs_not_the_pages_it_holds_as_it_scales() {
    Scaling::new(&[Dimension::flat("pages", 2, 25)])
        .slack("one", 64)
        .run(testkit::settings(3), |shape| {
            Work::new().with("one", taken(shape).0)
        });
    Scaling::new(&[Dimension::linear("pages", 2, 25)])
        .slack("every", 64)
        .run(testkit::settings(3), |shape| {
            Work::new().with("every", taken(shape).1)
        });
}

fn pulled_row(row: usize) -> storage::AuthoritativeRow {
    let server_id = format!("srv{row}");
    storage::AuthoritativeRow {
        current_node_id: None,
        current_root_id: None,
        local_document_id: None,
        plain_hash: format!("plain:{server_id}"),
        projection_hash: format!("wire:{server_id}"),
        logical_clock: Some(1.0),
        received_time: 5,
        row: Some(
            storage::json::parse(&format!(r#"{{"_id":"{server_id}","_creationTime":1}}"#)).unwrap(),
        ),
        server_document_id: server_id,
        table: "documents".to_owned(),
    }
}

/// Store work and allocations to plan and write a pulled page of `rows` rows the store already
/// holds, one of which moved: no more than its projection read, document probe and membership
/// check a row, beside what one page write spends whatever its rows.
fn one_moved(shape: &Shape) -> Work {
    let rows = shape.count("rows");
    let (driver, keys) = subscribed(1);
    driver
        .db()
        .remote()
        .page()
        .write(storage::RemotePageWrite {
            subscription: keys[0].clone(),
            members: (0..rows)
                .map(|row| storage::RemoteMember {
                    table: "documents".to_owned(),
                    server_document_id: format!("srv{row}"),
                })
                .collect(),
            projections: (0..rows).map(pulled_row).collect(),
            merge: Vec::new(),
            files: Vec::new(),
            received_time: 5,
            result: None,
        })
        .unwrap();
    let rows_json = (0..rows)
        .map(|row| {
            let moved = if row == rows / 2 { ":moved" } else { "" };
            serde_json::json!({
                "op": "put",
                "table": "documents",
                "rowId": format!("srv{row}"),
                "plainHash": format!("plain:srv{row}{moved}"),
                "fields": { "body": "hello" },
            })
        })
        .collect::<Vec<_>>();
    let value = remote::sync::decode(serde_json::json!({
        "members": (0..rows)
            .map(|row| serde_json::json!({ "table": "documents", "rowId": format!("srv{row}") }))
            .collect::<Vec<_>>(),
        "files": [],
        "changes": rows_json,
        "merge": [],
    }))
    .unwrap();
    let page = remote::pull::PullPage::decode(value).unwrap();
    let before = driver.db().work();
    let (usage, ()) = HEAP.measure(|| {
        let RemoteWrite::Held(held) = prepare(&driver, page, Vec::new(), &keys[0]).write else {
            panic!("a pulled page prepares a page write");
        };
        driver.db().remote().page().write(held.page).unwrap();
    });
    let moved = format!("plain:srv{}:moved", rows / 2);
    let server_id = format!("srv{}", rows / 2);
    assert_eq!(
        driver
            .db()
            .remote()
            .projection()
            .has(&[storage::HeldRow {
                table: "documents",
                server_document_id: &server_id,
                plain_hash: &moved,
                live: true,
            }])
            .unwrap(),
        vec![true],
        "the moved row lands",
    );
    let work = driver.db().work() - before;
    let held = rows as u64;
    assert!(
        work <= 10 * held + 64 && usage.blocks <= 150 * held + 1_024,
        "a held row costs more than its projection read, document probe and membership check: \
         {rows} rows, work {work}, allocations {}",
        usage.blocks
    );
    Work::new().with("work", work).with("blocks", usage.blocks)
}

#[test]
fn a_pulled_page_with_one_moved_row_writes_the_moved_row_as_it_scales() {
    Scaling::new(&[Dimension::linear("rows", 20, 200)]).run(testkit::settings(3), one_moved);
}

/// Scope entries and pages the rows lane visits over the turns that take up one dirty page, with
/// `queries` queries held and settled.
fn turn_visits(shape: &Shape) -> Work {
    let queries = u8::try_from(shape.get("queries")).expect("queries");
    let mut device = Device::new("remote-scale-turn.db", seeded(queries, B));
    for group in 0..queries {
        device.scope.push(super::deployment::subscription(group, B));
    }
    device.write_scope();
    let (id, group) = device
        .model()
        .rows
        .iter()
        .map(|(id, row)| (id.clone(), row.group))
        .next()
        .unwrap();
    device.model().write(&id, Some(Row::new(group, "moved")));
    let visits = &device.driver().rows.visits;
    let before = visits.load(std::sync::atomic::Ordering::Relaxed);
    device.settle();
    let visited = device
        .driver()
        .rows
        .visits
        .load(std::sync::atomic::Ordering::Relaxed)
        - before;
    Work::new().with("visits", visited)
}

#[test]
fn a_turn_visits_what_it_touches_not_the_queries_held_as_it_scales() {
    Scaling::new(&[Dimension::constant("queries", 2, 25)]).run(testkit::settings(3), turn_visits);
}

/// Allocations and rows-lane visits for a scope write that holds one more query, with `held`
/// queries already held: a page a scroll opens.
fn hold_one(shape: &Shape) -> Work {
    let held = usize::try_from(shape.get("held")).expect("held");
    let (mut driver, _) = subscribed(0);
    driver.scope(crate::held((0..held).map(subscription).collect()));
    let scope = crate::held(vec![subscription(held)]);
    let before = driver
        .rows
        .visits
        .load(std::sync::atomic::Ordering::Relaxed);
    let (heap, ()) = HEAP.measure(|| driver.scope(scope));
    let visits = driver
        .rows
        .visits
        .load(std::sync::atomic::Ordering::Relaxed)
        - before;
    Work::new()
        .with("blocks", heap.blocks)
        .with("visits", visits)
}

#[test]
fn a_scope_write_that_holds_one_more_query_costs_the_same_whatever_is_held_as_it_scales() {
    Scaling::new(&[Dimension::constant("held", 2, 25)])
        .slack("blocks", 8)
        .run(testkit::settings(3), hold_one);
}
