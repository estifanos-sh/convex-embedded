pub(crate) mod view;

use super::documents::Carry;
use super::{IdMap, IdMappingContent, ScheduledJob, ScheduledState, StorageError, Txn};
use crate::keyspace::schedules::SCHEDULED_FUNCTIONS;

impl Txn<'_> {
    pub(super) fn schedule_transition(
        &self,
        job_id: &str,
        expected: &str,
        state: ScheduledState,
        now_ms: i64,
        error: Option<&str>,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.atomic(|| {
            let job = self.schedule_state(job_id, expected, state, now_ms, error)?;
            if let Some(job) = &job {
                self.schedule_kept(job)?;
            }
            Ok(job)
        })
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/mutations/scheduler.yaml, Ended
    pub(super) fn schedule_kept(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        let Some(call) = &job.call else {
            return Ok(());
        };
        if !job.state.finished() || !self.driver.outbox_read(&mut |outbox| outbox.holds(call))? {
            return Ok(());
        }
        self.schedule_ended(job)
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/mutations/scheduler.yaml, Ended
    pub(super) fn schedule_ended(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        let items = std::collections::BTreeMap::from([(
            (SCHEDULED_FUNCTIONS, job.job_id.as_str()),
            Carry::Job(job.kept().encode()),
        )]);
        self.items_lay(&items)
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/mutations/scheduler.yaml, Ended
    pub(super) fn schedule_settled<'j>(
        &self,
        jobs: impl Iterator<Item = &'j str>,
    ) -> Result<(), StorageError> {
        let mut items = std::collections::BTreeMap::new();
        for id in jobs {
            if self
                .schedule_read(id)?
                .is_none_or(|job| job.state.finished())
            {
                items.insert((SCHEDULED_FUNCTIONS, id), Carry::Gone);
            }
        }
        self.items_lay(&items)
    }

    #[inline(never)]
    pub(super) fn schedule_cancel_local(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if !self.schedule_read(job_id)?.is_some_and(|job| job.local()) {
            return Err(StorageError::InvalidArgument(format!(
                "A local function's scheduler cancels only local jobs; {job_id} is not one."
            )));
        }
        self.schedule_transition(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Canceled,
            now_ms,
            None,
        )
    }

    #[inline(never)]
    pub(super) fn schedule_cancel(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_transition(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Canceled,
            now_ms,
            None,
        )? {
            return Ok(Some(job));
        }
        if self
            .id_read("_scheduled_functions", job_id)?
            .is_some_and(|mapping| mapping.convex_id().is_some())
        {
            return self.schedule_transition(
                job_id,
                ScheduledState::COMPLETE,
                ScheduledState::Canceled,
                now_ms,
                None,
            );
        }
        Ok(None)
    }

    #[inline(never)]
    pub(super) fn schedule_complete_held(
        &self,
        completion: &crate::types::JobCompletion,
    ) -> Result<(), StorageError> {
        if self
            .schedule_settle(
                &completion.job_id,
                ScheduledState::Complete,
                completion.now_ms,
                None,
            )?
            .is_none()
        {
            return Err(StorageError::Unsatisfiable(format!(
                "scheduled job {} is not running under this store",
                completion.job_id
            )));
        }
        Ok(())
    }

    pub(super) fn schedule_settle(
        &self,
        job_id: &str,
        state: ScheduledState,
        now_ms: i64,
        error: Option<&str>,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let owner = self.store().owner();
        if !self
            .schedule_read(job_id)?
            .is_some_and(|job| job.state.lease().held(owner))
        {
            return Ok(None);
        }
        self.schedule_transition(job_id, ScheduledState::IN_PROGRESS, state, now_ms, error)
    }

    #[inline(never)]
    pub(super) fn schedule_write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.schedule_write(&identity, job))
    }

    pub(super) fn schedule_read(&self, job_id: &str) -> Result<Option<ScheduledJob>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.schedule_read(&identity, job_id))
    }

    /// docs/spec/mutations/scheduler.yaml, Mapped
    pub(super) fn schedule_remote_complete(
        &self,
        mappings: &[crate::types::RemoteScheduleMap],
        now_ms: i64,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let table = "_scheduled_functions";
        let mut completed = Vec::with_capacity(mappings.len());
        for mapping in mappings {
            let job_id = &mapping.local_id;
            let convex_id = &mapping.server_id;
            let existing_mapping = self.id_read(table, job_id)?;
            if let Some(mapping) = &existing_mapping
                && mapping.convex_id() != Some(convex_id)
            {
                return Err(StorageError::Unsatisfiable(
                    "local schedule id is already bound to a different hosted id".to_owned(),
                ));
            }

            // docs/spec/mutations/scheduler.yaml, Retention
            let Some(current) = self.schedule_read(job_id)? else {
                continue;
            };
            match &current.state {
                ScheduledState::Pending | ScheduledState::InProgress { .. } => {
                    if self
                        .schedule_state(
                            job_id,
                            current.state.as_str(),
                            ScheduledState::Complete,
                            now_ms,
                            None,
                        )?
                        .is_none()
                    {
                        return Err(StorageError::Invariant(
                            "remote schedule state changed during completion".to_owned(),
                        ));
                    }
                }
                // docs/spec/mutations/scheduler.yaml, Unreplicated
                ScheduledState::Complete | ScheduledState::Failed | ScheduledState::Canceled => {}
            }

            if existing_mapping.is_none() {
                let mapping = IdMap {
                    table: table.to_owned(),
                    local_id: job_id.clone(),
                    mapping: IdMappingContent::Mapped {
                        convex_id: convex_id.clone(),
                    },
                    created_time: now_ms,
                    updated_time: now_ms,
                };
                self.id_write(&mapping)?;
            }
            let job = self.schedule_read(job_id)?.ok_or_else(|| {
                StorageError::Invariant("completed remote schedule disappeared".to_owned())
            })?;
            completed.push(job);
        }
        Ok(completed)
    }

    /// docs/spec/mutations/scheduler.yaml, Mapped
    pub(super) fn schedule_fail(
        &self,
        job_id: &str,
        now_ms: i64,
        error: &str,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_state(
            job_id,
            ScheduledState::IN_PROGRESS,
            ScheduledState::Failed,
            now_ms,
            Some(error),
        )? {
            return Ok(Some(job));
        }
        self.schedule_state(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Failed,
            now_ms,
            Some(error),
        )
    }

    fn schedule_state(
        &self,
        job_id: &str,
        expected: &str,
        state: ScheduledState,
        now_ms: i64,
        error: Option<&str>,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.schedule_transition(&identity, job_id, expected, state, now_ms, error)
        })
    }
}
