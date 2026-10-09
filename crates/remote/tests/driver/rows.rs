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
use super::stepped::Pace;
use super::*;
use crate::HEAP;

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

/// Law (Converge, Fan): a device that watches its pages keeps them current with no fan. Over
/// drawn groups and a drawn run of writes (a head writer appending rows past every page, renames
/// and deletes) interleaved with the device's turns, once writes stop every page the device holds
/// lists exactly its window's rows as the deployment holds them, no write dirtied a watched page,
/// and no page was re-run except to tile one that outgrew one page.
#[test]
fn watched_pages_converge_under_a_drawn_head_writer() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let groups = tc.draw(gs::integers::<u8>().min_value(1).max_value(3));
        let name = format!("rows-watched-{}.db", tc.draw(gs::integers::<u32>()));
        let mut device = Device::watching(&name, seeded(groups, 3));
        for group in 0..groups {
            device.scope.push(subscription(group, 2));
        }
        device.write_scope();
        let writes = tc.draw(gs::integers::<usize>().min_value(1).max_value(16));
        for write in 0..writes {
            let group = tc.draw(gs::integers::<u8>().min_value(0).max_value(groups - 1));
            let rows = device
                .model()
                .rows
                .iter()
                .filter(|(_, row)| row.group == group)
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>();
            let kind = tc.draw(gs::integers::<u8>().min_value(0).max_value(2));
            let pick = tc.draw(
                gs::integers::<usize>()
                    .min_value(0)
                    .max_value(rows.len().max(1) - 1),
            );
            match (kind, rows.get(pick)) {
                (1, Some(id)) => device.model().write(
                    id,
                    Some(Row {
                        group,
                        title: format!("w{write}"),
                    }),
                ),
                (2, Some(id)) => device.model().write(id, None),
                _ => {
                    let id = format!("z{write:06}{group}");
                    device.model().write(
                        &id,
                        Some(Row {
                            group,
                            title: format!("w{write}"),
                        }),
                    );
                }
            }
            for _ in 0..tc.draw(gs::integers::<usize>().min_value(0).max_value(2)) {
                task::block_on(device.driver().pull(|| false)).unwrap();
            }
        }
        device.settle();
        let held = device.pages();
        let model = device.model();
        assert!(model
            .pages
            .values()
            .all(|page| page.watched && !page.dirty || page.members.is_empty()));
        let expected = held
            .into_iter()
            .map(|page| {
                let window = model.pages.get(&page).map(|held| model.window(held));
                (page, window.unwrap_or_default())
            })
            .collect::<Vec<_>>();
        drop(model);
        for (page, window) in expected {
            let held = device.held(&page);
            let want = window.into_iter().collect::<BTreeMap<_, _>>();
            assert_eq!(held, want, "page {page}");
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(40)
            .derandomize(true)
            .database(None),
    )
    .run();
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

/// The record a page opened for `entry` under `id` is known by.
fn held_record(id: &str, entry: &RemoteSubscription) -> storage::RemoteHeldPage {
    storage::RemoteHeldPage {
        subscription: RowsLane::key(id),
        scope: remote::driver::testkit::remote_subscription_key(entry),
        function: FUNCTION.to_owned(),
        args: entry.pull_args.clone(),
        position: String::new(),
        result: None,
        epoch: 0,
        result_key: entry.result_cache_key.clone(),
    }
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
                watched: false,
            },
        );
        let page = storage::RemotePageWrite {
            subscription: RowsLane::key(&id),
            members: Vec::new(),
            projections: Vec::new(),
            merge: Vec::new(),
            blobs: Vec::new(),
            received_time: 0,
            result: None,
        };
        let receipt = WriteQueue::receipt();
        let remote = store.remote();
        remote
            .page()
            .attempt()
            .write(&page.subscription, &receipt.page_id)
            .unwrap();
        remote
            .held()
            .write(page, &receipt, &held_record(&id, &entry))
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
        written: Vec::new(),
        model,
        pace: Pace::default(),
        watch: false,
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
                watched: false,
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
    Next,
    Boundary,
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
    Cut,
}

const STEPS: [Step; 20] = [
    Step::Hold,
    Step::Next,
    Step::Boundary,
    Step::Bulk,
    Step::Hold,
    Step::Next,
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
    Step::Cut,
];

/// A group revoked and the epoch rotated in one breath, while a later page of the group may be
/// held: its first page reopens refused, so the later page opens alone, refused too.
fn cut(device: &mut Device, tc: &hegel::TestCase, group: u8) {
    let laters = device
        .scope
        .iter()
        .filter(|entry| {
            entry
                .pull_args
                .pointer("/paginationOpts/cursor")
                .and_then(storage::Value::as_str)
                .is_some()
        })
        .filter_map(|entry| u8::try_from(group_of(&entry.pull_args)?).ok())
        .collect::<Vec<_>>();
    let group = if laters.is_empty() {
        group
    } else {
        tc.draw(gs::sampled_from(laters))
    };
    let mut model = device.model();
    model.access(group, false);
    model.rotate();
}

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
        Step::Next if !offline && !device.scope.is_empty() => {
            // The app reads a held query's next page with the continue cursor its result answers.
            let index = tc.draw(gs::integers::<usize>().max_value(device.scope.len() - 1));
            let entry = device.scope[index].clone();
            if let Some(cursor) = device.continued(&entry) {
                let items = tc.draw(gs::integers::<usize>().min_value(1).max_value(PAGE + 4));
                let group = u8::try_from(group_of(&entry.pull_args).unwrap()).unwrap();
                device.watch(later(group, items, &cursor));
            }
        }
        Step::Boundary => {
            // A write at a page's end: its last row leaves or moves, or a row lands just past it.
            let ends = device
                .model()
                .pages
                .values()
                .filter_map(|page| page.through.clone())
                .collect::<Vec<_>>();
            if !ends.is_empty() {
                let end = tc.draw(gs::sampled_from(ends));
                let past = format!("r{:06}", end[1..].parse::<u32>().unwrap() + 1);
                let mut model = device.model();
                match tc.draw(gs::integers::<u8>().max_value(2)) {
                    0 => model.write(&end, None),
                    1 => model.write(&end, Some(Row::new(group, "moved"))),
                    _ => model.write(&past, Some(Row::new(group, "past"))),
                }
            }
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
                model.offline = false;
            }
        }
        Step::Settle if !offline => {
            device.settle();
        }
        Step::Restart if !offline => device.restart(),
        Step::Rotate => device.model().rotate(),
        Step::Cut => cut(device, tc, group),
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
        // Page writes land a fixed number of polls late, in turn, so socket ingress lands between
        // a write's start and its commit in one repeatable order rather than the scheduler's. It
        // is not drawn, so the derandomized histories stay the ones they were.
        device.pace.write(vec![0, 1, 3, 0, 2]);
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
        assert_eq!(
            scopes,
            wanted(&device),
            "every held query has a page, and only those"
        );
        for entry in device.scope.clone() {
            let key = remote::driver::testkit::remote_subscription_key(&entry);
            if !scopes.contains(&key) {
                continue;
            }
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
        tiles(&mut device, &scopes, &model_pages);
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
                "row {id} is stored only while a held page returns it"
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

/// The scope entries the device should hold pages for: every one, since a later page opens after
/// the page it continues or alone from its cursor.
fn wanted(device: &Device) -> BTreeSet<String> {
    device
        .scope
        .iter()
        .map(remote::driver::testkit::remote_subscription_key)
        .collect()
}

/// A query read page by page: each later page starts where the page it continues ends, so the
/// two hold the query's rows between them in order, without a gap or a repeat.
fn tiles(device: &mut Device, scopes: &BTreeSet<String>, model_pages: &BTreeMap<String, Page>) {
    for entry in device.scope.clone() {
        let Some(cursor) = entry
            .pull_args
            .pointer("/paginationOpts/cursor")
            .and_then(storage::Value::as_str)
        else {
            continue;
        };
        let key = remote::driver::testkit::remote_subscription_key(&entry);
        if !scopes.contains(&key) {
            continue;
        }
        let before = device.scope.clone().into_iter().find(|earlier| {
            earlier.pull_args.get("group") == entry.pull_args.get("group")
                && scopes.contains(&remote::driver::testkit::remote_subscription_key(earlier))
                && device.continued(earlier).as_deref() == Some(cursor)
        });
        let Some(before) = before else { continue };
        let windows = |device: &mut Device, entry: &RemoteSubscription| {
            let key = remote::driver::testkit::remote_subscription_key(entry);
            device
                .driver()
                .rows
                .pages
                .iter()
                .filter(|(_, page)| page.scope == key)
                .map(|(id, _)| model_pages[id].clone())
                .collect::<Vec<_>>()
        };
        let first = windows(device, &before);
        let rest = windows(device, &entry);
        if first.is_empty() || rest.is_empty() {
            continue;
        }
        let group = first[0].group;
        let from = first.iter().map(|page| page.after.clone()).min().flatten();
        let through = rest
            .iter()
            .map(|page| page.through.clone())
            .max_by(|left, right| match (left, right) {
                (None, _) | (_, None) => left.is_none().cmp(&right.is_none()),
                _ => left.cmp(right),
            })
            .flatten();
        let span = Page {
            group,
            after: from,
            through,
            members: Vec::new(),
            dirty: false,
            watched: false,
        };
        let expected = device
            .model()
            .window(&span)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        let mut read = retained(device, &before);
        read.extend(retained(device, &entry));
        assert_eq!(
            read, expected,
            "a page and the page it continues tile the query"
        );
    }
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

/// A watching device watches every page it holds by the end of the turn that opened it: no wake
/// may follow, and a page no watch names is written without holders, so no write would reach it.
#[test]
fn a_watching_device_watches_the_pages_a_turn_opened() {
    let mut device = Device::watching("rows-opened-watched.db", seeded(1, 3));
    device.scope.push(subscription(0, 2));
    let scope = held(device.scope.clone());
    device.driver().scope(scope);
    task::block_on(device.driver().pull(|| false)).unwrap();
    let held = device.pages();
    assert!(!held.is_empty(), "the turn opened the entry's page");
    assert_eq!(device.model().watched_pages(), held);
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
        .map_or_default(|result| {
            let paths: JsonValue = serde_json::from_slice(&result.paths).unwrap();
            paths["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["rowId"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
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

/// A page write that failed in this store instance leaves its attempt behind; the actor that
/// starts next over the same store resolves it in place instead of exiting, drops the page, and
/// the device holds exactly the deployment's pages again.
#[test]
fn a_page_write_that_failed_in_this_store_instance_resolves_when_its_actor_starts_again() {
    let mut device = holding("rows-failed.db", 2);
    let lost = device.page_of(0);
    let key = RowsLane::key(&lost);
    let store = device.driver().db();
    let receipt = store.remote().page().receipt().read(&key).unwrap().unwrap();
    store
        .remote()
        .page()
        .attempt()
        .write(&key, &receipt.page_id.replace(['0', '1'], "2"))
        .unwrap();
    device.driver = None;
    device.model().counters = Counters::default();
    device.restart_on(store);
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
        assert_eq!(
            device
                .driver()
                .db()
                .remote()
                .member()
                .list(&RowsLane::key(&key))
                .unwrap(),
            []
        );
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
    assert_eq!(
        store.remote().retired().list(8).unwrap(),
        Vec::<Vec<u8>>::new()
    );
}

/// The rows `entries`' retained results name, one after another: the query as the app renders
/// it, read page by page.
fn read(device: &mut Device, entries: &[RemoteSubscription]) -> Vec<String> {
    entries
        .iter()
        .flat_map(|entry| retained(device, entry))
        .collect()
}

fn group_rows(device: &Device, group: u8) -> Vec<String> {
    device
        .model()
        .rows
        .iter()
        .filter(|(_, row)| row.group == group)
        .map(|(id, _)| id.clone())
        .collect()
}

/// A paginated query read page by page opens each later page after the page it continues, with
/// no live subscription and across a restart: its pages hold exactly the query's rows, in order,
/// and stay a full re-run through inserts, deletes and moves at the pages' boundaries.
#[test]
fn a_paginated_query_read_page_by_page_holds_its_rows_in_order() {
    let mut device = Device::new("rows-paginated.db", seeded(2, 12));
    let mut entries = vec![subscription(0, 4)];
    device.watch(entries[0].clone());
    device.restart();
    for items in [3, 100] {
        let cursor = device
            .continued(entries.last().unwrap())
            .expect("a page past the first");
        let entry = later(0, items, &cursor);
        device.watch(entry.clone());
        entries.push(entry);
    }
    assert_eq!(read(&mut device, &entries), group_rows(&device, 0));
    let model = device.model();
    assert_eq!(
        (model.counters.opens, model.counters.query_adds),
        (3, 2),
        "each page opens once; the inbox is the one subscription, taken up again at the restart"
    );
    let mut afters = model
        .pages
        .values()
        .filter_map(|page| page.after.clone())
        .collect::<Vec<_>>();
    drop(model);
    afters.sort_unstable();
    assert!(afters.contains(&"r003000".to_owned()) && afters.contains(&"r006000".to_owned()));
    let mut model = device.model();
    model.write("r003000", None);
    model.write("r003500", Some(Row::new(0, "past")));
    model.write("r002500", Some(Row::new(0, "inside")));
    model.write("r006001", Some(Row::new(0, "moved in")));
    model.write("r006000", Some(Row::new(1, "moved out")));
    drop(model);
    device.settle();
    assert_eq!(read(&mut device, &entries), group_rows(&device, 0));
    assert_eq!(device.driver().read_pending().unwrap().scope, 0);
}

/// The scope entry for the page of `group` past the row a local cursor names, `items` rows long.
fn local(group: u8, items: usize, row: &str) -> RemoteSubscription {
    RemoteSubscription {
        pull_fn: FUNCTION.to_owned(),
        pull_args: remote::sync::decode(serde_json::json!({ "group": group, "paginationOpts": { "numItems": items, "cursor": null } })).unwrap(),
        result_cache_key: format!("result:{group}:{items}:local:{row}"),
        cursor: Some(RemoteCursor {
            path: "/paginationOpts/cursor".to_owned(),
            boundary: remote::sync::decode(serde_json::json!({ "rowId": row, "values": [] })).unwrap(),
        }),
        end: None,
    }
}

/// A later page named by its local cursor's boundary row opens after the held page whose last
/// row that is; one whose hosted cursor continues no held page opens alone from it; one whose
/// cursor names no row is orphaned, refused on its own query once and never on the connection.
#[test]
fn a_later_page_opens_after_its_page_alone_from_its_cursor_or_refused_on_its_query() {
    let mut device = Device::new("rows-paginated-local.db", seeded(1, 8));
    let first = subscription(0, 3);
    device.watch(first.clone());
    let next = local(0, 3, "r002000");
    device.watch(next.clone());
    assert_eq!(
        read(&mut device, &[first, next]),
        group_rows(&device, 0)[..6].to_vec()
    );
    assert_eq!(device.model().counters.lone, 0);
    let tick = device.watch(later(0, 3, "r999000"));
    let (opens, lone) = {
        let model = device.model();
        (model.counters.opens, model.counters.lone)
    };
    assert_eq!(
        (tick.pull_diagnostics, tick.refusals.len(), opens, lone),
        (0, 0, 3, 1)
    );
    let mut nameless = local(0, 3, "r003000");
    nameless.cursor = Some(RemoteCursor {
        path: "/paginationOpts/cursor".to_owned(),
        boundary: remote::sync::decode(serde_json::json!({ "values": [] })).unwrap(),
    });
    let tick = device.watch(nameless.clone());
    assert_eq!(
        tick.pull_diagnostics, 0,
        "a query's refusal is not the pull lane's"
    );
    assert_eq!(
        tick.refusals
            .iter()
            .map(|refusal| (refusal.result_cache_key.clone(), refusal.message.is_some()))
            .collect::<Vec<_>>(),
        vec![(nameless.result_cache_key, true)]
    );
    assert!(device.settle().refusals.is_empty(), "reported once");
    let pending = device.driver().read_pending().unwrap();
    assert_eq!((pending.scope, pending.refused), (0, 1));
}

/// A later page whose local cursor names a row no held page ends at opens alone past that row,
/// with no page of its query held: it holds exactly the rows after it, and stays a full re-run.
#[test]
fn a_lone_local_cursor_opens_the_rows_past_its_row_with_no_first_page_held() {
    let mut device = Device::new("rows-lone-local.db", seeded(1, 12));
    let rows = group_rows(&device, 0);
    let entry = local(0, 4, &rows[5]);
    let tick = device.watch(entry.clone());
    assert_eq!(tick.refusals, []);
    assert_eq!(retained(&mut device, &entry), rows[6..10].to_vec());
    let model = device.model();
    assert_eq!((model.counters.opens, model.counters.lone), (1, 1));
    drop(model);
    device.model().write(&rows[7], None);
    device.settle();
    assert_eq!(
        retained(&mut device, &entry),
        [&rows[6], &rows[8], &rows[9]].map(String::clone).to_vec(),
        "the page ends where it first ended, and a row that left it leaves"
    );
    let pending = device.driver().read_pending().unwrap();
    assert_eq!((pending.scope, pending.refused), (0, 0));
}

/// A later page whose hosted cursor continues no page the replica holds, as a cursor handed over
/// from elsewhere does, opens alone from that cursor and holds the rows past it.
#[test]
fn a_lone_hosted_cursor_opens_the_rows_past_it_with_no_first_page_held() {
    let mut device = Device::new("rows-lone-hosted.db", seeded(1, 12));
    let rows = group_rows(&device, 0);
    let entry = later(0, 3, &rows[3]);
    let tick = device.watch(entry.clone());
    assert_eq!(tick.refusals, []);
    assert_eq!(retained(&mut device, &entry), rows[4..7].to_vec());
    let model = device.model();
    assert_eq!((model.counters.opens, model.counters.lone), (1, 1));
    drop(model);
}

/// A device holding `group 0`'s first page of one row and the later page past it, `bulk + 3`
/// rows long, whose group is revoked and whose epoch rotates while it is offline: at the next
/// settle its first page reopens refused, so the later page continues no held page and opens
/// alone, refused too. Returns the later entry and the rows its retained result names.
fn orphaning(name: &str, bulk: u32) -> (Device, RemoteSubscription, Vec<String>) {
    let mut device = Device::new(name, seeded(2, 4));
    device.hold(0, 1);
    let mut model = device.model();
    for slot in 392..392 + bulk {
        model.write(&format!("r{slot:06}"), Some(Row::new(0, "bulk")));
    }
    drop(model);
    let cursor = device.continued(&subscription(0, 1)).unwrap();
    let entry = later(0, 2 * bulk as usize + 26, &cursor);
    device.watch(entry.clone());
    let named = retained(&mut device, &entry);
    assert_eq!(
        named.len(),
        bulk as usize + 3,
        "the later page holds its rows"
    );
    let mut model = device.model();
    model.offline = true;
    model.access(0, false);
    model.rotate();
    model.online();
    drop(model);
    (device, entry, named)
}

/// A later page whose first page reopens refused opens alone from its cursor, and is refused on
/// its own query: its retained result is cleared, the refusal is reported once on that query and
/// never as a pull diagnostic, it is counted refused, and its rows leave the store, since no held
/// page returns them. Once its group is granted again it answers its rows, and the refusal ends.
#[test]
fn a_later_page_refused_alone_releases_its_rows_and_answers_once_granted() {
    let (mut device, entry, named) = orphaning("rows-orphan.db", 18);
    let tick = device.settle();
    assert_eq!(
        tick.pull_diagnostics, 0,
        "a query's refusal is not the pull lane's"
    );
    assert!(
        tick.refusals.iter().any(|refusal| {
            refusal.result_cache_key == entry.result_cache_key && refusal.message.is_some()
        }),
        "the later page's refusal is reported on it"
    );
    assert_eq!(retained(&mut device, &entry), Vec::<String>::new());
    let store = device.driver().db();
    for id in &named {
        assert_eq!(
            Device::row(&store, id),
            None,
            "row {id} outlives every page"
        );
    }
    let pending = device.driver().read_pending().unwrap();
    assert_eq!((pending.scope, pending.refused), (0, 2));
    assert!(device.settle().refusals.is_empty(), "reported once");

    device.model().access(0, true);
    let tick = device.settle();
    assert!(
        tick.refusals.iter().any(|refusal| {
            refusal.result_cache_key == entry.result_cache_key && refusal.message.is_none()
        }),
        "the refusal ends"
    );
    let past = group_rows(&device, 0)
        .into_iter()
        .filter(|id| id.as_str() > "r000000")
        .collect::<Vec<_>>();
    assert_eq!(
        retained(&mut device, &entry),
        past,
        "the later page opens again"
    );
    let pending = device.driver().read_pending().unwrap();
    assert_eq!((pending.scope, pending.refused), (0, 0));
}

/// A later page named by a local cursor, written to the scope beside its first page as a device
/// back online does, waits while that first page is still pending past its opened pieces: it is
/// neither reported nor counted refused, and opens after the page once its last piece is held.
#[test]
fn a_later_page_waits_unreported_while_its_first_page_is_pending() {
    let mut model = seeded(1, 400);
    model.bound = 4;
    let mut device = Device::new("rows-orphan-waits.db", model);
    let rows = group_rows(&device, 0);
    let first = subscription(0, 300);
    let local = RemoteSubscription {
        pull_fn: FUNCTION.to_owned(),
        pull_args: remote::sync::decode(
            serde_json::json!({ "group": 0, "paginationOpts": { "numItems": 3, "cursor": null } }),
        )
        .unwrap(),
        result_cache_key: "result:local".to_owned(),
        cursor: Some(RemoteCursor {
            path: "/paginationOpts/cursor".to_owned(),
            boundary: remote::sync::decode(serde_json::json!({ "rowId": rows[299], "values": [] }))
                .unwrap(),
        }),
        end: None,
    };
    device.scope.push(first.clone());
    device.scope.push(local.clone());
    let tick = device.write_scope();
    assert_eq!(
        (tick.pull_diagnostics, tick.pull_error),
        (0, None),
        "a later page whose first page is pending is not refused"
    );
    assert_eq!(retained(&mut device, &first), rows[..300].to_vec());
    assert_eq!(retained(&mut device, &local), rows[300..303].to_vec());
    let pending = device.driver().read_pending().unwrap();
    assert_eq!((pending.scope, pending.refused), (0, 0));
}

/// Store work and allocations of the settle that refuses a later page of `bulk + 3` rows and
/// releases them.
fn orphan_cost(bulk: u32) -> (u64, u64) {
    let (mut device, _, named) = orphaning(&format!("rows-orphan-cost-{bulk}.db"), bulk);
    let before = device.driver().db().work();
    let (usage, ()) = HEAP.measure(|| {
        device.settle();
    });
    let work = device.driver().db().work() - before;
    let store = device.driver().db();
    assert!(named.iter().all(|id| Device::row(&store, id).is_none()));
    (work, usage.blocks)
}

/// Releasing a refused later page's rows costs its rows: store work and allocations grow no
/// faster than the rows it named, at 1x and 10x.
#[test]
fn releasing_a_refused_later_page_s_rows_costs_its_rows() {
    let (work_1, blocks_1) = orphan_cost(60);
    let (work_10, blocks_10) = orphan_cost(600);
    println!(
        "cost matrix: releasing a refused later page, 63/603 rows: work {work_1}/{work_10}, \
         allocations {blocks_1}/{blocks_10}"
    );
    assert!(
        work_10 <= work_1 * 11 && blocks_10 <= blocks_1 * 11,
        "releasing a refused later page grows faster than its rows: work {work_1}/{work_10}, allocations \
         {blocks_1}/{blocks_10}"
    );
}

/// Counts of a first page of `rows` rows opened at the deployment's own bound and settled.
struct Opened {
    pieces: usize,
    tick: RemoteTick,
    counters: Counters,
    /// The longest position among the entry's pages.
    longest: usize,
}

fn settled(mut device: Device, entry: &RemoteSubscription, expected: &[String]) -> Opened {
    let tick = device.settle();
    assert_eq!(
        &retained(&mut device, entry),
        expected,
        "the pages tile the query"
    );
    let pages = device.model().pages.clone();
    assert!(pages
        .values()
        .all(|page| !page.dirty && page.members.len() <= 2 * PAGE));
    let longest = device
        .driver()
        .rows
        .pages
        .values()
        .map(|page| page.position.len())
        .max()
        .unwrap_or(0);
    let counters = std::mem::take(&mut device.model().counters);
    Opened {
        pieces: pages.len(),
        tick,
        counters,
        longest,
    }
}

fn opened(name: &str, rows: usize) -> Opened {
    let mut model = seeded(1, rows);
    model.bound = PAGE;
    model.pieces = 8;
    let expected = model.rows.keys().cloned().collect::<Vec<_>>();
    let mut device = Device::new(name, model);
    let entry = subscription(0, rows);
    let tick = device.hold(0, rows);
    let mut outcome = settled(device, &entry, &expected);
    outcome.tick.pull_attempted += tick.pull_attempted;
    outcome.tick.store_writes += tick.store_writes;
    outcome
}

/// An open larger than one mutation should hold settles in bounded mutations: one open, then the
/// pending remainder's re-runs, every row returned once, the same store writes per piece, and
/// positions of one length however long the chain of pending pages.
#[test]
fn an_open_past_one_mutation_settles_in_bounded_pieces_that_cost_what_they_return() {
    let small = opened("rows-bounded-2000.db", 2_000);
    let large = opened("rows-bounded-20000.db", 20_000);
    for (rows, outcome) in [(2_000, &small), (20_000, &large)] {
        let counters = &outcome.counters;
        assert_eq!((counters.opens, counters.query_adds), (1, 1));
        assert_eq!(counters.rows_returned, rows, "every row returned once");
        assert!(
            counters.most_rows <= (OPEN + 2) * PAGE,
            "{} rows in one mutation",
            counters.most_rows
        );
        assert!(counters.reruns <= rows / (7 * PAGE) + 1);
        // Each piece staged once, and each pending page once more before its re-run fills it.
        assert!(outcome.tick.pull_attempted <= outcome.pieces + counters.reruns);
    }
    assert_eq!(
        small.tick.store_writes / small.pieces,
        large.tick.store_writes / large.pieces
    );
    assert!(
        large.longest <= 8,
        "a position {} long after a chain of pending pages",
        large.longest
    );
}

fn grown(name: &str, growth: usize) -> Opened {
    let mut model = seeded(1, 100);
    model.bound = PAGE;
    model.pieces = 8;
    let mut device = Device::new(name, model);
    let entry = subscription(0, PAGE);
    device.hold(0, PAGE);
    let through = device
        .model()
        .pages
        .values()
        .next()
        .unwrap()
        .through
        .clone();
    assert_eq!(through.as_deref(), Some("r063000"), "the page is pinned");
    device.model().counters = Counters::default();
    let mut model = device.model();
    for row in 0..growth {
        let id = format!("r{:06}", (row % 63) * 1_000 + 1 + row / 63);
        model.write(&id, Some(Row::new(0, "grown")));
    }
    let expected = model
        .rows
        .keys()
        .filter(|id| id.as_str() <= "r063000")
        .cloned()
        .collect::<Vec<_>>();
    drop(model);
    settled(device, &entry, &expected)
}

/// A pinned page grown by 200 and 2,000 rows re-tiles in bounded re-runs: every row returned
/// about once, the same store writes per piece, and positions of one length.
#[test]
fn a_pinned_page_grown_re_tiles_in_bounded_re_runs() {
    let small = grown("rows-grown-200.db", 200);
    let large = grown("rows-grown-2000.db", 2_000);
    for (growth, outcome) in [(200, &small), (2_000, &large)] {
        let counters = &outcome.counters;
        assert!(counters.rows_returned <= growth + 3 * PAGE);
        assert!(counters.most_rows <= 10 * PAGE);
        assert!(counters.reruns <= growth / (7 * PAGE) + 2);
    }
    assert_eq!(
        small.tick.store_writes / small.pieces,
        large.tick.store_writes / large.pieces
    );
    assert!(
        large.longest <= 8,
        "a position {} long after a chain of pending pages",
        large.longest
    );
}

/// Writes the app's scope and runs a few turns with the socket down, each refused at connect.
fn offline_turns(device: &mut Device) {
    device.scope_write();
    for _ in 0..3 {
        let turn = crate::task::block_on(device.driver().pull(|| false));
        assert!(
            turn.as_ref().err().is_none_or(RemoteError::is_transient),
            "an offline turn ended the actor: {:?}",
            turn.err()
        );
    }
}

/// While the device is offline, no row it holds leaves the store, whatever queries the app drops
/// or opens: a dropped query's page stays held until the deployment has released it. Once the
/// device reconnects, every row is stored exactly while a held page returns it.
#[test]
fn a_query_dropped_offline_keeps_its_rows_until_its_page_is_released() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut device = Device::new("rows-dropped-offline.db", seeded(2, 12));
        for group in 0..2 {
            if tc.draw(gs::booleans()) {
                device.hold(
                    group,
                    tc.draw(gs::integers::<usize>().min_value(1).max_value(8)),
                );
            }
        }
        for entry in device.scope.clone() {
            if tc.draw(gs::booleans()) {
                if let Some(cursor) = device.continued(&entry) {
                    let group = u8::try_from(group_of(&entry.pull_args).unwrap()).unwrap();
                    let items = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
                    device.watch(later(group, items, &cursor));
                }
            }
        }
        let store = device.driver().db();
        let ever = device.model().ever.clone();
        let stored = ever
            .iter()
            .filter(|id| Device::row(&store, id).is_some())
            .cloned()
            .collect::<Vec<_>>();
        device.driver().session.connected = false;
        {
            let mut model = device.model();
            model.offline = false;
            model.connect_failures = usize::MAX;
        }
        let steps = tc.draw(gs::integers::<usize>().min_value(1).max_value(6));
        for _ in 0..steps {
            let group = tc.draw(gs::integers::<u8>().max_value(1));
            match tc.draw(gs::integers::<u8>().max_value(2)) {
                0 if !device.scope.is_empty() => {
                    let index = tc.draw(gs::integers::<usize>().max_value(device.scope.len() - 1));
                    let entry = device.scope.remove(index);
                    store.result().delete(&entry.result_cache_key).unwrap();
                }
                1 => {
                    let items = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
                    let entry = subscription(group, items);
                    if !device.scope.contains(&entry) {
                        device.scope.push(entry);
                    }
                }
                _ => {
                    let slot = tc.draw(gs::integers::<u32>().max_value(499));
                    device
                        .model()
                        .write(&format!("r{slot:06}"), Some(Row::new(group, "offline")));
                }
            }
            offline_turns(&mut device);
            for id in &stored {
                assert!(
                    Device::row(&store, id).is_some(),
                    "row {id} left the store while the device was offline"
                );
            }
        }
        {
            let mut model = device.model();
            model.connect_failures = 0;
            model.online();
        }
        device.settle();
        let model_pages = device.model().pages.clone();
        let mut returned = BTreeMap::new();
        for page in model_pages.values() {
            returned.extend(device.model().window(page));
        }
        for id in &device.model().ever.clone() {
            assert_eq!(
                Device::row(&store, id),
                returned.get(id).cloned(),
                "row {id} is stored only while a held page returns it"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// The first page of `group`, `items` rows long, pinned where `pin` says: past a row, or at the
/// end of the range (`None` inside).
fn pinned(group: u8, items: usize, end: Option<serde_json::Value>) -> RemoteSubscription {
    RemoteSubscription {
        end: end.map(|end| remote::sync::decode(end).unwrap()),
        ..subscription(group, items)
    }
}

/// Whatever pins the app moves a held query's page end to, and whatever the deployment writes
/// meanwhile, the page ends where the device pinned it once settled: its rows are the query's
/// rows through the pinned row, or through the end of the range. A moved pin reopens the pages in
/// place: no row both the old and the new page hold ever leaves the store while it does.
#[test]
fn a_moved_pin_reopens_the_page_where_the_device_pinned_it_and_keeps_its_rows() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut device = Device::new("rows-pinned.db", seeded(1, 12));
        let items = tc.draw(gs::integers::<usize>().min_value(1).max_value(6));
        let mut entry = subscription(0, items);
        device.watch(entry.clone());
        let steps = tc.draw(gs::integers::<usize>().min_value(1).max_value(6));
        for _ in 0..steps {
            let rows = group_rows(&device, 0);
            if tc.draw(gs::booleans()) && !rows.is_empty() {
                let end = match tc.draw(gs::integers::<u8>().max_value(2)) {
                    0 => None,
                    1 => Some(serde_json::json!({ "boundary": null })),
                    _ => Some(serde_json::json!({ "boundary": {
                        "rowId": tc.draw(gs::sampled_from(rows)),
                        "values": [],
                    } })),
                };
                let next = pinned(0, items, end);
                let store = device.driver().db();
                let kept = retained(&mut device, &entry);
                device.scope = vec![next.clone()];
                device.scope_write();
                loop {
                    crate::task::block_on(device.driver().pull(|| false)).unwrap();
                    if device.settled() {
                        break;
                    }
                    for id in &kept {
                        assert!(
                            Device::row(&store, id).is_some()
                                || !device.model().rows.contains_key(id),
                            "row {id} left the store while its page reopened"
                        );
                    }
                }
                entry = next;
            } else {
                let slot = tc.draw(gs::integers::<u32>().max_value(20));
                let row = format!("r{:06}", slot * 1_000);
                let mut model = device.model();
                if tc.draw(gs::booleans()) {
                    model.write(&row, Some(Row::new(0, "drawn")));
                } else {
                    model.write(&row, None);
                }
                drop(model);
                device.settle();
            }
            let rows = group_rows(&device, 0);
            let expected = match &entry.end {
                None => rows.iter().take(items).cloned().collect::<Vec<_>>(),
                Some(pin) => match pin
                    .pointer("/boundary/rowId")
                    .and_then(storage::Value::as_str)
                {
                    None => rows,
                    Some(row) => rows
                        .iter()
                        .filter(|id| id.as_str() <= row)
                        .cloned()
                        .collect(),
                },
            };
            if entry.end.is_some() {
                assert_eq!(
                    retained(&mut device, &entry),
                    expected,
                    "the page ends at its pin"
                );
            }
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A drawn page end: none, the end of the range, or past one of `rows`.
fn draw_pin(tc: &hegel::TestCase, rows: &[String]) -> Option<serde_json::Value> {
    match tc.draw(gs::integers::<u8>().max_value(2)) {
        0 => None,
        1 => Some(serde_json::json!({ "boundary": null })),
        _ => Some(serde_json::json!({ "boundary": {
            "rowId": tc.draw(gs::sampled_from(rows.to_vec())),
            "values": [],
        } })),
    }
}

/// Where a page of `items` rows opened at `pin` ends over `rows`: past a row while not done, or
/// done at the end of the range.
fn opened_end(rows: &[String], items: usize, pin: Option<&serde_json::Value>) -> Option<String> {
    match pin {
        None => (rows.len() > items).then(|| rows[items - 1].clone()),
        Some(pin) => pin["boundary"]["rowId"].as_str().map(str::to_owned),
    }
}

/// A device restarted with its query pinned somewhere new keeps the pages it restored when they
/// already end where the new pin puts the end, and reopens them there otherwise: once settled the
/// query holds exactly its rows through the new pin, and it opened again only if its restored
/// pages ended elsewhere.
#[test]
fn a_restored_page_is_reopened_only_when_it_ends_away_from_the_pin() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut device = Device::new("rows-restored-pin.db", seeded(1, 10));
        let rows = group_rows(&device, 0);
        let items = tc.draw(gs::integers::<usize>().min_value(1).max_value(12));
        let before = draw_pin(&tc, &rows);
        device.watch(pinned(0, items, before.clone()));
        let after = draw_pin(&tc, &rows);
        let opens = device.model().counters.opens;
        device.scope = vec![pinned(0, items, after.clone())];
        device.restart();
        let held = opened_end(&rows, items, before.as_ref());
        let ends_there = match &after {
            None => true,
            Some(pin) => held.as_deref() == pin["boundary"]["rowId"].as_str(),
        };
        let reopened = device.model().counters.opens - opens;
        assert_eq!(
            reopened,
            usize::from(!ends_there),
            "restored pages ending at {held:?} reopen for {after:?} only if they end elsewhere"
        );
        let entry = pinned(0, items, after.clone());
        let expected = match opened_end(&rows, items, after.as_ref()).filter(|_| after.is_some()) {
            Some(through) => rows.iter().filter(|id| **id <= through).cloned().collect(),
            None if after.is_some() => rows.clone(),
            None => opened_end(&rows, items, before.as_ref()).map_or(rows.clone(), |through| {
                rows.iter().filter(|id| **id <= through).cloned().collect()
            }),
        };
        assert_eq!(
            retained(&mut device, &entry),
            expected,
            "the query ends at its pin"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A queued envelope whose optimistic run point-read `row`'s `title` merge field.
fn witnessing(mutation_id: &str, row: &str) -> String {
    let mut envelope: JsonValue =
        serde_json::from_str(&replay_envelope_json(mutation_id, 1)).unwrap();
    envelope["reads"] = serde_json::json!([{
        "table": "t",
        "rowId": row,
        "merge": [{ "field": "title" }],
    }]);
    envelope.to_string()
}

/// What `sent` asked of the deployment, in order: `push` for a replicated push and `reread:<page>`
/// for each page a re-run read named.
fn asked(sent: &[ClientMessage]) -> Vec<String> {
    let mut asked = Vec::new();
    for message in sent {
        match message {
            ClientMessage::Mutation { udf_path, .. }
                if udf_path.get() != storage::WIRE_ENDPOINT_PAGE =>
            {
                asked.push("push".to_owned());
            }
            ClientMessage::ModifyQuerySet { modifications, .. } => {
                for modification in modifications {
                    let QuerySetModification::Add(query) = modification else {
                        continue;
                    };
                    let args: JsonValue = serde_json::from_str(query.args.get()).unwrap();
                    let request = args
                        .get(0)
                        .map_or(&args["request"], |first| &first["request"]);
                    if request["kind"] == "rerun" {
                        for page in request["pageIds"].as_array().into_iter().flatten() {
                            asked.push(format!("reread:{}", page.as_str().unwrap_or_default()));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    asked
}

/// Law (Rebase): a rebase verdict answers at a commit a watching replica's pages may not have
/// reached, since a watch learns of the effect that moved the field only from a later transition.
/// So the replay is sent again only after a re-read of each held page holding a row it witnessed,
/// issued after the verdict, and never on the strength of a page write prepared before it; a replay
/// whose rows no held page holds is sent again at once. Either way it is sent again exactly once.
#[test]
fn a_rebased_replay_waits_for_a_re_read_of_the_pages_holding_its_rows() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let held = tc.draw(gs::booleans());
        let name = format!("rows-rebase-reread-{}.db", tc.draw(gs::integers::<u32>()));
        let mut model = seeded(1, 3);
        model.settlements =
            VecDeque::from([rebase_push_result("edit"), applied_push_result("edit")]);
        let mut device = Device::watching(&name, model);
        device.scope.push(subscription(0, 8));
        device.write_scope();
        let page = device.page_of(0);
        let row = if held { "r000000" } else { "r999999" };
        storage::testkit::envelope_write(
            &device.driver().db(),
            "edit",
            1,
            &witnessing("edit", row),
            1,
        )
        .unwrap();
        let from = device.model().sent.len();
        device.settle();
        // `settle` stops once nothing arrives or lands, which a retry the push lane still owes
        // does not count as; one more turn lets it go out.
        device.settle();
        let asked = asked(&device.model().sent[from..]);
        let pushes = asked
            .iter()
            .enumerate()
            .filter(|(_, ask)| *ask == "push")
            .map(|(at, _)| at)
            .collect::<Vec<_>>();
        assert_eq!(pushes.len(), 2, "pushed once, then again once: {asked:?}");
        let between = &asked[pushes[0] + 1..pushes[1]];
        let reread = format!("reread:{page}");
        if held {
            assert!(
                between.contains(&reread),
                "the page holding the row is re-read before the retry: {asked:?}"
            );
        } else {
            assert!(
                between.is_empty(),
                "no page holds the row, so nothing is re-read: {asked:?}"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(8)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A query the app stopped watching in the instant its store crashed (its scope write never ran)
/// was never dropped in the reopened session: its page stays held and its rows stay, every held
/// page keeps tracking the deployment, a removal included, and the page is released once a scope
/// of the session names its query and a later one drops it (AGENTS.md, "Pages": Held, Catch-up
/// and Converge).
#[test]
fn a_query_dropped_across_a_crash_is_released_after_the_reopen() {
    let mut device = holding("rows-crash-scope.db", 2);
    let dropped = device.page_of(1);
    let kept = device.page_of(0);
    let entry = device.scope.remove(1);
    device.restart();
    let members = |device: &mut Device| {
        device
            .driver()
            .db()
            .remote()
            .member()
            .list(&RowsLane::key(&dropped))
            .unwrap()
    };
    assert!(
        device.model().pages.contains_key(&dropped),
        "the page the session never dropped stays held on the deployment"
    );
    assert_ne!(members(&mut device), [], "and its rows stay in the store");
    let row = device.model().pages[&kept].members[0].0.clone();
    device.model().write(&row, None);
    device.settle();
    assert!(
        !device.held(&kept).contains_key(&row),
        "a removal reaches the page the session holds"
    );
    let row = device.model().pages[&dropped].members[0].0.clone();
    device.model().write(&row, Some(Row::new(1, "renamed")));
    device.settle();
    assert_eq!(
        device.held(&dropped)[&row].title,
        "renamed",
        "an edit reaches the page restored at open"
    );
    device.watch(entry);
    device.drop_query(1);
    assert!(
        !device.model().pages.contains_key(&dropped),
        "a query the session names and drops is released on the deployment"
    );
    assert_eq!(members(&mut device), [], "and its rows leave the store");
}

/// Crashes the device's store: its next job panics and ends the instance, the driver goes with
/// it, and the device reopens the same path, as an app relaunched after a crash does.
fn crash(device: &mut Device) {
    let driver = device.driver.take().unwrap();
    let store = driver.db();
    storage::testkit::panic(device.path.to_str().unwrap());
    assert!(store.job(&mut |_| {}).is_err(), "the armed job panics");
    drop(driver);
    assert!(
        store.close().is_err(),
        "the ended instance answers its close"
    );
    drop(store);
    device.restart_closed();
}

/// A page a device held when its store crashed is caught up once it reopens: whether the app
/// still watches its query or stopped in the instant of the crash, a row the deployment then
/// removes leaves the device (AGENTS.md, "Pages": Catch-up and Converge).
#[test]
fn a_page_held_at_a_crash_is_caught_up_after_the_reopen() {
    for dropped in [false, true] {
        let mut device = holding(&format!("rows-crash-{dropped}.db"), 2);
        let page = device.page_of(1);
        let row = device.model().pages[&page].members[0].0.clone();
        if dropped {
            device.scope.remove(1);
        }
        crash(&mut device);
        device.model().write(&row, None);
        device.settle();
        let store = device.driver().db();
        assert!(
            Device::row(&store, &row).is_none(),
            "dropped={dropped}: the removed row leaves the reopened device"
        );
    }
}

/// A row whose id mapping the device lost (dropped, read back as never mapped, deleted without its
/// hosted id, or reset with its partition while a page held it) is a row to adopt, never a desync: whichever page next discloses it (an edit,
/// another query over it, a restart, the query dropped and held again) carries its projection,
/// and the device lands it under a mapping again and converges on the deployment (AGENTS.md,
/// "References").
#[test]
fn a_row_whose_mapping_was_lost_is_adopted_again_and_converges() {
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let loss = tc.draw(gs::integers::<u8>().max_value(3));
        let trigger = tc.draw(gs::integers::<u8>().max_value(3));
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut device = holding(&format!("rows-lost-mapping-{case}.db"), 2);
        let page = device.page_of(0);
        let row = device.model().pages[&page].members[0].0.clone();
        let store = device.driver().db();
        let local = store.id().local().read("t", &row).unwrap().unwrap();
        let mapping = match loss {
            0 => None,
            1 => Some(storage::IdMappingContent::Local),
            _ => Some(storage::IdMappingContent::Deleted { convex_id: None }),
        };
        if loss < 3 {
            storage::testkit::id_mapping_set(&store, "t", &local, mapping.as_ref()).unwrap();
        } else {
            // The partition is reset while its page holds the row: rows, mappings and pages go
            // together, and the device starts again as a new replica.
            drop(store);
            let driver = device.driver.take().unwrap();
            let store = driver.db();
            drop(driver);
            store.identity().clear().unwrap();
            store.close().unwrap();
            drop(store);
            device.restart_closed();
        }
        let mut ticks = Vec::new();
        match trigger {
            0 => {}
            1 => ticks.push(device.hold(0, B + 1)),
            2 => device.restart(),
            _ => {
                ticks.push(device.drop_query(0));
                ticks.push(device.hold(0, B));
            }
        }
        device.model().write(
            &row,
            Some(Row {
                group: 0,
                title: "after".to_owned(),
            }),
        );
        ticks.push(device.settle());
        for tick in &ticks {
            assert_eq!(
                (&tick.pull_error, &tick.refusals),
                (&None, &Vec::new()),
                "loss={loss} trigger={trigger}: every page lands"
            );
        }
        let store = device.driver().db();
        assert_eq!(
            Device::row(&store, &row).map(|held| held.title),
            Some("after".to_owned()),
            "loss={loss} trigger={trigger}: the row converges"
        );
        for page in device.pages() {
            let holds = device.model().pages[&page]
                .members
                .iter()
                .any(|(id, _)| *id == row);
            if holds {
                assert_eq!(
                    device.held(&page).get(&row).map(|held| held.title.clone()),
                    Some("after".to_owned()),
                    "loss={loss} trigger={trigger}: {page} holds the row"
                );
            }
        }
    })
    .settings(hegel::Settings::new().test_cases(32).derandomize(true))
    .run();
}

/// A page the store refuses whatever the deployment answers is read whole once more, then its
/// query is held back, its refusal reported once as typed, and asked again later, each wait
/// twice the last: never on every turn, and never held for good.
#[test]
fn a_page_the_store_refuses_on_every_read_is_asked_again_ever_less_often() {
    let mut device = holding("rows-refused-every-read.db", 2);
    let page = device.page_of(0);
    let row = device.model().pages[&page].members[0].0.clone();
    device.model().table = "unknown".to_owned();
    device.model().write(
        &row,
        Some(Row {
            group: 0,
            title: "after".to_owned(),
        }),
    );
    let tick = device.settle();
    assert!(tick.pull_error.is_some(), "the refused page is reported");
    assert_eq!(
        tick.refusals
            .iter()
            .filter(|refusal| refusal.message.is_some())
            .count(),
        1,
        "its query is refused once: {:?}",
        tick.refusals
    );
    let opens = device.model().counters.opens;
    let again = device.settle();
    assert_eq!(
        again.pull_error, None,
        "no time passed, so nothing is asked again"
    );
    assert_eq!(device.model().counters.opens, opens);
    for _ in 0..600 {
        device.model().hand.as_ref().unwrap().advance(1_000);
        device.settle();
    }
    let retried = device.model().counters.opens - opens;
    // Waits of 0.25 s doubling to 30 s: eight to reach the bound, then one every 30 s.
    assert!(
        (8..=30).contains(&retried),
        "ten minutes ask again {retried} times, each wait twice the last up to 30 s"
    );
}

/// A page the deployment refuses for a reason a retry can change (a read limit, a transient
/// error) is asked again, each wait twice the last up to a bound, until it lands: no refusal is a
/// resting state. Its refusal is reported once and ends when it lands, and the retries it takes
/// are bounded by the refusals, never one a turn.
#[test]
fn a_refused_page_is_asked_again_until_it_lands() {
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let refusals = tc.draw(gs::integers::<usize>().min_value(1).max_value(6));
        let step = tc.draw(gs::integers::<u64>().min_value(100).max_value(40_000));
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut device = Device::new(&format!("rows-refused-retry-{case}.db"), seeded(1, B));
        device.model().refusing = refusals;
        device.scope.push(subscription(0, B));
        let mut ticks = vec![device.write_scope()];
        let mut waited = 0;
        while device.model().refusing > 0 || device.pages().is_empty() {
            assert!(
                waited < 64,
                "refusals={refusals} step={step}: the page never landed"
            );
            device.model().hand.as_ref().unwrap().advance(step);
            ticks.push(device.settle());
            waited += 1;
        }
        ticks.push(device.settle());
        let page = device.page_of(0);
        let expected = device.model().pages[&page]
            .members
            .iter()
            .map(|(id, _)| id.clone())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            device.held(&page).keys().cloned().collect::<BTreeSet<_>>(),
            expected,
            "refusals={refusals} step={step}: the page lands"
        );
        let began = ticks.iter().map(|tick| refused(tick).len()).sum::<usize>();
        assert_eq!(began, 1, "refusals={refusals}: reported once");
        let counters = &device.model().counters;
        assert!(
            counters.opens + counters.reruns <= refusals + 2,
            "refusals={refusals}: {} opens and {} re-runs",
            counters.opens,
            counters.reruns
        );
    })
    .settings(hegel::Settings::new().test_cases(24).derandomize(true))
    .run();
}

/// The envelope of a device insert of one `t` row, `local`, by `mutation`.
fn insert_envelope(mutation: &str, local: &str, fingerprint: &str) -> JsonValue {
    serde_json::json!({
        "mutationId": mutation,
        "replayId": mutation,
        "logicalFingerprint": fingerprint,
        "commitSeq": 1_000,
        "clientRuntime": {
            "schemaHash": "local",
            "moduleGraphHash": "local",
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        },
        "functionName": "t:insert",
        "args": {},
        "idPaths": [],
        "mutationTime": 1,
        "randomSeed": "seed",
        "localInserts": [local],
        "localSchedules": [],
        "inserts": [{ "mutationId": mutation, "ordinal": 0, "table": "t" }],
        "reads": [],
        "schedules": [],
        "uploads": [],
        "afterImages": [],
        "merge": [],
        "revisionCheckpoints": [],
    })
}

/// The applied settlement of [`insert_envelope`]'s insert, mapped to `hosted` and holding `row`.
fn insert_settlement(mutation: &str, hosted: &str, row: &Row) -> JsonValue {
    serde_json::json!({
        "mutationId": mutation,
        "outcome": "applied",
        "result": null,
        "inserts": [{ "ordinal": 0, "table": "t", "id": hosted }],
        "schedules": [],
        "uploads": [],
        "merge": [],
        "authoritative": [{
            "op": "put",
            "table": "t",
            "rowId": hosted,
            "plainHash": row.hash(),
            "fields": { "group": row.group.to_string(), "title": row.title },
        }],
    })
}

/// A row the device's own insert settled, which no query the device holds lists, leaves the
/// device once every held page has answered after the settlement: a device keeps a row only while
/// a held query lists it or its own write to it is pending. A row a held page lists stays
/// (AGENTS.md, "Pages" and "References").
#[test]
fn a_settled_insert_no_held_query_lists_leaves_the_device() {
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let listed = tc.draw(gs::booleans());
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut device = holding(&format!("rows-settled-insert-{case}.db"), 1);
        let local = "t|00000000000000000000000000000abc";
        let hosted = "rsettled";
        let mutation = "client:settled:1";
        let store = device.driver().db();
        let envelope = insert_envelope(mutation, local, "logical:settled");
        storage::testkit::envelope_write(&store, mutation, 1_000, &envelope.to_string(), 1)
            .unwrap();
        let row = Row::new(0, "settled");
        if listed {
            device.model().rows.insert(hosted.to_owned(), row.clone());
        }
        let settlement = insert_settlement(mutation, hosted, &row);
        device.model().settlements.push_back(FunctionResult::Value(
            remote::sync::decode(settlement).unwrap(),
        ));
        let mut ticks = Vec::new();
        if listed {
            ticks.push(device.hold(0, 8));
        }
        ticks.push(device.settle());
        // A page answer after the settlement committed, which every held page then gives.
        device
            .model()
            .write("r000000", Some(Row::new(0, "answered")));
        ticks.push(device.settle());
        for tick in &ticks {
            assert_eq!(tick.pull_error, None, "listed={listed}");
        }
        let store = device.driver().db();
        assert_eq!(
            Device::row(&store, hosted).map(|held| held.title),
            listed.then(|| "settled".to_owned()),
            "listed={listed}: the settled row stays only while a held query lists it"
        );
    })
    .settings(hegel::Settings::new().test_cases(8).derandomize(true))
    .run();
}

/// A row the device's own insert settled stays until a held page answers after the deployment
/// committed it, however close the commit follows the page's last answer, and across a reopen
/// before that answer lands: the reopen takes up the pages the store holds before any turn can let
/// a settled row go (AGENTS.md, "Pages").
#[test]
fn a_settled_insert_stays_until_its_page_answers_after_it() {
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let turns = tc.draw(gs::integers::<usize>().min_value(0).max_value(4));
        let gap = tc.draw(gs::sampled_from(vec![0_u64, 1, 999, 1_000, 1_000_000]));
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut device = Device::new(&format!("rows-settled-reopen-{case}.db"), seeded(1, B));
        device.hold(0, 8);
        let local = "t|00000000000000000000000000000abd";
        let hosted = "rreopen";
        let mutation = "client:reopen:1";
        let store = device.driver().db();
        let envelope = insert_envelope(mutation, local, "logical:reopen");
        storage::testkit::envelope_write(&store, mutation, 1_000, &envelope.to_string(), 1)
            .unwrap();
        drop(store);
        let row = Row::new(0, "reopened");
        let settlement = insert_settlement(mutation, hosted, &row);
        {
            let mut model = device.model();
            let now = u64::from(model.clock.unwrap());
            model.clock = Some(remote::sync::Timestamp::decode(now + gap).unwrap());
            model.offline = true;
            model.write(hosted, Some(row));
            model.settlements.push_back(FunctionResult::Value(
                remote::sync::decode(settlement).unwrap(),
            ));
        }
        device.settle();
        let store = device.driver().db();
        assert_eq!(
            Device::row(&store, hosted).map(|held| held.title),
            Some("reopened".to_owned()),
            "turns={turns} gap={gap}: the settlement lands the row"
        );
        drop(store);
        for turn in 0..turns {
            task::block_on(device.driver().pull(|| false)).unwrap();
            let store = device.driver().db();
            assert_eq!(
                Device::row(&store, hosted).map(|held| held.title),
                Some("reopened".to_owned()),
                "turns={turns} gap={gap}, turn {turn} before the reopen: the row stays"
            );
        }
        device.close();
        device.model().online();
        device.reopen();
        for turn in 0.. {
            assert!(turn < 2_000, "turns={turns} gap={gap}: the device settles");
            task::block_on(device.driver().pull(|| false)).unwrap();
            let store = device.driver().db();
            assert_eq!(
                Device::row(&store, hosted).map(|held| held.title),
                Some("reopened".to_owned()),
                "turns={turns} gap={gap}, turn {turn}: the row stays while its held page lists it"
            );
            if device.settled() {
                break;
            }
        }
    })
    .settings(hegel::Settings::new().test_cases(16).derandomize(true))
    .run();
}

/// Law: only an unsubscribe drops a query. A reopened device whose app writes its scope a piece at
/// a time, in any order, online or offline, keeps every row of every page it restored at open
/// while it serves and mutates, until a scope of this session names the page's query and a later
/// one drops it; a query subscribed and then dropped in the session releases its rows as before
/// (AGENTS.md, "Pages").
#[test]
fn a_restored_page_leaves_only_once_its_query_is_dropped_in_the_session() {
    const GROUPS: u8 = 3;
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let offline = tc.draw(gs::booleans());
        let draw_scope = |tc: &hegel::TestCase| {
            (0..GROUPS)
                .filter(|_| tc.draw(gs::booleans()))
                .collect::<BTreeSet<u8>>()
        };
        let mut device = holding(&format!("rows-restored-scope-{case}.db"), GROUPS);
        device.close();
        device.model().offline = offline;
        let first = draw_scope(&tc);
        device.scope = first.iter().map(|group| subscription(*group, B)).collect();
        device.reopen();
        let mut named = first;
        let mut dropped = BTreeSet::new();
        let steps = tc.draw(gs::integers::<usize>().min_value(0).max_value(6));
        for step in 0..=steps {
            if step > 0 {
                if tc.draw(gs::booleans()) {
                    let scope = draw_scope(&tc);
                    dropped.extend(named.difference(&scope).copied());
                    named.extend(scope.iter().copied());
                    let subscriptions = scope
                        .iter()
                        .map(|group| subscription(*group, B))
                        .collect::<Vec<_>>();
                    device.scope = subscriptions;
                    device.scope_write();
                } else {
                    task::block_on(device.driver().pull(|| false)).unwrap();
                }
            }
            let store = device.driver().db();
            for group in (0..GROUPS).filter(|group| !dropped.contains(group)) {
                let row = format!("r{:06}", usize::from(group));
                assert!(
                    Device::row(&store, &row).is_some(),
                    "offline={offline} step {step}: group {group}'s row stays until its query \
                     is dropped"
                );
            }
        }
        let last = draw_scope(&tc);
        dropped.extend(named.difference(&last).copied());
        named.extend(last.iter().copied());
        device.scope = last.iter().map(|group| subscription(*group, B)).collect();
        device.write_scope();
        let store = device.driver().db();
        for group in 0..GROUPS {
            let row = format!("r{:06}", usize::from(group));
            let held = last.contains(&group) || !named.contains(&group);
            assert_eq!(
                Device::row(&store, &row).is_some(),
                held,
                "offline={offline}: group {group}'s row stays only while its query is held or \
                 was never named this session"
            );
        }
    })
    .settings(hegel::Settings::new().test_cases(48).derandomize(true))
    .run();
}

/// The query group a test entry's arguments name.
fn group_of(args: &storage::Value) -> Option<u64> {
    match args.get("group")? {
        storage::Value::Float64(group) => {
            remote::codec::Number::decode(*group).and_then(|group| u64::try_from(group).ok())
        }
        _ => None,
    }
}
