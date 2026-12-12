//! docs/spec/runtime/kernel.yaml, Leased

use std::collections::BTreeSet;

use binding::{CoreInput, Stand};
use storage::{EmbeddedStore, ScheduledJob, StorageError};
use value::Time;

use crate::calls::Calls;

/// docs/spec/runtime/kernel.yaml, Leased
#[derive(Clone, Copy)]
enum Next {
    /// docs/spec/runtime/kernel.yaml, Leased
    Stale,
    Read(Option<i64>),
}

/// docs/spec/runtime/kernel.yaml, Leased
struct Leased {
    job: String,
    partition: String,
    kind: storage::ScheduledFunctionKind,
}

/// docs/spec/runtime/kernel.yaml, Leased
#[derive(Default)]
enum Lease {
    #[default]
    Free,
    Run(Leased),
    Ended {
        leased: Leased,
        outcome: Outcome,
        at: i64,
    },
}

/// docs/spec/runtime/kernel.yaml, Leased
pub(crate) enum Outcome {
    Committed,
    Completed,
    Failed(String),
}

pub(crate) struct Schedule {
    /// docs/spec/runtime/kernel.yaml, Leased
    local: Option<bool>,
    next: Next,
    expiry: Next,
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
            next: Next::Stale,
            expiry: Next::Stale,
            leased: Lease::Free,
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

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn stale(&mut self) {
        self.next = Next::Stale;
        self.expiry = Next::Stale;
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
    ) -> Result<(), StorageError> {
        self.sync(calls);
        let Some(at) = self.expiring(store)? else {
            return Ok(());
        };
        if at > now.now_ms() {
            return Ok(());
        }
        let gone = stored(store, &mut |store| store.schedule().expire(now.now_ms()))?;
        self.written.extend(gone);
        self.expiry = Next::Stale;
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn serve(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        calls: &Calls,
    ) -> Result<Option<(ScheduledJob, String)>, StorageError> {
        self.sync(calls);
        self.conclude(store, calls)?;
        let (Some(local), Lease::Free) = (self.local, &self.leased) else {
            return Ok(None);
        };
        let key = calls.partition();
        let Some(due) = self.due(store, local)? else {
            return Ok(None);
        };
        if due > now.now_ms() {
            return Ok(None);
        }
        self.stale();
        let (leased, failed) = stored(store, &mut |store| {
            store.schedule().lease().write(now.now_ms(), local)
        })?;
        self.written.extend(failed);
        self.written
            .extend(leased.iter().map(|job| job.job_id.clone()));
        Ok(leased.map(|job| {
            let partition = key.to_owned();
            self.leased = Lease::Run(Leased {
                job: job.job_id.clone(),
                partition: partition.clone(),
                kind: job.kind,
            });
            (job, partition)
        }))
    }

    pub(crate) fn running(&self) -> Option<storage::ScheduledFunctionKind> {
        match &self.leased {
            Lease::Run(leased) => Some(leased.kind),
            Lease::Free | Lease::Ended { .. } => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn finished(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        calls: &Calls,
        outcome: Outcome,
    ) -> Result<(), StorageError> {
        match std::mem::take(&mut self.leased) {
            Lease::Run(leased) => {
                self.leased = Lease::Ended {
                    leased,
                    outcome,
                    at: now.now_ms(),
                };
            }
            held => self.leased = held,
        }
        self.conclude(store, calls)
    }

    /// docs/spec/runtime/kernel.yaml, Leased; docs/spec/storage/end.md, Failed
    fn conclude(&mut self, store: &EmbeddedStore, calls: &Calls) -> Result<(), StorageError> {
        let Lease::Ended {
            leased,
            outcome,
            at,
        } = &self.leased
        else {
            return Ok(());
        };
        if calls.serves(&Stand::Partition {
            key: leased.partition.clone(),
        }) {
            settle(store, *at, &leased.job, outcome)?;
            if !matches!(outcome, Outcome::Committed) {
                self.written.insert(leased.job.clone());
            }
        }
        self.leased = Lease::Free;
        self.stale();
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn wake(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
    ) -> Result<Option<f64>, StorageError> {
        let due = match (self.local, &self.leased) {
            (Some(local), Lease::Free) => self.due(store, local)?,
            _ => None,
        };
        let expiry = self.expiring(store)?;
        Ok(due
            .into_iter()
            .chain(expiry)
            .filter(|at| *at > now.now_ms())
            .min()
            .map(precise))
    }

    fn expiring(&mut self, store: &EmbeddedStore) -> Result<Option<i64>, StorageError> {
        if let Next::Read(at) = self.expiry {
            return Ok(at);
        }
        let at = stored(store, &mut |store| store.schedule().expiry())?;
        self.expiry = Next::Read(at);
        Ok(at)
    }

    fn due(&mut self, store: &EmbeddedStore, local: bool) -> Result<Option<i64>, StorageError> {
        if let Next::Read(due) = self.next {
            return Ok(due);
        }
        let due = stored(store, &mut |store| store.schedule().wake(local))?;
        self.next = Next::Read(due);
        Ok(due)
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a due time is milliseconds since the epoch, far below 2^53"
)]
const fn precise(due: i64) -> f64 {
    due as f64
}

fn settle(
    store: &EmbeddedStore,
    at: i64,
    job: &str,
    outcome: &Outcome,
) -> Result<(), StorageError> {
    match outcome {
        Outcome::Committed => Ok(()),
        Outcome::Completed => {
            stored(store, &mut |store| store.schedule().complete(job, at)).map(drop)
        }
        Outcome::Failed(error) => {
            stored(store, &mut |store| store.schedule().fail(job, at, error)).map(drop)
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Owned
fn stored<T>(
    store: &EmbeddedStore,
    work: &mut dyn FnMut(&EmbeddedStore) -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    let mut answer = Err(StorageError::Ended);
    store.job(&mut |store| answer = work(store))?;
    answer
}
