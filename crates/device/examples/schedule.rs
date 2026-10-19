//! `schedule` (sans-IO lane P4b): the core's scheduler counted at `n` and `10n` queued jobs, and
//! a host loop stands in for the real one: it queues
//! `n` due jobs, and exchanges until none is left, ending each job the core hands out. Counted: the
//! jobs one exchange runs and the store's engine operations it takes, which are flat when the
//! queue is ten times longer.
#![allow(
    clippy::expect_used,
    clippy::print_stdout,
    clippy::disallowed_methods,
    reason = "a bench program: a failed assumption stops the run, and it reports on stdout"
)]

use binding::{
    CoreAnswer, CoreEffect, CoreInput, FunctionKind, JobOutcome, Read, Reply, ScheduleEdit,
    ScheduledJob, ScheduledState, Value, Writer,
};
use device::{Core, Time};

struct Host {
    core: Core,
    wall: f64,
    calls: u32,
}

struct Turn {
    jobs: Vec<String>,
    answers: Vec<(u32, CoreAnswer)>,
}

impl Host {
    fn open(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("device-schedule-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&path).ok();
        let now = Time::decode(1.0, 1_000_000.0).expect("a reading");
        let core = Core::open(
            path.to_str().expect("a path"),
            "selector",
            "identity",
            [7; 32],
            now,
        )
        .expect("a store");
        Self {
            core,
            wall: 1_000_000.0,
            calls: 0,
        }
    }

    fn call(&mut self) -> u32 {
        self.calls += 1;
        self.calls
    }

    fn turn(&mut self, inputs: Vec<CoreInput>) -> Turn {
        let now = Time::decode(self.wall, self.wall).expect("a reading");
        let reply = self.core.run(now, inputs);
        let mut turn = Turn {
            jobs: Vec::new(),
            answers: Vec::new(),
        };
        Reply::decode(&reply, &mut |input| {
            input.bool()?;
            if input.bool()? {
                input.f64()?;
            }
            while !input.rest().is_empty() {
                match CoreEffect::decode(input)? {
                    CoreEffect::Job { job, .. } => turn.jobs.push(job.job_id),
                    CoreEffect::Settle { call, answer } => turn.answers.push((call, answer)),
                    _ => {}
                }
            }
            Ok(())
        })
        .expect("a reply");
        turn
    }

    fn operations(&mut self) -> i64 {
        let mut request = Writer::with_capacity(8);
        request.u64(21);
        request.count(1);
        Read::Counts.encode(&mut request);
        let now = Time::decode(self.wall, self.wall).expect("a reading");
        let reply = self.core.call(now, &request.finish()).join();
        Reply::decode(&reply, &mut |input| {
            input.count()?;
            input.u64()?;
            for _ in 0..3 {
                input.i64()?;
            }
            let operations = input.i64()?;
            for _ in 0..3 {
                input.i64()?;
            }
            Ok(operations)
        })
        .expect("counts")
    }

    fn job(&mut self, at: usize) -> CoreInput {
        CoreInput::Schedule {
            call: self.call(),
            edit: ScheduleEdit::Write {
                job: ScheduledJob {
                    job_id: format!("job{at:08}"),
                    kind: FunctionKind::Mutation,
                    name: "m".to_owned(),
                    args: Value::Null,
                    due_time: 1_000,
                    state: ScheduledState::Pending,
                    created_time: 1_000,
                    updated_time: 1_000,
                    error: None,
                },
            },
        }
    }
}

fn drain(n: usize) -> (usize, f64) {
    let mut host = Host::open(&format!("drain{n}"));
    let writes = (0..n).map(|at| host.job(at)).collect();
    host.turn(writes);
    let mut leased = host.turn(vec![CoreInput::Jobs { local: false }]).jobs;
    let mut exchanges = 0;
    let mut jobs = 0;
    let mut operations = 0;
    while let Some(job) = leased.pop() {
        let before = host.operations();
        let turn = host.turn(vec![CoreInput::Finished {
            job,
            outcome: JobOutcome::Completed,
        }]);
        operations += host.operations() - before;
        exchanges += 1;
        jobs += turn.jobs.len();
        leased = turn.jobs;
    }
    assert_eq!(jobs + 1, n, "every queued job ran once");
    #[expect(clippy::cast_precision_loss, reason = "counts far below 2^53")]
    (jobs + 1, operations as f64 / f64::from(exchanges))
}

fn main() {
    for n in [200, 2_000] {
        let (jobs, operations) = drain(n);
        println!("gate schedule n={n} jobs={jobs} operations_per_exchange={operations:.1}");
    }
}
