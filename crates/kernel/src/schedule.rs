//! docs/spec/runtime/kernel.yaml, Leased

use std::collections::BTreeSet;

use binding::{CoreInput, Stand};
use storage::{EmbeddedStore, Owed, ScheduledJob, StorageError};
use value::{Time, Wall};

use crate::broken::{Broken, Took};
use crate::calls::Calls;
use crate::quoted::Recorded;

/// docs/spec/runtime/kernel.yaml, Leased
#[derive(Clone, Copy)]
enum Next {
    /// docs/spec/runtime/kernel.yaml, Leased
    Stale,
    Read(Option<i64>),
}

/// docs/spec/runtime/kernel.yaml, Leased
struct Leased {
    job: ScheduledJob,
    partition: String,
}

/// docs/spec/runtime/kernel.yaml, Leased
struct Ended {
    leased: Leased,
    outcome: Outcome,
    at: i64,
}

/// docs/spec/runtime/kernel.yaml, Leased
enum Lease {
    Free(Owed<()>),
    Run(Owed<Leased>),
    /// docs/spec/runtime/kernel.yaml, Leased; docs/spec/storage/end.md, Failed
    Owed(Owed<Leased>),
    Ended(Owed<Ended>),
}

impl Lease {
    const fn free() -> Self {
        Self::Free(Owed::Fresh(()))
    }
}

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/runtime/kernel.yaml, Leased
#[cfg(feature = "counters")]
pub static OWED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/runtime/kernel.yaml, Leased
pub(crate) enum Outcome {
    Committed,
    Completed,
    Failed(Recorded),
}

pub(crate) struct Schedule {
    /// docs/spec/runtime/kernel.yaml, Leased
    local: Option<bool>,
    next: Owed<Next>,
    expiry: Owed<Next>,
    leased: Lease,
    /// docs/spec/runtime/kernel.yaml, Leased
    seen: Option<String>,
    /// docs/spec/runtime/kernel.yaml, Leased
    written: BTreeSet<String>,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            local: None,
            next: Owed::Fresh(Next::Stale),
            expiry: Owed::Fresh(Next::Stale),
            leased: Lease::free(),
            seen: None,
            written: BTreeSet::new(),
        }
    }
}

impl Schedule {
    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn take(&mut self, input: &CoreInput) {
        if let CoreInput::Jobs { local } = input {
            self.local = Some(*local);
            self.stale();
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Reach
    pub(crate) fn replicates(&self) -> bool {
        self.local == Some(true)
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn stale(&mut self) {
        self.next = Owed::Fresh(Next::Stale);
        self.expiry = Owed::Fresh(Next::Stale);
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn take_written(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.written)
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn cleared(&mut self) {
        self.stale();
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    fn sync(&mut self, calls: &Calls) {
        if self.seen.as_deref() != Some(calls.partition()) {
            self.seen = Some(calls.partition().to_owned());
            self.stale();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn expire(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        calls: &Calls,
        broken: &mut Broken,
    ) {
        self.sync(calls);
        let Next::Read(Some(at)) = self.expiring(store, broken) else {
            return;
        };
        if at > now.now_ms() {
            return;
        }
        let owed = std::mem::replace(&mut self.expiry, Owed::Fresh(Next::Stale));
        match broken.step(store, owed, &mut (), |_, (), step| {
            step.schedule().expire(now.now_ms())
        }) {
            Took::Landed(_, gone) => self.written.extend(gone),
            Took::Owed(owed) | Took::Refused { owed, .. } => self.expiry = owed,
            Took::Answer(_) | Took::Broke => {}
        }
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn serve(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        calls: &Calls,
        broken: &mut Broken,
    ) -> Option<(&ScheduledJob, &str)> {
        self.sync(calls);
        self.conclude(store, calls, broken);
        if matches!(self.leased, Lease::Owed(_)) {
            return self.again(calls);
        }
        let (Some(local), Lease::Free(_)) = (self.local, &self.leased) else {
            return None;
        };
        let Next::Read(Some(due)) = self.due(store, local, broken) else {
            return None;
        };
        if due > now.now_ms() {
            return None;
        }
        self.stale();
        let Lease::Free(owed) = std::mem::replace(&mut self.leased, Lease::free()) else {
            return None;
        };
        match broken.step(store, owed, &mut (), |(), (), step| {
            step.schedule().lease().write(now.now_ms(), local)
        }) {
            Took::Landed((), (leased, failed)) => {
                self.written.extend(failed);
                self.written
                    .extend(leased.iter().map(|job| job.job_id.clone()));
                self.leased = Lease::Run(Owed::Fresh(Leased {
                    job: leased?,
                    partition: calls.partition().to_owned(),
                }));
                self.run()
            }
            Took::Owed(owed) | Took::Refused { owed, .. } => {
                self.leased = Lease::Free(owed);
                None
            }
            Took::Answer(_) | Took::Broke => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Leased; docs/spec/storage/end.md, Failed
    fn again(&mut self, calls: &Calls) -> Option<(&ScheduledJob, &str)> {
        match std::mem::replace(&mut self.leased, Lease::free()) {
            Lease::Owed(owed)
                if calls.serves(&Stand::Partition {
                    key: owed.input().partition.clone(),
                }) =>
            {
                self.leased = Lease::Run(owed);
            }
            Lease::Owed(_) => self.stale(),
            held => self.leased = held,
        }
        self.run()
    }

    fn run(&self) -> Option<(&ScheduledJob, &str)> {
        match &self.leased {
            Lease::Run(owed) => Some((&owed.input().job, &owed.input().partition)),
            Lease::Free(_) | Lease::Owed(_) | Lease::Ended(_) => None,
        }
    }

    pub(crate) fn running(&self) -> Option<storage::ScheduledFunctionKind> {
        self.run().map(|(job, _)| job.kind)
    }

    /// docs/spec/runtime/kernel.yaml, Leased; docs/spec/storage/close.md, Ended
    pub(crate) fn refused(&mut self) {
        self.leased = match std::mem::replace(&mut self.leased, Lease::free()) {
            Lease::Run(owed) => Lease::Owed(owed),
            held => held,
        };
    }

    /// docs/spec/runtime/kernel.yaml, Leased; docs/spec/storage/end.md, Failed
    pub(crate) fn unread(&mut self, error: StorageError, broken: &mut Broken) {
        self.leased = match std::mem::replace(&mut self.leased, Lease::free()) {
            Lease::Run(owed) => {
                #[cfg(feature = "counters")]
                OWED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                broken
                    .owe(owed, error)
                    .map_or_else(Lease::free, Lease::Owed)
            }
            held => held,
        };
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn finished(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        calls: &Calls,
        outcome: Outcome,
        broken: &mut Broken,
    ) {
        self.leased = match std::mem::replace(&mut self.leased, Lease::free()) {
            Lease::Run(owed) => Lease::Ended(Owed::Fresh(Ended {
                leased: owed.into_input(),
                outcome,
                at: now.now_ms(),
            })),
            held => held,
        };
        self.conclude(store, calls, broken);
    }

    /// docs/spec/runtime/kernel.yaml, Leased; docs/spec/storage/end.md, Failed;
    /// docs/spec/sync/auth/partitions.yaml, Fenced
    fn conclude(&mut self, store: &EmbeddedStore, calls: &Calls, broken: &mut Broken) {
        let owed = match std::mem::replace(&mut self.leased, Lease::free()) {
            Lease::Ended(owed) => owed,
            held => {
                self.leased = held;
                return;
            }
        };
        if calls.serves(&Stand::Partition {
            key: owed.input().leased.partition.clone(),
        }) {
            match broken.step(store, owed, &mut (), |ended, (), step| {
                settle(step, ended.at, &ended.leased.job.job_id, &ended.outcome)
            }) {
                Took::Landed(ended, ()) => {
                    if !matches!(ended.outcome, Outcome::Committed) {
                        self.written.insert(ended.leased.job.job_id);
                    }
                }
                Took::Owed(owed) | Took::Refused { owed, .. } => {
                    self.leased = Lease::Ended(owed);
                    return;
                }
                Took::Answer(_) | Took::Broke => return,
            }
        }
        self.stale();
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn wake(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        broken: &mut Broken,
    ) -> Option<Wall> {
        let due = match (self.local, &self.leased) {
            (Some(local), Lease::Free(_)) => self.due(store, local, broken).at(),
            _ => None,
        };
        let expiry = self.expiring(store, broken).at();
        due.into_iter()
            .chain(expiry)
            .filter(|at| *at > now.now_ms())
            .min()
            .map(precise)
    }

    fn expiring(&mut self, store: &EmbeddedStore, broken: &mut Broken) -> Next {
        Self::read(&mut self.expiry, store, broken, &mut |step| {
            step.schedule().expiry()
        })
    }

    fn due(&mut self, store: &EmbeddedStore, local: bool, broken: &mut Broken) -> Next {
        Self::read(&mut self.next, store, broken, &mut |step| {
            step.schedule().wake(local)
        })
    }

    fn read(
        next: &mut Owed<Next>,
        store: &EmbeddedStore,
        broken: &mut Broken,
        read: &mut dyn FnMut(&storage::Step<'_>) -> Result<Option<i64>, StorageError>,
    ) -> Next {
        if let read @ Next::Read(_) = *next.input() {
            return read;
        }
        let owed = std::mem::replace(next, Owed::Fresh(Next::Stale));
        match broken.step(store, owed, &mut (), |_, (), step| read(step)) {
            Took::Landed(_, at) => {
                *next = Owed::Fresh(Next::Read(at));
                Next::Read(at)
            }
            Took::Owed(owed) | Took::Refused { owed, .. } => {
                *next = owed;
                Next::Stale
            }
            Took::Answer(_) | Took::Broke => Next::Stale,
        }
    }
}

impl Next {
    const fn at(self) -> Option<i64> {
        match self {
            Self::Read(at) => at,
            Self::Stale => None,
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a due time is milliseconds since the epoch, far below 2^53"
)]
const fn precise(due: i64) -> Wall {
    Wall::new(due as f64)
}

fn settle(
    store: &storage::Step<'_>,
    at: i64,
    job: &str,
    outcome: &Outcome,
) -> Result<(), StorageError> {
    match outcome {
        Outcome::Committed => Ok(()),
        Outcome::Completed => store.schedule().complete(job, at).map(drop),
        Outcome::Failed(recorded) => store
            .schedule()
            .fail(job, at, &recorded.uncaught())
            .map(drop),
    }
}
