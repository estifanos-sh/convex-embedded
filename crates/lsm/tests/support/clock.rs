//! Simulated time for a store's job queue: the clock advances by each job's counted occupancy,
//! never by a wall clock, so a wait is the work queued ahead of it.

use std::collections::VecDeque;

/// One job the host queued: an author's commit, by its index, or a maintenance step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Job {
    Author(usize),
    Step,
}

/// A FIFO job queue over simulated time: authors arrive at their drawn times, each job runs
/// alone, and the clock moves by the units it occupied.
pub(crate) struct StepClock {
    pub(crate) now: u64,
    arrivals: Vec<u64>,
    next: usize,
    queue: VecDeque<Job>,
    /// Maintenance units run so far: every step's, and what a commit spent past its own pacing.
    maintenance: u64,
    /// Steps run so far.
    steps: u64,
    /// The maintenance units and steps run as each author arrived.
    admitted: Vec<(u64, u64)>,
    /// Each author's wait, from arrival to start, in work units.
    pub(crate) waits: Vec<u64>,
    /// The maintenance units each author waited behind.
    pub(crate) behind: Vec<u64>,
    /// The steps each author waited behind.
    pub(crate) stepped: Vec<u64>,
}

impl StepClock {
    /// A queue whose authors arrive at `arrivals`, ascending.
    pub(crate) fn new(arrivals: Vec<u64>) -> Self {
        Self {
            now: 0,
            arrivals,
            next: 0,
            queue: VecDeque::new(),
            maintenance: 0,
            steps: 0,
            admitted: Vec::new(),
            waits: Vec::new(),
            behind: Vec::new(),
            stepped: Vec::new(),
        }
    }

    /// Queues every author that has arrived by now, in arrival order, each seeing the
    /// maintenance units and steps `seen`.
    fn admit(&mut self, seen: (u64, u64)) {
        while self
            .arrivals
            .get(self.next)
            .is_some_and(|at| *at <= self.now)
        {
            self.queue.push_back(Job::Author(self.next));
            self.admitted.push(seen);
            self.next += 1;
        }
    }

    /// The next job to run, idling the clock to the next arrival when nothing is queued; `None`
    /// once every author ran and nothing is queued.
    pub(crate) fn pop(&mut self) -> Option<Job> {
        if self.queue.is_empty() {
            let at = *self.arrivals.get(self.next)?;
            self.now = self.now.max(at);
            self.admit((self.maintenance, self.steps));
        }
        let job = self.queue.pop_front()?;
        if let Job::Author(index) = job {
            self.waits.push(self.now - self.arrivals[index]);
            let (units, steps) = self.admitted[index];
            self.behind.push(self.maintenance - units);
            self.stepped.push(self.steps - steps);
        }
        Some(job)
    }

    /// `job` just ran, occupying `units`, `maintenance` of them maintenance; authors arriving
    /// meanwhile waited behind all of it, and queue ahead of whatever the host queues next.
    pub(crate) fn ran(&mut self, job: Job, units: u64, maintenance: u64) {
        let seen = (self.maintenance, self.steps);
        self.now += units;
        self.maintenance += maintenance;
        self.steps += u64::from(job == Job::Step);
        self.admit(seen);
    }

    /// Queues a job at the tail.
    pub(crate) fn push(&mut self, job: Job) {
        self.queue.push_back(job);
    }

    pub(crate) fn queued(&self, job: Job) -> bool {
        self.queue.contains(&job)
    }
}

/// Nearest-rank percentiles of counted samples.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Distribution {
    pub(crate) p50: u64,
    pub(crate) p95: u64,
    pub(crate) p99: u64,
    pub(crate) max: u64,
    pub(crate) count: usize,
}

impl Distribution {
    pub(crate) fn new(samples: &[u64]) -> Self {
        let mut sorted = samples.to_vec();
        sorted.sort_unstable();
        let rank = |per: usize| -> u64 {
            if sorted.is_empty() {
                return 0;
            }
            let at = (sorted.len() * per).div_ceil(100).max(1) - 1;
            sorted[at]
        };
        Self {
            p50: rank(50),
            p95: rank(95),
            p99: rank(99),
            max: sorted.last().copied().unwrap_or_default(),
            count: sorted.len(),
        }
    }
}
