use super::{scoped, subviews};
use crate::store::{ScheduledFunctionKind, ScheduledJob, ScheduledState, StorageError};

scoped! { Schedule, Lease }

subviews!(Schedule { lease: Lease });

impl Schedule<'_> {
    pub fn write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.schedule_write(job)?;
                txn.origin_schedule_write(job)
            })
        })
    }

    /// When the next lease with `local` takes a job: the earliest due time of a pending job or of
    /// a running one an ended store instance leased. A job this instance runs wakes nothing.
    pub fn wake(&self, local: bool) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let owner = txn.store().open_id;
            txn.driver.keys(&mut |keys| {
                let orphaned = keys.schedule_orphaned(&identity, owner, local)?;
                let pending = keys.schedule_next(&identity, local)?;
                Ok(orphaned.iter().map(|job| job.due_time).chain(pending).min())
            })
        })
    }

    /// Up to `limit` jobs past the job `after`, by id.
    pub fn page(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.schedule_page(&identity, after, limit))
        })
    }

    pub fn complete(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.store.read(|txn| {
            if let Some(job) = txn.schedule_transition(
                job_id,
                ScheduledState::RUNNING,
                ScheduledState::Complete,
                now_ms,
            )? {
                return Ok(Some(job));
            }
            txn.schedule_transition(
                job_id,
                ScheduledState::PENDING,
                ScheduledState::Complete,
                now_ms,
            )
        })
    }

    pub fn fail(&self, job_id: &str, now_ms: i64) -> Result<Option<ScheduledJob>, StorageError> {
        self.store.read(|txn| {
            if let Some(job) = txn.schedule_transition(
                job_id,
                ScheduledState::RUNNING,
                ScheduledState::Failed,
                now_ms,
            )? {
                return Ok(Some(job));
            }
            txn.schedule_transition(
                job_id,
                ScheduledState::PENDING,
                ScheduledState::Failed,
                now_ms,
            )
        })
    }

    /// Cancels a job before it runs. With `local`, the caller is a device-only function, whose
    /// scheduler holds only device-only jobs: a job of the deployment would still run there, so
    /// cancelling it, or an id the device holds no job for, is refused.
    pub fn cancel(
        &self,
        job_id: &str,
        now_ms: i64,
        local: bool,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.store.read(|txn| {
            if local && !txn.schedule_read(job_id)?.is_some_and(|job| job.local()) {
                return Err(StorageError::InvalidArgument(format!(
                    "A local function's scheduler cancels only local jobs; {job_id} is not one."
                )));
            }
            if let Some(job) = txn.schedule_transition(
                job_id,
                ScheduledState::PENDING,
                ScheduledState::Canceled,
                now_ms,
            )? {
                return Ok(Some(job));
            }
            if txn
                .id_read("_scheduled_functions", job_id)?
                .and_then(|mapping| mapping.convex_id().map(str::to_owned))
                .is_some()
            {
                return txn.schedule_transition(
                    job_id,
                    ScheduledState::COMPLETE,
                    ScheduledState::Canceled,
                    now_ms,
                );
            }
            Ok(None)
        })
    }
}

impl Lease<'_> {
    /// Leases the next due job at `now_ms`, of the device's own functions with `local`, to this
    /// store instance. An action an ended instance leased may have run its side effects, and a
    /// scheduled action runs at most once (docs.convex.dev/scheduling/scheduled-functions, "Error
    /// handling"), so it fails rather than runs again.
    pub fn write(&self, now_ms: i64, local: bool) -> Result<Option<ScheduledJob>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let owner = txn.store().open_id;
                let (failed, leased) = txn.driver.keys(&mut |keys| {
                    let mut failed = Vec::new();
                    for job in keys.schedule_orphaned(&identity, owner, local)? {
                        if job.kind == ScheduledFunctionKind::Action {
                            let job = ScheduledJob {
                                state: ScheduledState::Failed,
                                updated_time: now_ms,
                                ..job
                            };
                            keys.schedule_write(&identity, &job)?;
                            failed.push(job);
                        }
                    }
                    let Some(candidate) =
                        keys.schedule_leasable(&identity, now_ms, owner, local)?
                    else {
                        return Ok((failed, None));
                    };
                    let updated = ScheduledJob {
                        state: ScheduledState::Running { owner: Some(owner) },
                        updated_time: now_ms,
                        ..candidate
                    };
                    keys.schedule_write(&identity, &updated)?;
                    Ok((failed, Some(updated)))
                })?;
                for job in failed.iter().chain(&leased) {
                    txn.origin_schedule_write(job)?;
                }
                Ok(leased)
            })
        })
    }
}
