use crate::store::receivers::{scoped, subviews};
use crate::store::{ScheduledFunctionKind, ScheduledJob, ScheduledState, StorageError};
use crate::types::Walk;

scoped! { Schedule, Lease }

subviews!(Schedule { lease: Lease });

const TRANSIENT: &str = "Transient error while executing action";

impl Schedule<'_> {
    pub fn write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.schedule_write(job)))
    }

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

    pub fn expiry(&self) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.schedule_expiring(&identity))
        })
    }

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

    pub fn page(&self, page: &Walk<'_>) -> Result<Vec<ScheduledJob>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.schedule_page(&identity, page))
        })
    }

    pub fn complete(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.store
            .read(|txn| txn.schedule_settle(job_id, ScheduledState::Complete, now_ms, None))
    }

    pub fn fail(
        &self,
        job_id: &str,
        now_ms: i64,
        error: &str,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.store
            .read(|txn| txn.schedule_settle(job_id, ScheduledState::Failed, now_ms, Some(error)))
    }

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
    pub fn write(
        &self,
        now_ms: i64,
        local: bool,
    ) -> Result<(Option<ScheduledJob>, Vec<String>), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let owner = txn.store().owner();
                let mut ended = Vec::new();
                let leased = txn.driver.keys(&mut |keys| {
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
                            ended.push(job);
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
                })?;
                drop(identity);
                for job in &ended {
                    txn.schedule_kept(job)?;
                }
                Ok(leased)
            })
        })
    }
}
