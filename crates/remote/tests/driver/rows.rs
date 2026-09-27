//! Row sync through the actor's own turn, against a model deployment: the scope's replicated
//! queries are held as pages, one inbox subscription per replica lists the dirty ones, they re-run
//! in batches of six through the write queue, and a device whose inbox reads empty holds exactly
//! what a full re-run of every page returns, across restarts. Every count comes from the model's
//! counters, never the clock.

use std::collections::{BTreeMap, BTreeSet};

use hegel::generators as gs;
use serde_json::Value as JsonValue;

use remote::driver::rows::RowsLane;

use super::deployment::*;
use super::*;

/// A device holding one page of `B` rows over each of `groups` groups.
fn holding(name: &str, groups: u8) -> Device {
    let mut device = Device::new(name, seeded(groups, B));
    for group in 0..groups {
        device.scope.push(subscription(group, B));
    }
    device.write_scope();
    device
}

fn tail(groups: u8) -> (usize, usize, usize, usize) {
    let mut device = holding(&format!("rows-tail-{groups}.db"), groups);
    let target = device.page_of(groups / 2);
    let row = device.model().pages[&target].members[0].0.clone();
    device.model().counters = Counters::default();
    device.model().write(
        &row,
        Some(Row {
            group: groups / 2,
            title: "renamed".to_owned(),
        }),
    );
    let tick = device.settle();
    assert_eq!(device.held(&target)[&row].title, "renamed");
    let counters = &device.model().counters;
    (
        counters.reruns,
        counters.rerun_pages,
        counters.inbox_results,
        tick.rows_applied,
    )
}

/// `pull.attempted` counts every query result a turn staged, whichever path carried it: a page
/// opened or re-run is a pull, as a live subscription's result is.
#[test]
fn a_page_answer_counts_as_a_pull() {
    let mut device = Device::new("rows-pull-count.db", seeded(3, B));
    for group in 0..3 {
        device.scope.push(subscription(group, B));
    }
    assert_eq!(device.write_scope().pull_attempted, 3);

    let target = device.page_of(1);
    let row = device.model().pages[&target].members[0].0.clone();
    device.model().write(
        &row,
        Some(Row {
            group: 1,
            title: "renamed".to_owned(),
        }),
    );
    assert_eq!(device.settle().pull_attempted, 1);
}

/// A re-run that answers exactly what its page already holds, as one dirtied by a write that left
/// the row as it was does, is taken up as it is, before a restart and after: the store does not
/// refuse it, and the page is neither dropped nor opened again.
#[test]
fn a_re_run_answering_what_its_page_holds_keeps_the_page() {
    let mut device = holding("rows-rerun-same.db", 1);
    let page = device.page_of(0);
    let row = device.model().pages[&page].members[0].0.clone();
    let value = device.model().rows[&row].clone();
    for round in 0..4 {
        if round == 2 {
            device.restart();
        }
        device.model().counters = Counters::default();
        device.model().write(&row, Some(value.clone()));
        let tick = device.settle();
        assert_eq!(
            tick.pull_error, None,
            "the store refused an unchanged re-run"
        );
        let model = device.model();
        let counters = (
            model.counters.reruns,
            model.counters.closes,
            model.counters.opens,
        );
        drop(model);
        assert_eq!(counters, (1, 0, 0));
        assert_eq!(device.pages(), BTreeSet::from([page.clone()]));
    }
}

#[test]
fn one_change_re_runs_its_one_page_once_whatever_the_replica_holds() {
    let small = tail(4);
    let large = tail(40);
    assert_eq!(small, (1, 1, 2, 1));
    assert_eq!(small, large);
}

fn raced(groups: u8) -> (usize, usize, usize) {
    let mut device = holding(&format!("rows-raced-{groups}.db"), groups);
    let group = groups / 2;
    let target = device.page_of(group);
    let row = device.model().pages[&target].members[0].0.clone();
    device.model().counters = Counters::default();
    device.model().racing = Some((
        row.clone(),
        Row {
            group,
            title: "raced".to_owned(),
        },
    ));
    device.model().write(
        &row,
        Some(Row {
            group,
            title: "renamed".to_owned(),
        }),
    );
    let tick = device.settle();
    assert_eq!(device.held(&target)[&row].title, "raced");
    let counters = &device.model().counters;
    (counters.reruns, counters.rerun_pages, tick.rows_applied)
}

/// A page dirtied again after its re-run read it, before the inbox subscription ran again, is
/// listed by an inbox result equal to the one the re-run took up; the lane re-runs it once more.
#[test]
fn a_page_dirtied_during_its_re_run_is_re_run_again() {
    let small = raced(4);
    let large = raced(40);
    assert_eq!(small, (2, 2, 2));
    assert_eq!(small, large);
}

fn reconnect(commits: usize) -> (usize, usize, usize, usize, usize, usize) {
    const DIRTY: usize = 8;
    let mut device = holding(&format!("rows-reconnect-{commits}.db"), 20);
    let touched = (0..DIRTY)
        .map(|index| {
            let page = device.page_of(u8::try_from(index * 2).unwrap());
            device.model().pages[&page].members[0].0.clone()
        })
        .collect::<Vec<_>>();
    let mut model = device.model();
    model.offline = true;
    model.counters = Counters::default();
    for commit in 0..commits {
        let row = &touched[commit % DIRTY];
        let group = model.rows[row].group;
        let title = format!("{}", commit / DIRTY);
        model.write(row, Some(Row { group, title }));
    }
    model.online();
    drop(model);
    let tick = device.settle();
    assert!(device.model().pages.values().all(|page| !page.dirty));
    let counters = &device.model().counters;
    (
        counters.opens,
        counters.reruns,
        counters.rerun_pages,
        counters.rows_returned,
        counters.inbox_results,
        tick.rows_applied,
    )
}

#[test]
fn a_reconnect_re_runs_the_dirty_pages_once_however_long_it_was_offline() {
    let short = reconnect(1_000);
    let long = reconnect(10_000);
    assert_eq!(short, (0, 2, 8, 8, 3, 8));
    assert_eq!(short, long);
}

/// A device whose store already holds `pages` pages, restored at open, beside a deployment that
/// holds them clean.
fn subscriptions(pages: usize) -> (usize, usize, usize, usize) {
    let path = storage::testkit::Scratch::path(&format!("rows-subscriptions-{pages}.db"));
    let mut model = Model::default();
    let mut scope = Vec::new();
    let store = Device::store(&path);
    for index in 0..pages {
        let group = u8::try_from(index % 200).unwrap();
        let items = index / 200 + 1;
        let entry = subscription(group, items);
        let row = format!("r{index:06}");
        model.rows.insert(
            row.clone(),
            Row {
                group,
                title: "0".to_owned(),
            },
        );
        let id = model.page_id();
        model.pages.insert(
            id.clone(),
            Page {
                group,
                after: index.checked_sub(1).map(|below| format!("r{below:06}")),
                through: Some(row),
                members: Vec::new(),
                dirty: false,
            },
        );
        let page = storage::RemotePageWrite {
            subscription: RowsLane::key(&id),
            members: Vec::new(),
            projections: Vec::new(),
            merge: Vec::new(),
            blobs: Vec::new(),
            cursor: None,
            received_time: 0,
            result: None,
        };
        let receipt = WriteQueue::receipt(&page).unwrap();
        let remote = store.remote();
        remote
            .page()
            .attempt()
            .write(&page.subscription, &receipt.page_id)
            .unwrap();
        remote
            .held()
            .write(
                &page,
                &receipt,
                &storage::RemoteHeldPage {
                    subscription: RowsLane::key(&id),
                    scope: remote::driver::testkit::remote_subscription_key(&entry).unwrap(),
                    function: FUNCTION.to_owned(),
                    args: entry.pull_args.to_string(),
                    position: String::new(),
                    result: None,
                    epoch: 0,
                },
            )
            .unwrap();
        scope.push(entry);
    }
    store.close().unwrap();
    drop(store);
    let store = Device::store(&path);
    let rows = model.rows.keys().cloned().collect::<Vec<_>>();
    let model = Arc::new(Mutex::new(model));
    let mut device = Device {
        driver: None,
        path,
        schema: storage::testkit::schema(),
        scope,
        model,
    };
    device.start(store);
    let mut per_change = Vec::new();
    for change in 0..3 {
        let row = rows[change * rows.len() / 3].clone();
        let before = device.model().counters.inbox_results;
        let group = device.model().rows[&row].group;
        device.model().write(
            &row,
            Some(Row {
                group,
                title: format!("{change}"),
            }),
        );
        per_change.push(device.model().counters.inbox_results - before);
        device.settle();
    }
    assert!(per_change.iter().all(|results| *results == 1));
    let counters = &device.model().counters;
    (
        counters.query_adds,
        counters.opens,
        counters.reruns,
        counters.inbox_results,
    )
}

#[test]
fn a_replica_holds_one_subscription_whatever_pages_it_holds() {
    let small = subscriptions(1_000);
    let large = subscriptions(10_000);
    assert_eq!(small, (1, 0, 3, 7));
    assert_eq!(small, large);
}

/// A device reopened over the store it held pages in takes them up without re-reading one: only
/// the pages written while it was closed re-run.
fn restart(groups: u8) -> (usize, usize, usize, usize, usize) {
    let mut device = holding(&format!("rows-restart-{groups}.db"), groups);
    let dirty = [device.page_of(0), device.page_of(1)];
    for page in &dirty {
        let row = device.model().pages[page].members[0].0.clone();
        let group = device.model().rows[&row].group;
        device.model().offline = true;
        device.model().write(
            &row,
            Some(Row {
                group,
                title: "while closed".to_owned(),
            }),
        );
    }
    device.model().offline = false;
    device.model().counters = Counters::default();
    device.restart();
    for page in &dirty {
        assert!(device
            .held(page)
            .values()
            .all(|row| row.title == "while closed"));
    }
    let counters = &device.model().counters;
    (
        counters.query_adds,
        counters.opens,
        counters.reruns,
        counters.rerun_pages,
        counters.rows_returned,
    )
}

#[test]
fn a_restarted_device_resumes_from_its_inbox_without_re_reading_a_clean_page() {
    let small = restart(4);
    let large = restart(40);
    assert_eq!(small, (1, 0, 1, 2, 2));
    assert_eq!(small, large);
}

#[test]
fn an_inbox_page_the_device_does_not_hold_is_closed() {
    let mut device = holding("rows-unknown.db", 2);
    let stranger = {
        let mut model = device.model();
        let id = model.page_id();
        model.pages.insert(
            id.clone(),
            Page {
                group: 0,
                after: None,
                through: None,
                members: Vec::new(),
                dirty: true,
            },
        );
        model.counters = Counters::default();
        model.publish();
        id
    };
    device.settle();
    let model = device.model();
    assert!(!model.pages.contains_key(&stranger));
    assert_eq!(
        (model.counters.closes, model.counters.reruns),
        (1, 0),
        "the stranger is closed, never re-run"
    );
}

#[test]
fn a_page_answers_its_scope_entry_s_retained_result() {
    let mut device = Device::new("rows-result.db", seeded(1, 3));
    device.hold(0, 3);
    let key = subscription(0, 3).result_cache_key;
    let entry = device
        .driver()
        .db()
        .result()
        .read(&key)
        .unwrap()
        .expect("the page's write retains the query's result");
    let paths = String::from_utf8_lossy(&entry.paths).into_owned();
    assert_eq!(paths.matches("\"path\"").count(), 3, "{paths}");
    assert_eq!(entry.function, FUNCTION);
    let pending = device.driver().read_pending().unwrap();
    assert_eq!(pending.scope, 0, "the entry's page has landed");
}

fn responses(changes: usize) -> usize {
    let mut device = holding(&format!("rows-responses-{changes}.db"), 4);
    let page = device.page_of(1);
    let row = device.model().pages[&page].members[0].0.clone();
    for change in 0..changes {
        device.model().write(
            &row,
            Some(Row {
                group: 1,
                title: format!("{change}"),
            }),
        );
        device.settle();
    }
    device.driver().session.mutation_ts.len()
}

#[test]
fn page_mutations_leave_no_response_behind() {
    let small = responses(10);
    let large = responses(100);
    assert_eq!(small, 0);
    assert_eq!(small, large);
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Hold,
    Bulk,
    Drop,
    Insert,
    Rename,
    Move,
    Delete,
    Revoke,
    Grant,
    Offline,
    Settle,
    Restart,
    Rotate,
}

const STEPS: [Step; 16] = [
    Step::Hold,
    Step::Bulk,
    Step::Hold,
    Step::Insert,
    Step::Insert,
    Step::Drop,
    Step::Insert,
    Step::Rename,
    Step::Move,
    Step::Delete,
    Step::Revoke,
    Step::Grant,
    Step::Offline,
    Step::Settle,
    Step::Restart,
    Step::Rotate,
];

/// One drawn step of the consistency law.
fn step(device: &mut Device, tc: &hegel::TestCase) {
    let step = STEPS[tc.draw(gs::integers::<usize>().max_value(STEPS.len() - 1))];
    let group = tc.draw(gs::integers::<u8>().max_value(1));
    let offline = device.model().offline;
    let rows = device.model().rows.keys().cloned().collect::<Vec<_>>();
    match step {
        Step::Hold if !offline => {
            // A first page past the page bound opens in pieces, like any other.
            let items = if tc.draw(gs::booleans()) {
                tc.draw(gs::integers::<usize>().min_value(1).max_value(4))
            } else {
                tc.draw(
                    gs::integers::<usize>()
                        .min_value(PAGE + 1)
                        .max_value(3 * PAGE),
                )
            };
            device.hold(group, items);
        }
        Step::Bulk => {
            let first = tc.draw(gs::integers::<u32>().max_value(499));
            let count = tc.draw(gs::integers::<u32>().min_value(1).max_value(40));
            let mut model = device.model();
            for slot in first..first + count {
                model.write(&format!("r{slot:06}"), Some(Row::new(group, "bulk")));
            }
        }
        Step::Drop if !offline && !device.scope.is_empty() => {
            let index = tc.draw(gs::integers::<usize>().max_value(device.scope.len() - 1));
            device.drop_query(index);
        }
        Step::Insert => {
            let slot = tc.draw(gs::integers::<u32>().max_value(499));
            let title = tc.draw(gs::text().max_size(3));
            device
                .model()
                .write(&format!("r{slot:06}"), Some(Row { group, title }));
        }
        Step::Rename | Step::Move | Step::Delete if !rows.is_empty() => {
            let id = tc.draw(gs::sampled_from(rows));
            let row = match step {
                Step::Delete => None,
                Step::Move => Some(Row {
                    group,
                    ..device.model().rows[&id].clone()
                }),
                _ => Some(Row {
                    title: tc.draw(gs::text().max_size(3)),
                    ..device.model().rows[&id].clone()
                }),
            };
            device.model().write(&id, row);
        }
        Step::Revoke => device.model().access(group, false),
        Step::Grant => device.model().access(group, true),
        Step::Offline => {
            let mut model = device.model();
            if model.offline {
                model.online();
            } else {
                model.offline = true;
            }
        }
        Step::Settle if !offline => {
            device.settle();
        }
        Step::Restart if !offline => device.restart(),
        Step::Rotate => device.model().rotate(),
        _ => {}
    }
}

/// Once the inbox reads empty, the device holds a page for every replicated query its app holds,
/// every page holds exactly what a full re-run of it returns, and no row outlives every page that
/// returned it, across restarts.
#[test]
fn an_empty_inbox_leaves_every_held_page_equal_to_a_full_re_run() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut device = Device::new("rows-consistency.db", seeded(2, 4));
        let steps = tc.draw(gs::integers::<usize>().min_value(4).max_value(32));
        for _ in 0..steps {
            step(&mut device, &tc);
        }
        device.model().online();
        device.settle();
        let held = device.pages();
        let model_pages = device.model().pages.clone();
        assert_eq!(
            held,
            model_pages.keys().cloned().collect::<BTreeSet<_>>(),
            "the device holds exactly the pages the deployment holds for it"
        );
        let scopes = device
            .driver()
            .rows
            .pages
            .values()
            .map(|page| page.scope.clone())
            .collect::<BTreeSet<_>>();
        let wanted = device
            .scope
            .iter()
            .map(|entry| remote::driver::testkit::remote_subscription_key(entry).unwrap())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            scopes, wanted,
            "every held query has a page, and only those"
        );
        for entry in device.scope.clone() {
            let key = remote::driver::testkit::remote_subscription_key(&entry).unwrap();
            let mut windows = device
                .driver()
                .rows
                .pages
                .iter()
                .filter(|(_, page)| page.scope == key)
                .map(|(id, _)| model_pages[id].clone())
                .collect::<Vec<_>>();
            windows.sort_by(|left, right| left.after.cmp(&right.after));
            let expected = windows
                .iter()
                .flat_map(|page| device.model().window(page))
                .map(|(id, _)| id)
                .collect::<Vec<_>>();
            assert_eq!(
                retained(&mut device, &entry),
                expected,
                "the entry's result spans all of its pages"
            );
        }
        let mut returned = BTreeMap::new();
        for (id, page) in &model_pages {
            assert!(!page.dirty, "page {id} is dirty behind an empty inbox");
            let expected = device
                .model()
                .window(page)
                .into_iter()
                .collect::<BTreeMap<_, _>>();
            assert_eq!(
                device.held(id),
                expected,
                "page {id} differs from a full re-run"
            );
            returned.extend(expected);
        }
        let store = device.driver().db();
        let ever = device.model().ever.clone();
        for id in &ever {
            assert_eq!(
                Device::row(&store, id),
                returned.get(id).cloned(),
                "row {id} is held by exactly the pages that return it"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A page that grew past `2B` rows splits: its later pieces hold the rows it held before, and
/// the remainder past the pieces re-runs from the inbox.
#[test]
fn a_split_hands_its_rows_to_its_pieces() {
    let mut device = Device::new("rows-split.db", seeded(1, 3));
    device.hold(0, 3);
    let page = device.page_of(0);
    for index in 1..=9 {
        device.model().write(
            &format!("r0002{index:02}"),
            Some(Row {
                group: 0,
                title: "new".to_owned(),
            }),
        );
    }
    device.settle();
    let pieces = device.model().pages.clone();
    assert!(pieces.len() > PIECES, "the page split past its pieces");
    let mut held = BTreeMap::new();
    for (id, piece) in &pieces {
        let expected = device
            .model()
            .window(piece)
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        assert_eq!(device.held(id), expected, "piece {id} of {page}");
        held.extend(expected);
    }
    assert_eq!(held.len(), 12);
}

/// A split entry's retained result spans every piece, in order: watchers see all of its rows.
#[test]
fn a_split_entry_s_retained_result_names_every_piece_s_rows() {
    let mut device = Device::new("rows-split-result.db", seeded(1, 3));
    device.hold(0, 3);
    for index in 1..=9 {
        device.model().write(
            &format!("r0002{index:02}"),
            Some(Row {
                group: 0,
                title: "new".to_owned(),
            }),
        );
        device.settle();
    }
    let expected = device.model().rows.keys().cloned().collect::<Vec<_>>();
    let entry = device
        .driver()
        .db()
        .result()
        .read(&subscription(0, 3).result_cache_key)
        .unwrap()
        .unwrap();
    let paths: JsonValue = serde_json::from_slice(&entry.paths).unwrap();
    let rows = paths["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["path"].as_str().unwrap().to_owned(),
                row["rowId"].as_str().unwrap().to_owned(),
            )
        })
        .collect::<Vec<_>>();
    let named = (0..expected.len())
        .map(|index| (format!("/page/{index}"), expected[index].clone()))
        .collect::<Vec<_>>();
    assert!(device.model().pages.len() > 1, "the entry split");
    assert_eq!(rows, named, "the result names every piece's rows in order");
    let skeleton: JsonValue = serde_json::from_slice(&entry.skeleton).unwrap();
    assert_eq!(skeleton["page"].as_array().unwrap().len(), expected.len());
}

/// Rows per page on the deployment itself, past twice which a page splits.
const PAGE: usize = remote::page::PAGE_ROWS;

/// The row ids an entry's retained result names, in order.
fn retained(device: &mut Device, entry: &RemoteSubscription) -> Vec<String> {
    device
        .driver()
        .db()
        .result()
        .read(&entry.result_cache_key)
        .unwrap()
        .map(|result| {
            let paths: JsonValue = serde_json::from_slice(&result.paths).unwrap();
            paths["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["rowId"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

/// Opens the first page of `items` over `rows` rows at the deployment's own bound, and checks
/// the device holds exactly the query's rows, in order, in pieces of at most twice the bound
/// that tile it. Answers the pieces and the turn's tick.
fn first(name: &str, rows: usize, items: usize) -> (usize, RemoteTick) {
    let mut model = seeded(1, rows);
    model.bound = PAGE;
    let mut device = Device::new(name, model);
    let tick = device.hold(0, items);
    let query = device
        .model()
        .rows
        .keys()
        .take(items)
        .cloned()
        .collect::<Vec<_>>();
    let pages = device.model().pages.clone();
    let model = device.model();
    let counters = (model.counters.opens, model.counters.query_adds);
    drop(model);
    assert_eq!(
        counters,
        (1, 1),
        "one open and the inbox, never a live subscription"
    );
    assert_eq!(
        device.pages(),
        pages.keys().cloned().collect::<BTreeSet<_>>()
    );
    let mut tiled = Vec::new();
    let mut windows = pages.values().collect::<Vec<_>>();
    windows.sort_by(|left, right| left.after.cmp(&right.after));
    for page in windows {
        assert!(
            !page.dirty && page.members.len() <= 2 * PAGE,
            "a piece past the bound"
        );
        tiled.extend(page.members.iter().map(|(id, _)| id.clone()));
    }
    assert_eq!(tiled, query, "the pieces tile the query's rows");
    for (id, page) in &pages {
        let expected = device
            .model()
            .window(page)
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        assert_eq!(device.held(id), expected, "piece {id} holds its window");
    }
    assert_eq!(retained(&mut device, &subscription(0, items)), query);
    assert_eq!(device.driver().read_pending().unwrap().scope, 0);
    (pages.len(), tick)
}

/// A first page past the page bound opens in pieces by the split rule: whole up to twice the
/// bound, and past it pieces of the bound until what remains fits.
#[test]
fn a_first_page_over_the_bound_opens_in_pieces_that_tile_it() {
    for (rows, pieces) in [(65, 1), (128, 1), (129, 2), (300, 4), (1_000, 15)] {
        let name = format!("rows-first-{rows}.db");
        assert_eq!(first(&name, rows, rows).0, pieces, "{rows} rows");
    }
    assert_eq!(first("rows-first-pinned.db", 400, 129).0, 2);
}

#[test]
fn a_first_page_of_any_drawn_size_opens_as_its_rows() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let rows = tc.draw(gs::integers::<usize>().min_value(1).max_value(3_000));
        let items = tc.draw(gs::integers::<usize>().min_value(1).max_value(3_000));
        first("rows-first-drawn.db", rows, items);
    })
    .settings(
        hegel::Settings::new()
            .test_cases(64)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// An open's work on the device grows with the rows it returns: one open, every row once, and
/// the same store writes per piece at 1x and 10x.
#[test]
fn a_first_page_open_costs_what_it_returns() {
    let (small, small_tick) = first("rows-first-cost-200.db", 200, 200);
    let (large, large_tick) = first("rows-first-cost-2000.db", 2_000, 2_000);
    assert_eq!((small, large), (3, 31));
    assert_eq!(small_tick.pull_attempted, small);
    assert_eq!(large_tick.pull_attempted, large);
    assert_eq!(
        small_tick.store_writes / small,
        large_tick.store_writes / large
    );
}

/// A page write a crash cut short is dropped at reopen: the deployment forgets the page, its
/// query opens a fresh one, and the device holds exactly the deployment's pages again.
#[test]
fn a_page_write_lost_to_a_crash_reopens_its_query() {
    let mut device = holding("rows-lost.db", 2);
    let lost = device.page_of(0);
    let key = RowsLane::key(&lost);
    let store = device.driver().db();
    let receipt = store.remote().page().receipt().read(&key).unwrap().unwrap();
    store.close().unwrap();
    let store = Device::store(&device.path);
    store
        .remote()
        .page()
        .attempt()
        .write(&key, &receipt.page_id.replace(['0', '1'], "2"))
        .unwrap();
    store.close().unwrap();
    drop(store);
    device.driver = None;
    device.model().counters = Counters::default();
    device.restart_closed();
    let model = device.model();
    assert!(!model.pages.contains_key(&lost), "the lost page is closed");
    assert_eq!((model.counters.closes, model.counters.opens), (1, 1));
    drop(model);
    assert_eq!(
        device.pages(),
        device
            .model()
            .pages
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(device.driver().read_pending().unwrap().scope, 0);
}

fn rebase(groups: u8) -> (usize, usize, usize, usize) {
    let mut device = holding(&format!("rows-rebase-{groups}.db"), groups);
    let before = device.pages();
    device.model().counters = Counters::default();
    device.model().rotate();
    device.settle();
    let after = device.pages();
    assert!(after.is_disjoint(&before), "every page is opened again");
    let model_pages = device.model().pages.clone();
    assert_eq!(after, model_pages.keys().cloned().collect::<BTreeSet<_>>());
    for (id, page) in &model_pages {
        let expected = device
            .model()
            .window(page)
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        assert_eq!(device.held(id), expected);
    }
    for key in before {
        assert!(device
            .driver()
            .db()
            .remote()
            .member()
            .list(&RowsLane::key(&key))
            .unwrap()
            .is_empty());
    }
    let counters = &device.model().counters;
    (
        counters.rebases,
        counters.opens,
        counters.closes,
        counters.reruns,
    )
}

/// After `rows.rotate` the replica is answered `EMBEDDED_REBASE`, opens one page per query it
/// holds at the new epoch, and releases the old pages only once the new ones hold their rows.
#[test]
fn a_rotated_epoch_rebases_the_replica_which_opens_its_pages_again() {
    let small = rebase(4);
    let large = rebase(40);
    assert_eq!(small, (1, 4, 0, 0));
    assert_eq!(large, (1, 40, 0, 0));
}

/// The epoch a replica's pages were opened at survives a restart: nothing is opened again.
#[test]
fn a_restarted_replica_keeps_the_epoch_it_rebased_to() {
    let mut device = holding("rows-rebase-restart.db", 3);
    device.model().rotate();
    device.settle();
    let held = device.pages();
    let page = device.page_of(1);
    let row = device.model().pages[&page].members[0].0.clone();
    device.model().offline = true;
    device.model().write(
        &row,
        Some(Row {
            group: 1,
            title: "while closed".to_owned(),
        }),
    );
    device.model().offline = false;
    device.model().counters = Counters::default();
    device.restart();
    assert_eq!(device.held(&page)[&row].title, "while closed");
    let rebases = device.model().counters.rebases;
    let opens = device.model().counters.opens;
    assert_eq!((rebases, opens), (0, 0));
    assert_eq!(device.pages(), held);
}

/// A cleared store's replica, and one a reclaimed replay left, are removed on the deployment
/// once, and the store forgets them.
#[test]
fn a_replica_the_store_left_is_removed_once() {
    let mut device = holding("rows-retire.db", 2);
    let store = device.driver().db();
    let cleared = store.replica().id().unwrap();
    store.identity().clear().unwrap();
    let rotated = store.replica().id().unwrap();
    store.replica().rotate().unwrap();
    device.settle();
    device.write_scope();
    let hex = |bytes: [u8; 16]| {
        remote::push::ReplicaId::decode(bytes)
            .unwrap()
            .as_str()
            .to_owned()
    };
    let mut removed = device.model().removed.clone();
    removed.sort_unstable();
    let mut expected = vec![hex(cleared), hex(rotated)];
    expected.sort_unstable();
    assert_eq!(removed, expected);
    assert!(store.remote().retired().list(8).unwrap().is_empty());
}
