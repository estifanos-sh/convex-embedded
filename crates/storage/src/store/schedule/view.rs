use crate::store::receivers::scoped;
use crate::store::{ScheduledJob, ScheduledState, StorageError};
use crate::types::Walk;

scoped! { Schedules }

impl Schedules<'_> {
    pub fn read(&self, job_id: &str) -> Result<Option<ScheduledJob>, StorageError> {
        self.store.read(|txn| txn.schedule_read(job_id))
    }

    pub fn page(&self, page: &Walk<'_>) -> Result<Vec<ScheduledJob>, StorageError> {
        self.store
            .read(|txn| txn.schedule_keys(&mut |keys, identity| keys.schedule_page(identity, page)))
    }

    pub fn write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.schedule_write(job)))
    }

    pub fn lease(
        &self,
        now_ms: i64,
        local: bool,
    ) -> Result<(Option<ScheduledJob>, Vec<String>), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.schedule_lease(now_ms, local)))
    }

    pub fn wake(&self, local: bool) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let owner = txn.store().owner();
            txn.schedule_keys(&mut |keys, identity| keys.schedule_wake(identity, owner, local))
        })
    }

    pub fn expiry(&self) -> Result<Option<i64>, StorageError> {
        self.store
            .read(|txn| txn.schedule_keys(&mut |keys, identity| keys.schedule_expiring(identity)))
    }

    pub fn expire(&self, now_ms: i64) -> Result<Vec<String>, StorageError> {
        let mut gone = Vec::new();
        loop {
            let (more, mut batch) = self.store.read(|txn| {
                txn.atomic(|| {
                    txn.schedule_keys(&mut |keys, identity| keys.schedule_expire(identity, now_ms))
                })
            })?;
            gone.append(&mut batch);
            if !more {
                return Ok(gone);
            }
        }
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
        self.store
            .read(|txn| txn.schedule_cancel(job_id, now_ms, local))
    }
}
