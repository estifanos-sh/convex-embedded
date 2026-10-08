//! schedule — migrated from the former inline `src/tests.rs`, reaching private internals only
//! through `storage::testkit`. Run with `--features testkit`.

use crate::support;
use storage::*;
use support::*;

#[test]
fn a_scheduled_row_folded_into_a_commit_batch_is_visible_after_commit() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("embedded_schedule_batch_commit.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let batch = WriteBatch {
        schedules: vec![ScheduledJob {
            job_id: "job:batch".into(),
            kind: ScheduledFunctionKind::Mutation,
            name: "tasks:run".into(),
            args: "{}".into(),
            due_time: 100,
            state: ScheduledState::Pending,
            created_time: 80,
            updated_time: 80,
        }],
        ..WriteBatch::default()
    };
    store
        .doc()
        .commit(batch, &CommitOptions::default())
        .unwrap();

    let jobs = store.schedule().page(None, usize::MAX).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].job_id, "job:batch");
}

#[test]
fn schedule_cancel_returns_canceled_row() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("embedded_schedule_cancel.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    store
        .schedule()
        .write(&ScheduledJob {
            job_id: "job:1".into(),
            kind: ScheduledFunctionKind::Mutation,
            name: "tasks:run".into(),
            args: "{}".into(),
            due_time: 100,
            state: ScheduledState::Pending,
            created_time: 80,
            updated_time: 80,
        })
        .unwrap();

    let canceled = store.schedule().cancel("job:1", 110).unwrap().unwrap();
    assert_eq!(canceled.state, ScheduledState::Canceled);
    assert_eq!(canceled.updated_time, 110);
    assert_eq!(
        store.schedule().page(None, usize::MAX).unwrap()[0].state,
        ScheduledState::Canceled
    );
}

#[test]
fn a_scheduled_state_decodes_only_its_names() {
    assert_eq!(
        ScheduledState::decode("running"),
        Some(ScheduledState::Running { owner: None })
    );
    assert_eq!(ScheduledState::decode("unknown"), None);
}

#[test]
fn the_next_due_instant_ignores_terminal_jobs() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("embedded_schedule_wake_read.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let job = |job_id: &str, due_time: i64, state: ScheduledState| ScheduledJob {
        job_id: job_id.into(),
        kind: ScheduledFunctionKind::Mutation,
        name: "tasks:run".into(),
        args: "{}".into(),
        due_time,
        state,
        created_time: 80,
        updated_time: 80,
    };

    assert_eq!(store.schedule().wake().unwrap(), None);

    // A finished job never makes the pump wake, however early it was due.
    store
        .schedule()
        .write(&job("job:done", 100, ScheduledState::Complete))
        .unwrap();
    store
        .schedule()
        .write(&job("job:failed", 101, ScheduledState::Failed))
        .unwrap();
    store
        .schedule()
        .write(&job("job:canceled", 102, ScheduledState::Canceled))
        .unwrap();
    assert_eq!(store.schedule().wake().unwrap(), None);

    store
        .schedule()
        .write(&job("job:later", 900, ScheduledState::Pending))
        .unwrap();
    store
        .schedule()
        .write(&job("job:soon", 500, ScheduledState::Pending))
        .unwrap();
    assert_eq!(store.schedule().wake().unwrap(), Some(500));

    // A running job no live instance leased is actionable from its due time; one this instance
    // leased wakes nothing.
    store
        .schedule()
        .write(&job(
            "job:running",
            10,
            ScheduledState::Running { owner: None },
        ))
        .unwrap();
    assert_eq!(store.schedule().wake().unwrap(), Some(10));
    let leased = store.schedule().lease().write(20).unwrap().unwrap();
    assert_eq!(leased.job_id, "job:running");
    assert_eq!(store.schedule().wake().unwrap(), Some(500));

    // Finishing the pending jobs leaves only the one this instance runs, which wakes nothing.
    for job_id in ["job:soon", "job:later"] {
        store.schedule().complete(job_id, 600).unwrap();
    }
    assert_eq!(store.schedule().wake().unwrap(), None);
    store.schedule().complete("job:running", 600).unwrap();
    assert_eq!(store.schedule().wake().unwrap(), None);
}

#[test]
fn the_next_due_instant_matches_the_row_scan_it_replaces() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("embedded_schedule_wake_read_parity.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let states = [
        ScheduledState::Complete,
        ScheduledState::Failed,
        ScheduledState::Canceled,
        ScheduledState::Pending,
        ScheduledState::Running { owner: None },
    ];
    for (i, state) in states.into_iter().enumerate() {
        store
            .schedule()
            .write(&ScheduledJob {
                job_id: format!("job:{i}"),
                kind: ScheduledFunctionKind::Mutation,
                name: "tasks:run".into(),
                args: "{}".into(),
                due_time: 400 + i64::try_from(i).unwrap(),
                state,
                created_time: 80,
                updated_time: 80,
            })
            .unwrap();
    }

    // The scan the pump used to run, kept here as the reference definition of the answer.
    let scanned = store
        .schedule()
        .page(None, usize::MAX)
        .unwrap()
        .into_iter()
        .filter_map(|job| match job.state {
            ScheduledState::Pending | ScheduledState::Running { .. } => Some(job.due_time),
            _ => None,
        })
        .min();
    assert_eq!(scanned, Some(403));
    assert_eq!(store.schedule().wake().unwrap(), scanned);
}

static CASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Law: a store instance leases a scheduled job at most once, however much time passes between
/// its leases, and a job an instance leased and never settled is leased again by the next
/// instance, once: time decides no lease.
#[test]
fn an_instance_leases_each_job_once_whatever_time_passes() {
    use hegel::generators as gs;
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let jobs = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
        // Each step leases at that many milliseconds past the jobs' due time, or, when negative,
        // closes the store and opens it again, so a new instance holds it.
        let steps = tc.draw(
            gs::vecs(
                gs::integers::<i64>()
                    .min_value(-1)
                    .max_value(7 * 24 * 3_600_000),
            )
            .max_size(16),
        );
        let case = CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = storage::testkit::Scratch::path(&format!("schedule_lease_law_{case}.db"));
        let open = || {
            let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
            store.setup(&schema()).unwrap();
            store
        };
        let mut store = open();
        for job in 0..jobs {
            store
                .schedule()
                .write(&ScheduledJob {
                    job_id: format!("job:{job}"),
                    kind: ScheduledFunctionKind::Mutation,
                    name: "tasks:run".into(),
                    args: "{}".into(),
                    due_time: 100,
                    state: ScheduledState::Pending,
                    created_time: 80,
                    updated_time: 80,
                })
                .unwrap();
        }
        let mut leased = std::collections::BTreeSet::new();
        for step in steps {
            if step >= 0 {
                match store.schedule().lease().write(100 + step).unwrap() {
                    Some(job) => assert!(
                        leased.insert(job.job_id.clone()),
                        "{} leased twice by one instance",
                        job.job_id
                    ),
                    None => assert_eq!(leased.len(), jobs, "a due job was not leased"),
                }
            } else {
                drop(store);
                store = open();
                leased.clear();
            }
        }
    })
    .settings(support::settings(40))
    .run();
}

/// Law: a scheduled job's mutation commits its effects exactly once, wherever the process dies
/// while running it. The job's completion is written in its mutation's own commit, so a kill
/// before that commit leaves the job unrun, and the next instance runs it, and a kill after it
/// leaves the job complete, never to run again.
#[test]
fn a_job_commits_its_effects_once_wherever_the_process_dies() {
    use hegel::generators as gs;
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let jobs = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
        // Each run dies (0) before it leases, (1) after its lease, (2) after its commit, or (3)
        // not at all; once the drawn kills are spent, nothing dies.
        let mut kills = tc
            .draw(gs::vecs(gs::integers::<u8>().max_value(3)).max_size(12))
            .into_iter();
        let case = CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = storage::testkit::Scratch::path(&format!("schedule_kill_law_{case}.db"));
        let open = || {
            let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
            store.setup(&schema()).unwrap();
            store
        };
        let mut store = open();
        for job in 0..jobs {
            store
                .schedule()
                .write(&ScheduledJob {
                    job_id: format!("job:{job}"),
                    kind: ScheduledFunctionKind::Mutation,
                    name: "tasks:run".into(),
                    args: "{}".into(),
                    due_time: 100,
                    state: ScheduledState::Pending,
                    created_time: 80,
                    updated_time: 80,
                })
                .unwrap();
        }
        let mut runs: Vec<(String, String)> = Vec::new();
        loop {
            let kill = kills.next().unwrap_or(3);
            if kill == 0 {
                drop(store);
                store = open();
                continue;
            }
            let Some(job) = store.schedule().lease().write(200).unwrap() else {
                break;
            };
            if kill == 1 {
                drop(store);
                store = open();
                continue;
            }
            let effect = format!("effect-{}", runs.len());
            runs.push((job.job_id.clone(), effect.clone()));
            store
                .doc()
                .commit(
                    WriteBatch {
                        doc_writes: vec![DocWrite {
                            table: "t".into(),
                            id: effect,
                            data: storage::testkit::data(&format!(r#"{{"job":"{}"}}"#, job.job_id)),
                            cols: vec![],
                            creation_time: 1.0,
                        }],
                        completes: Some(JobCompletion {
                            job_id: job.job_id,
                            now_ms: 300,
                        }),
                        ..WriteBatch::default()
                    },
                    &CommitOptions::default(),
                )
                .unwrap();
            if kill == 2 {
                drop(store);
                store = open();
            }
        }
        for job in 0..jobs {
            let job_id = format!("job:{job}");
            let effects = runs
                .iter()
                .filter(|(of, effect)| *of == job_id && read_doc(&store, "t", effect).is_some())
                .count();
            assert_eq!(effects, 1, "{job_id} committed its effects {effects} times");
        }
        assert!(store
            .schedule()
            .page(None, usize::MAX)
            .unwrap()
            .iter()
            .all(|job| job.state == ScheduledState::Complete));
    })
    .settings(support::settings(40))
    .run();
}

/// A batch read from the binding's JSON keeps the job it completes beside its rows.
#[test]
fn a_batch_read_from_json_keeps_the_job_it_completes() {
    let batch: WriteBatch = serde_json::from_str(
        r#"{"docWrites":[{"table":"t","id":"row","data":"{}","cols":[],"creationTime":1}],
            "deletes":[],"completes":{"jobId":"job:1","nowMs":9}}"#,
    )
    .unwrap();
    assert_eq!(
        batch.completes,
        Some(JobCompletion {
            job_id: "job:1".into(),
            now_ms: 9,
        })
    );
    assert_eq!(batch.doc_writes.len(), 1);
}
