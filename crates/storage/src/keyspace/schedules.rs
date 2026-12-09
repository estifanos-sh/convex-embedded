//! Scheduled jobs: `[schedules][identity][job]` → the job, `[by created][identity][created time]
//! [job]` → empty, and `[by state][identity][state][due time][job]` → empty, so the earliest
//! pending due time is the first entry of its state. A job of a device-only function is also
//! indexed under `[local by state]`, so a device that replicates finds the jobs it runs without
//! passing the deployment's. A finished job is in no state index: `[by expiry][identity][expiry
//! time][job]` → empty holds it until Convex's retention ends
//! (docs/spec/mutations/scheduler.yaml, Retention).

use super::Keys;
use super::fronts::Queue;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::Walk;
use crate::types::{
    SCHEDULED_JOB_RETENTION_MS, ScheduledFunctionKind, ScheduledJob, ScheduledState,
};

/// Jobs one expiry batch deletes (`SCHEDULED_JOB_GARBAGE_COLLECTION_BATCH_SIZE` in
/// `convex-backend/crates/common/src/knobs.rs`).
const EXPIRY_BATCH: usize = 100;

pub const SCHEDULED_FUNCTIONS: &str = "_scheduled_functions";

#[cold]
#[optimize(size)]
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
        .value(&job.args)
        .int(job.due_time)
        .text(job.state.as_str())
        .opt_bytes(job.state.lease().owner().as_ref().map(<[u8; 16]>::as_slice))
        .int(job.created_time)
        .int(job.updated_time)
        .opt_text(job.error.as_deref())
        .into_bytes()
}

fn decode(job_id: String, bytes: &[u8]) -> Result<ScheduledJob, StorageError> {
    let mut values = Values::new(bytes);
    let kind = values.text_ref()?;
    let kind = ScheduledFunctionKind::decode(kind)
        .ok_or_else(|| undecodable("scheduled function kind", kind))?;
    let name = values.text()?;
    let args = values.value()?;
    let due_time = values.int()?;
    let state = values.text_ref()?;
    let state = ScheduledState::decode_stored(state, values.opt_bytes()?)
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
        error: values.opt_text()?,
    })
}

impl Keys<'_> {
    fn schedule_key(&self, identity: &str, job_id: &str) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::Schedules, identity, &[job_id])?
            .into_bytes())
    }

    /// The prefix of the jobs in `state`: every job's, or with `local` only the device's own.
    /// The jobs in `state`, by due time and then id, of the device's own with `local`.
    fn schedule_state(
        &self,
        identity: &str,
        state: &str,
        local: bool,
    ) -> Result<Queue, StorageError> {
        let table = if local {
            Table::SchedulesLocalByState
        } else {
            Table::SchedulesByState
        };
        Ok(self.queue(self.keyed(table, identity, &[state])?))
    }

    fn schedule_expiry(&self, identity: &str) -> Result<Queue, StorageError> {
        Ok(self.queue(self.scoped(Table::SchedulesByExpiry, identity)?))
    }

    fn schedule_index(
        &mut self,
        identity: &str,
        job: &ScheduledJob,
        write: bool,
    ) -> Result<(), StorageError> {
        let created = self
            .scoped(Table::SchedulesByCreated, identity)?
            .int(job.created_time)
            .text(&job.job_id)
            .into_bytes();
        if write {
            self.write(created, Vec::new());
        } else {
            self.delete(created);
        }
        if job.state.finished() {
            let queue = self.schedule_expiry(identity)?;
            let key = queue
                .prefix
                .clone()
                .int(job.updated_time.saturating_add(SCHEDULED_JOB_RETENTION_MS))
                .text(&job.job_id)
                .into_bytes();
            if write {
                self.queue_write(&queue, key, &|record| record)?;
            } else {
                self.queue_delete(&queue, key)?;
            }
            return Ok(());
        }
        for local in [false, true] {
            if local && !job.local() {
                continue;
            }
            let queue = self.schedule_state(identity, job.state.as_str(), local)?;
            let key = queue
                .prefix
                .clone()
                .int(job.due_time)
                .text(&job.job_id)
                .into_bytes();
            if write {
                self.queue_write(&queue, key, &|record| record)?;
            } else {
                self.queue_delete(&queue, key)?;
            }
        }
        Ok(())
    }

    pub(crate) fn schedule_read(
        &mut self,
        identity: &str,
        job_id: &str,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.read(self.schedule_key(identity, job_id)?)?
            .map(|bytes| decode(job_id.to_owned(), &bytes))
            .transpose()
    }

    pub(crate) fn schedule_write(
        &mut self,
        identity: &str,
        job: &ScheduledJob,
    ) -> Result<(), StorageError> {
        if let Some(old) = self.schedule_read(identity, &job.job_id)? {
            self.schedule_index(identity, &old, false)?;
        }
        self.schedule_index(identity, job, true)?;
        let key = self.schedule_key(identity, &job.job_id);
        self.write(key?, encode(job));
        Ok(())
    }

    pub(crate) fn schedule_delete(
        &mut self,
        identity: &str,
        job_id: &str,
    ) -> Result<(), StorageError> {
        let Some(job) = self.schedule_read(identity, job_id)? else {
            return Ok(());
        };
        self.schedule_index(identity, &job, false)?;
        let key = self.schedule_key(identity, job_id);
        self.delete(key?);
        Ok(())
    }

    /// Moves the job from `expected` to `state` at `now_ms`, failed with `error`, answering the job
    /// as written, or `None` when it is not in `expected`.
    pub(crate) fn schedule_transition(
        &mut self,
        identity: &str,
        job_id: &str,
        expected: &str,
        state: ScheduledState,
        now_ms: i64,
        error: Option<&str>,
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
            error: error.map(str::to_owned),
            ..job
        };
        self.schedule_write(identity, &job)?;
        Ok(Some(job))
    }

    /// The earliest due time of a pending job, of the device's own with `local`.
    pub(crate) fn schedule_next(
        &mut self,
        identity: &str,
        local: bool,
    ) -> Result<Option<i64>, StorageError> {
        let queue = self.schedule_state(identity, ScheduledState::PENDING, local)?;
        let mut next = None;
        self.queue_range(&queue, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
            next = Some(fields.int()?);
            Ok(false)
        })?;
        Ok(next)
    }

    /// When the earliest finished job expires.
    pub(crate) fn schedule_expiring(
        &mut self,
        identity: &str,
    ) -> Result<Option<i64>, StorageError> {
        let queue = self.schedule_expiry(identity)?;
        let mut next = None;
        self.queue_range(&queue, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
            next = Some(fields.int()?);
            Ok(false)
        })?;
        Ok(next)
    }

    /// Deletes one batch of the finished jobs expired by `now_ms`, each with its id mapping, and
    /// answers whether the batch was full, so more may be expired, and the ids it deleted.
    pub(crate) fn schedule_expire(
        &mut self,
        identity: &str,
        now_ms: i64,
    ) -> Result<(bool, Vec<String>), StorageError> {
        let queue = self.schedule_expiry(identity)?;
        let mut expired = Vec::new();
        self.queue_range(
            &queue,
            None,
            lsm::Order::Asc,
            EXPIRY_BATCH,
            &mut |mut fields, _| {
                let at = fields.int()?;
                if at > now_ms {
                    return Ok(false);
                }
                expired.push((at, fields.text()?));
                Ok(true)
            },
        )?;
        for (at, id) in &expired {
            if self.schedule_read(identity, id)?.is_some() {
                self.schedule_delete(identity, id)?;
            } else {
                let key = queue.prefix.clone().int(*at).text(id).into_bytes();
                self.queue_delete(&queue, key)?;
            }
            self.id_mapping_delete(identity, SCHEDULED_FUNCTIONS, id)?;
        }
        let full = expired.len() == EXPIRY_BATCH;
        Ok((full, expired.into_iter().map(|(_, id)| id).collect()))
    }

    /// The jobs of `identity` `page` walks.
    pub(crate) fn schedule_page(
        &mut self,
        identity: &str,
        page: &Walk<'_>,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let ids = self.ordered_ids(identity, Table::SchedulesByCreated, Table::Schedules, page)?;
        let mut jobs = Vec::with_capacity(ids.len());
        for job_id in ids {
            jobs.extend(self.schedule_read(identity, &job_id)?);
        }
        Ok(jobs)
    }

    /// The running jobs `owner` did not lease, of the device's own with `local`: each was leased
    /// by a stay that ended before it settled the job. A store runs one job at a time,
    /// so there are few.
    pub(crate) fn schedule_orphaned(
        &mut self,
        identity: &str,
        owner: [u8; 16],
        local: bool,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let queue = self.schedule_state(identity, ScheduledState::IN_PROGRESS, local)?;
        let mut ids = Vec::new();
        self.queue_range(
            &queue,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                fields.int()?;
                ids.push(fields.text()?);
                Ok(true)
            },
        )?;
        let mut orphaned = Vec::new();
        for id in ids {
            if let Some(job) = self.schedule_read(identity, &id)?
                && !job.state.lease().held(owner)
            {
                orphaned.push(job);
            }
        }
        Ok(orphaned)
    }

    /// The job a lease by `owner` takes at `now_ms`, of the device's own with `local`: the least
    /// by due time and then id among the pending jobs due by then and the running jobs an ended
    /// stay leased.
    pub(crate) fn schedule_leasable(
        &mut self,
        identity: &str,
        now_ms: i64,
        owner: [u8; 16],
        local: bool,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let queue = self.schedule_state(identity, ScheduledState::PENDING, local)?;
        let mut due = None;
        self.queue_range(&queue, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
            if fields.int()? <= now_ms {
                due = Some(fields.text()?);
            }
            Ok(false)
        })?;
        let mut candidates = self.schedule_orphaned(identity, owner, local)?;
        if let Some(id) = due {
            candidates.extend(self.schedule_read(identity, &id)?);
        }
        Ok(candidates.into_iter().min_by(|left, right| {
            (left.due_time, &left.job_id).cmp(&(right.due_time, &right.job_id))
        }))
    }
}
