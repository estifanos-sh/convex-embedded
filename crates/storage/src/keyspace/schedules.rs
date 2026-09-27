//! Scheduled jobs: `[schedules][identity][job]` → the job, and `[by state][identity][state]
//! [bound][job]` → empty, where the bound is a running job's lease and any other job's due time,
//! so the earliest pending due time and the earliest running lease are each the first entry of
//! their state.

use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{ScheduledFunctionKind, ScheduledJob, ScheduledState};

#[cold]
#[inline(never)]
fn undecodable(expected: &'static str, got: &str) -> StorageError {
    StorageError::Decode {
        expected,
        index: 0,
        got: got.to_owned(),
    }
}

fn encode(job: &ScheduledJob) -> Vec<u8> {
    Record::default()
        .text(job.kind.as_str())
        .text(&job.name)
        .text(&job.args)
        .int(job.due_time)
        .text(job.state.as_str())
        .opt_int(job.state.lease_until())
        .int(job.created_time)
        .int(job.updated_time)
        .into_bytes()
}

fn decode(job_id: String, bytes: &[u8]) -> Result<ScheduledJob, StorageError> {
    let mut values = Values::new(bytes);
    let kind = values.text_ref()?;
    let kind = ScheduledFunctionKind::decode(kind)
        .ok_or_else(|| undecodable("scheduled function kind", kind))?;
    let name = values.text()?;
    let args = values.text()?;
    let due_time = values.int()?;
    let state = values.text_ref()?;
    let lease_until = values.opt_int()?;
    let state = ScheduledState::decode(state, lease_until)
        .ok_or_else(|| undecodable("scheduled job state", state))?;
    Ok(ScheduledJob {
        job_id,
        kind,
        name,
        args,
        due_time,
        state,
        created_time: values.int()?,
        updated_time: values.int()?,
    })
}

fn bound(job: &ScheduledJob) -> i64 {
    job.state.lease_until().unwrap_or(job.due_time)
}

impl Keys<'_> {
    fn schedule_key(&self, identity: &str, job_id: &str) -> Vec<u8> {
        self.key(Table::Schedules, &[identity, job_id]).into_bytes()
    }

    fn schedule_state_prefix(&self, identity: &str, state: &str) -> Key {
        self.key(Table::SchedulesByState, &[identity, state])
    }

    fn schedule_index_key(&self, identity: &str, job: &ScheduledJob) -> Vec<u8> {
        self.schedule_state_prefix(identity, job.state.as_str())
            .int(bound(job))
            .text(&job.job_id)
            .into_bytes()
    }

    pub(crate) fn schedule_read(
        &mut self,
        identity: &str,
        job_id: &str,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.read(&self.schedule_key(identity, job_id))?
            .map(|bytes| decode(job_id.to_owned(), &bytes))
            .transpose()
    }

    pub(crate) fn schedule_write(
        &mut self,
        identity: &str,
        job: &ScheduledJob,
    ) -> Result<(), StorageError> {
        if let Some(old) = self.schedule_read(identity, &job.job_id)? {
            let old = self.schedule_index_key(identity, &old);
            self.delete(old);
        }
        let index = self.schedule_index_key(identity, job);
        self.write(index, Vec::new());
        let key = self.schedule_key(identity, &job.job_id);
        self.write(key, encode(job));
        Ok(())
    }

    /// Moves the job from `expected` to `state` at `now_ms`, answering the job as written, or
    /// `None` when it is not in `expected`.
    pub(crate) fn schedule_transition(
        &mut self,
        identity: &str,
        job_id: &str,
        expected: &str,
        state: ScheduledState,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let Some(job) = self.schedule_read(identity, job_id)? else {
            return Ok(None);
        };
        if job.state.as_str() != expected {
            return Ok(None);
        }
        let job = ScheduledJob {
            state,
            updated_time: now_ms,
            ..job
        };
        self.schedule_write(identity, &job)?;
        Ok(Some(job))
    }

    /// The least bound of the jobs in `state`: the earliest due time of pending jobs, the
    /// earliest lease of running ones.
    pub(crate) fn schedule_next(
        &mut self,
        identity: &str,
        state: &str,
    ) -> Result<Option<i64>, StorageError> {
        let prefix = self.schedule_state_prefix(identity, state);
        let mut next = None;
        self.range(&prefix, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
            next = Some(fields.int()?);
            Ok(false)
        })?;
        Ok(next)
    }

    /// Every job of `identity`, by due time and then id.
    pub(crate) fn schedule_list(
        &mut self,
        identity: &str,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let prefix = self.key(Table::Schedules, &[identity]);
        let mut jobs = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                jobs.push(decode(fields.text()?, value)?);
                Ok(true)
            },
        )?;
        jobs.sort_by(|a, b| {
            a.due_time
                .cmp(&b.due_time)
                .then_with(|| a.job_id.cmp(&b.job_id))
        });
        Ok(jobs)
    }

    /// The job a lease takes at `now_ms`, the least by due time and then id among the pending
    /// jobs due by then and the running jobs whose lease ended before it. Pending jobs are indexed
    /// by due time, so only the first is read; expired leases are indexed by lease, so each is.
    pub(crate) fn schedule_leasable(
        &mut self,
        identity: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let mut ids = Vec::new();
        for (state, last, limit) in [
            (ScheduledState::PENDING, now_ms, 1),
            (
                ScheduledState::RUNNING,
                now_ms.saturating_sub(1),
                usize::MAX,
            ),
        ] {
            let prefix = self.schedule_state_prefix(identity, state);
            self.range(
                &prefix,
                None,
                lsm::Order::Asc,
                limit,
                &mut |mut fields, _| {
                    if fields.int()? > last {
                        return Ok(false);
                    }
                    ids.push(fields.text()?);
                    Ok(true)
                },
            )?;
        }
        let mut next: Option<ScheduledJob> = None;
        for id in ids {
            if let Some(job) = self.schedule_read(identity, &id)? {
                if next
                    .as_ref()
                    .is_none_or(|held| (job.due_time, &job.job_id) < (held.due_time, &held.job_id))
                {
                    next = Some(job);
                }
            }
        }
        Ok(next)
    }
}
