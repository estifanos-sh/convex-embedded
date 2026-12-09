use super::{scoped, subviews};
use crate::store::{ScheduledFunctionKind, ScheduledJob, ScheduledState, StorageError};
use crate::types::Walk;

scoped! { Schedule, Lease }

subviews!(Schedule { lease: Lease });

/// convex-backend's failure of an action whose run ended before it settled
/// (`application/src/scheduled_jobs/mod.rs`): it ran at most once, so it is not run again.
const TRANSIENT: &str = "Transient error while executing action";

impl Schedule<'_> {
    pub fn write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.schedule_write(job)))
    }

    /// When the next lease with `local` takes a job: the earliest due time of a pending job or of
    /// a running one an ended stay leased. A job this stay runs wakes nothing.
    pub fn wake(&self, local: bool) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let owner = txn.store().owner();
            txn.driver.keys(&mut |keys| {
                let orphaned = keys.schedule_orphaned(&identity, owner, local)?;
                let pending = keys.schedule_next(&identity, local)?;
                Ok(orphaned.iter().map(|job| job.due_time).chain(pending).min())
            })
        })
    }

    /// When the earliest finished job expires.
    pub fn expiry(&self) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.schedule_expiring(&identity))
        })
    }

    /// Deletes the finished jobs Convex's retention has ended by `now_ms`, a batch to a commit,
    /// and answers their ids.
    pub fn expire(&self, now_ms: i64) -> Result<Vec<String>, StorageError> {
        let mut gone = Vec::new();
        loop {
            let (more, mut batch) = self.store.read(|txn| {
                txn.atomic(|| {
                    let identity = txn.identity_key.read();
                    txn.driver
                        .keys(&mut |keys| keys.schedule_expire(&identity, now_ms))
                })
            })?;
            gone.append(&mut batch);
            if !more {
                return Ok(gone);
            }
        }
    }

    pub fn read(&self, job_id: &str) -> Result<Option<ScheduledJob>, StorageError> {
        self.store.read(|txn| txn.schedule_read(job_id))
    }

    /// The jobs `page` walks.
    pub fn page(&self, page: &Walk<'_>) -> Result<Vec<ScheduledJob>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.schedule_page(&identity, page))
        })
    }

    /// Completes a job this stay holds leased; any other is left as it is.
    pub fn complete(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.store
            .read(|txn| txn.schedule_settle(job_id, ScheduledState::Complete, now_ms, None))
    }

    /// Fails a job this stay holds leased; any other is left as it is.
    pub fn fail(
        &self,
        job_id: &str,
        now_ms: i64,
        error: &str,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.store
            .read(|txn| txn.schedule_settle(job_id, ScheduledState::Failed, now_ms, Some(error)))
    }

    /// Cancels a job before it runs; with `local`, for a device-only function, only a job of one.
    pub fn cancel(
        &self,
        job_id: &str,
        now_ms: i64,
        local: bool,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.store.read(|txn| {
            if local {
                txn.schedule_cancel_local(job_id, now_ms)
            } else {
                txn.schedule_cancel(job_id, now_ms)
            }
        })
    }
}

impl Lease<'_> {
    /// Leases the next due job at `now_ms`, of the device's own functions with `local`, to this
    /// stay (`Lease`). An action an ended stay leased may have run its side effects, and a
    /// scheduled action runs at most once (docs.convex.dev/scheduling/scheduled-functions, "Error
    /// handling"), so it fails rather than runs again. Answers the job leased and the ids of the
    /// actions it failed.
    pub fn write(
        &self,
        now_ms: i64,
        local: bool,
    ) -> Result<(Option<ScheduledJob>, Vec<String>), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let owner = txn.store().owner();
                txn.driver.keys(&mut |keys| {
                    let mut failed = Vec::new();
                    for job in keys.schedule_orphaned(&identity, owner, local)? {
                        if job.kind == ScheduledFunctionKind::Action {
                            failed.push(job.job_id.clone());
                            let job = ScheduledJob {
                                state: ScheduledState::Failed,
                                updated_time: now_ms,
                                error: Some(TRANSIENT.to_owned()),
                                ..job
                            };
                            keys.schedule_write(&identity, &job)?;
                        }
                    }
                    let Some(candidate) =
                        keys.schedule_leasable(&identity, now_ms, owner, local)?
                    else {
                        return Ok((None, failed));
                    };
                    let updated = ScheduledJob {
                        state: ScheduledState::InProgress {
                            lease: crate::types::Lease::Held { owner },
                        },
                        updated_time: now_ms,
                        ..candidate
                    };
                    keys.schedule_write(&identity, &updated)?;
                    Ok((Some(updated), failed))
                })
            })
        })
    }
}
