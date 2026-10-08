use super::{scoped, subviews};
use crate::store::{ScheduledJob, ScheduledState, StorageError};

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

    /// When the next lease takes a job: the earliest due time of a pending job or of a running
    /// one an ended store instance leased. A job this instance runs wakes nothing.
    pub fn wake(&self) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let owner = txn.store().open_id;
            txn.driver.keys(&mut |keys| {
                let orphaned = keys.schedule_orphaned(&identity, owner)?;
                let pending = keys.schedule_next(&identity)?;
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

    pub fn cancel(&self, job_id: &str, now_ms: i64) -> Result<Option<ScheduledJob>, StorageError> {
        self.store.read(|txn| {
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
    pub fn write(&self, now_ms: i64) -> Result<Option<ScheduledJob>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let owner = txn.store().open_id;
                let leased = txn.driver.keys(&mut |keys| {
                    let Some(candidate) = keys.schedule_leasable(&identity, now_ms, owner)? else {
                        return Ok(None);
                    };
                    let updated = ScheduledJob {
                        state: ScheduledState::Running { owner: Some(owner) },
                        updated_time: now_ms,
                        ..candidate
                    };
                    keys.schedule_write(&identity, &updated)?;
                    Ok(Some(updated))
                })?;
                if let Some(updated) = &leased {
                    txn.origin_schedule_write(updated)?;
                }
                Ok(leased)
            })
        })
    }
}
