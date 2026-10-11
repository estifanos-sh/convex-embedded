use super::{IdMapping, IdMappingContent, ScheduledJob, ScheduledState, StorageError, Txn};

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
            let updated = self.schedule_state(job_id, expected, state, now_ms, error)?;
            if let Some(updated) = &updated {
                self.origin_schedule_write(updated)?;
            }
            Ok(updated)
        })
    }

    /// Cancels a job of a device-only function before it runs. A device-only function's scheduler
    /// holds no other job: one of the deployment would still run there, so cancelling it, or an
    /// id the device holds no job for, is refused.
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

    /// Cancels a job before it runs, or a hosted one the device holds complete: the deployment
    /// runs it, and the cancel's replay cancels it there. Any other job is left as it is.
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

    /// Completes the job a commit is the mutation of. It must be running under this stay's lease:
    /// a job another stay took is not this commit's to complete, and running it would run it
    /// twice.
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

    /// Settles as `state` a job running under this stay's lease, answering it as written, or
    /// `None` when this stay does not hold it.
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
        self.schedule_transition(job_id, ScheduledState::RUNNING, state, now_ms, error)
    }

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

    pub(super) fn schedule_remote_complete(
        &self,
        mappings: &[crate::types::RemoteScheduleMapping],
        now_ms: i64,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let table = "_scheduled_functions";
        let mut completed = Vec::with_capacity(mappings.len());
        for mapping in mappings {
            let job_id = &mapping.local_id;
            let convex_id = &mapping.server_id;
            let existing_mapping = self.id_read(table, job_id)?;
            if let Some(mapping) = &existing_mapping {
                if mapping.convex_id() != Some(convex_id) {
                    return Err(StorageError::Unsatisfiable(
                        "local schedule id is already bound to a different hosted id".to_owned(),
                    ));
                }
            }

            let current = self.schedule_read(job_id)?;
            let Some(current) = current else {
                return Err(StorageError::Unsatisfiable(
                    "remote schedule completion references an unknown local job".to_owned(),
                ));
            };
            match &current.state {
                ScheduledState::Pending | ScheduledState::Running { .. } => {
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
                        return Err(StorageError::Unsatisfiable(
                            "remote schedule state changed during completion".to_owned(),
                        ));
                    }
                }
                ScheduledState::Complete if existing_mapping.is_some() => {}
                ScheduledState::Canceled => {}
                _ => {
                    return Err(StorageError::Unsatisfiable(format!(
                        "cannot remotely complete schedule in {} state",
                        current.state.as_str()
                    )));
                }
            }

            if existing_mapping.is_none() {
                let mapping = IdMapping {
                    table: table.to_owned(),
                    local_id: job_id.clone(),
                    mapping: IdMappingContent::Mapped {
                        convex_id: convex_id.clone(),
                    },
                    created_time: now_ms,
                    updated_time: now_ms,
                };
                self.id_write(&mapping)?;
                self.origin_id_mapping_write(&mapping)?;
            }
            let job = self.schedule_read(job_id)?.ok_or_else(|| {
                StorageError::Unsatisfiable("completed remote schedule disappeared".to_owned())
            })?;
            self.origin_schedule_write(&job)?;
            completed.push(job);
        }
        Ok(completed)
    }

    pub(super) fn schedule_fail(
        &self,
        job_id: &str,
        now_ms: i64,
        error: &str,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_state(
            job_id,
            ScheduledState::RUNNING,
            ScheduledState::Failed,
            now_ms,
            Some(error),
        )? {
            self.origin_schedule_write(&job)?;
            return Ok(Some(job));
        }
        let job = self.schedule_state(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Failed,
            now_ms,
            Some(error),
        )?;
        if let Some(job) = &job {
            self.origin_schedule_write(job)?;
        }
        Ok(job)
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
