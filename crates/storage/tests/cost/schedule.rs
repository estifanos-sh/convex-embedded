//! The local scheduler takes one job per lease: taking the next due job, completing it, and
//! reading when to wake spend the same engine work beside 10x the jobs due.

use storage::{EmbeddedStore, ScheduledFunctionKind, ScheduledJob, ScheduledState};

struct Work {
    lease: Vec<u64>,
    complete: u64,
    wake: u64,
}

fn job(at: usize, due_time: i64) -> ScheduledJob {
    ScheduledJob {
        job_id: format!("job-{at:06}"),
        kind: ScheduledFunctionKind::Mutation,
        name: "tasks:run".to_owned(),
        args: "{}".to_owned(),
        due_time,
        state: ScheduledState::Pending,
        created_time: 1,
        updated_time: 1,
    }
}

fn due(size: usize) -> Work {
    let path = storage::testkit::Scratch::path(&format!("schedule_due_{size}.db"));
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&storage::testkit::schema()).expect("setup");
    for at in 0..size {
        let due_time = i64::try_from(at + 1).expect("due time");
        store.schedule().write(&job(at, due_time)).expect("job");
    }
    let expired = ScheduledJob {
        state: ScheduledState::Running { lease_until: 5 },
        ..job(size, 3)
    };
    store.schedule().write(&expired).expect("expired lease");
    let now = i64::try_from(size + 10).expect("now");
    let mut lease = Vec::new();
    for expected in ["job-000000", "job-000001", "job-000002"] {
        let before = store.work();
        let leased = store
            .schedule()
            .lease()
            .write(now)
            .expect("lease")
            .expect("a due job");
        lease.push(store.work() - before);
        assert_eq!(leased.job_id, expected);
    }
    let before = store.work();
    let leased = store
        .schedule()
        .lease()
        .write(now)
        .expect("lease")
        .expect("the expired job");
    lease.push(store.work() - before);
    assert_eq!(leased.job_id, format!("job-{size:06}"));
    let before = store.work();
    store
        .schedule()
        .complete("job-000000", now)
        .expect("complete")
        .expect("a running job");
    let complete = store.work() - before;
    let before = store.work();
    assert_eq!(store.schedule().wake().expect("wake"), Some(4));
    Work {
        lease,
        complete,
        wake: store.work() - before,
    }
}

#[test]
fn leasing_the_next_due_job_costs_the_same_at_1x_and_10x() {
    let small = due(200);
    let large = due(2_000);
    println!(
        "schedule: lease 1x={:?} 10x={:?}; complete 1x={} 10x={}; wake 1x={} 10x={}",
        small.lease, large.lease, small.complete, large.complete, small.wake, large.wake
    );
    for (small, large) in small.lease.iter().zip(&large.lease) {
        assert!(
            *large <= small + 8,
            "a lease grows with the jobs due: 1x={small} 10x={large}"
        );
    }
    assert!(large.complete <= small.complete + 8);
    assert!(large.wake <= small.wake + 8);
}
