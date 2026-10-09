//! The local scheduler takes one job per lease: taking the next due job, completing it, and
//! reading when to wake spend the same engine work whatever the jobs due.

use storage::{EmbeddedStore, ScheduledFunctionKind, ScheduledJob, ScheduledState};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;

fn job(at: usize, due_time: i64) -> ScheduledJob {
    ScheduledJob {
        job_id: format!("job-{at:06}"),
        kind: ScheduledFunctionKind::Mutation,
        name: "tasks:run".to_owned(),
        args: storage::json::parse("{}").unwrap(),
        due_time,
        state: ScheduledState::Pending,
        created_time: 1,
        updated_time: 1,
    }
}

fn due(shape: &Shape) -> Work {
    let size = shape.count("jobs");
    let path = storage::testkit::Scratch::path("schedule_due.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&storage::testkit::schema()).expect("setup");
    for at in 0..size {
        let due_time = i64::try_from(at + 1).expect("due time");
        store.schedule().write(&job(at, due_time)).expect("job");
    }
    let expired = ScheduledJob {
        state: ScheduledState::Running { owner: None },
        ..job(size, 3)
    };
    store.schedule().write(&expired).expect("an orphaned job");
    let now = i64::try_from(size + 10).expect("now");
    let mut lease = 0;
    for expected in ["job-000000", "job-000001", "job-000002"] {
        let before = store.work();
        let leased = store
            .schedule()
            .lease()
            .write(now, false)
            .expect("lease")
            .expect("a due job");
        lease += store.work() - before;
        assert_eq!(leased.job_id, expected);
    }
    let before = store.work();
    let leased = store
        .schedule()
        .lease()
        .write(now, false)
        .expect("lease")
        .expect("the orphaned job");
    lease += store.work() - before;
    assert_eq!(leased.job_id, format!("job-{size:06}"));
    let before = store.work();
    store
        .schedule()
        .complete("job-000000", now)
        .expect("complete")
        .expect("a running job");
    let complete = store.work() - before;
    let before = store.work();
    assert_eq!(store.schedule().wake(false).expect("wake"), Some(4));
    Work::new()
        .with("lease", lease)
        .with("complete", complete)
        .with("wake", store.work() - before)
}

#[test]
fn leasing_the_next_due_job_costs_the_same_whatever_is_due_as_it_scales() {
    Scaling::new(&[Dimension::constant("jobs", 4, 200)])
        .slack("lease", 32)
        .slack("complete", 8)
        .slack("wake", 8)
        .run(support::settings(6), due);
}
