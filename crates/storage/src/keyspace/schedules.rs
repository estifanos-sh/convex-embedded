//! docs/spec/mutations/scheduler.yaml, Retention
//! docs/spec/storage/layout.md, `ScheduleKeys`

use std::borrow::Cow;

use super::Keys;
use super::codec::{self, space};
use super::fronts::Queue;
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use super::writes::Partition;
use crate::error::StorageError;
use crate::types::{
    SCHEDULED_JOB_RETENTION_MS, ScheduledFunctionKind, ScheduledJob, ScheduledState, Walk,
};

const EXPIRY_BATCH: usize = 100;

type Filed = (Queue, Vec<u8>);

pub const SCHEDULED_FUNCTIONS: &str = "_scheduled_functions";

space!(Schedules = Table::Schedules, (Partition, Cow<'k, str>) => Stored);
space!(SchedulesByCreated = Table::SchedulesByCreated, (Partition, i64, Cow<'k, str>) => ());

pub(crate) struct Stored(Vec<u8>);

impl codec::Record for Stored {
    fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.0);
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        Ok(Self(bytes.to_vec()))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn undecodable(expected: &'static str, got: &str) -> StorageError {
    StorageError::corrupt(expected, got.to_owned())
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
        .opt_text(job.call.as_deref())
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
        call: values.opt_text()?,
    })
}

impl Keys<'_> {
    fn schedule_partition(&self, identity: &str) -> Result<Partition, StorageError> {
        self.ordinal(Kind::Identity, identity)
    }

    fn schedule_waiting(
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

    fn schedule_ends(&self, identity: &str) -> Result<Queue, StorageError> {
        Ok(self.queue(self.scoped(Table::SchedulesByExpiry, identity)?))
    }

    fn schedule_queued(
        &self,
        identity: &str,
        job: &ScheduledJob,
    ) -> Result<[Option<Filed>; 2], StorageError> {
        let entry = |queue: Queue, at: i64| {
            let key = queue.prefix.clone().int(at).text(&job.job_id);
            Some((queue, key.into_bytes()))
        };
        if job.state.finished() {
            let at = job.updated_time.saturating_add(SCHEDULED_JOB_RETENTION_MS);
            return Ok([entry(self.schedule_ends(identity)?, at), None]);
        }
        let waiting = |local| {
            self.schedule_waiting(identity, job.state.as_str(), local)
                .map(|queue| entry(queue, job.due_time))
        };
        let local = job.local().then(|| waiting(true)).transpose()?;
        Ok([waiting(false)?, local.flatten()])
    }

    fn schedule_unfile(&mut self, identity: &str, job: &ScheduledJob) -> Result<(), StorageError> {
        let partition = self.schedule_partition(identity)?;
        let id = Cow::Borrowed(job.job_id.as_str());
        self.remove::<SchedulesByCreated>(&(partition, job.created_time, id));
        for (queue, key) in self.schedule_queued(identity, job)?.into_iter().flatten() {
            self.queue_delete(&queue, key)?;
        }
        Ok(())
    }

    pub(crate) fn schedule_read(
        &mut self,
        identity: &str,
        job_id: &str,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let key = (self.schedule_partition(identity)?, Cow::Borrowed(job_id));
        self.get::<Schedules>(&key)?
            .map(|Stored(bytes)| decode(job_id.to_owned(), &bytes))
            .transpose()
    }

    pub(crate) fn schedule_write(
        &mut self,
        identity: &str,
        job: &ScheduledJob,
    ) -> Result<(), StorageError> {
        if let Some(old) = self.schedule_read(identity, &job.job_id)? {
            self.schedule_unfile(identity, &old)?;
        }
        let partition = self.schedule_partition(identity)?;
        let id = Cow::Borrowed(job.job_id.as_str());
        self.put::<SchedulesByCreated>(&(partition, job.created_time, id.clone()), &());
        for (queue, key) in self.schedule_queued(identity, job)?.into_iter().flatten() {
            self.queue_write(&queue, key, &|record| record)?;
        }
        self.put::<Schedules>(&(partition, id), &Stored(encode(job)));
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
        self.schedule_unfile(identity, &job)?;
        let key = (self.schedule_partition(identity)?, Cow::Borrowed(job_id));
        self.remove::<Schedules>(&key);
        Ok(())
    }

    fn schedule_entries(
        &mut self,
        queue: &Queue,
        until: i64,
        limit: usize,
    ) -> Result<Vec<(i64, String)>, StorageError> {
        let mut entries = Vec::new();
        self.queue_range(queue, None, lsm::Order::Asc, limit, &mut |mut fields, _| {
            let at = fields.int()?;
            let held = at <= until;
            if held {
                entries.push((at, fields.text()?));
            }
            Ok(held)
        })?;
        Ok(entries)
    }

    fn schedule_next(
        &mut self,
        identity: &str,
        until: i64,
        local: bool,
    ) -> Result<Vec<(i64, String)>, StorageError> {
        let queue = self.schedule_waiting(identity, ScheduledState::PENDING, local)?;
        self.schedule_entries(&queue, until, 1)
    }

    pub(crate) fn schedule_due(
        &mut self,
        identity: &str,
        now_ms: i64,
        local: bool,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let due = self.schedule_next(identity, now_ms, local)?;
        self.schedule_jobs(identity, due.into_iter().map(|(_, id)| id))
    }

    fn schedule_jobs(
        &mut self,
        identity: &str,
        ids: impl Iterator<Item = String>,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let mut jobs = Vec::new();
        for id in ids {
            jobs.extend(self.schedule_read(identity, &id)?);
        }
        Ok(jobs)
    }

    pub(crate) fn schedule_wake(
        &mut self,
        identity: &str,
        owner: [u8; 16],
        local: bool,
    ) -> Result<Option<i64>, StorageError> {
        let orphaned = self.schedule_orphaned(identity, owner, local)?;
        let pending = self.schedule_next(identity, i64::MAX, local)?;
        let pending = pending.iter().map(|&(due, _)| due);
        Ok(orphaned.iter().map(|job| job.due_time).chain(pending).min())
    }

    pub(crate) fn schedule_expiring(
        &mut self,
        identity: &str,
    ) -> Result<Option<i64>, StorageError> {
        let queue = self.schedule_ends(identity)?;
        let first = self.schedule_entries(&queue, i64::MAX, 1)?.pop();
        Ok(first.map(|(at, _)| at))
    }

    pub(crate) fn schedule_expire(
        &mut self,
        identity: &str,
        now_ms: i64,
    ) -> Result<(bool, Vec<String>), StorageError> {
        let queue = self.schedule_ends(identity)?;
        let expired = self.schedule_entries(&queue, now_ms, EXPIRY_BATCH)?;
        for (at, id) in &expired {
            if self.schedule_read(identity, id)?.is_none() {
                let key = queue.prefix.clone().int(*at).text(id).into_bytes();
                self.queue_delete(&queue, key)?;
            }
            self.schedule_delete(identity, id)?;
            self.id_mapping_delete(identity, SCHEDULED_FUNCTIONS, id)?;
        }
        let full = expired.len() == EXPIRY_BATCH;
        Ok((full, expired.into_iter().map(|(_, id)| id).collect()))
    }

    pub(crate) fn schedule_page(
        &mut self,
        identity: &str,
        page: &Walk<'_>,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let ids = self.ordered_ids(identity, Table::SchedulesByCreated, Table::Schedules, page)?;
        self.schedule_jobs(identity, ids.into_iter())
    }

    pub(crate) fn schedule_orphaned(
        &mut self,
        identity: &str,
        owner: [u8; 16],
        local: bool,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let queue = self.schedule_waiting(identity, ScheduledState::IN_PROGRESS, local)?;
        let entries = self.schedule_entries(&queue, i64::MAX, usize::MAX)?;
        let mut jobs = self.schedule_jobs(identity, entries.into_iter().map(|(_, id)| id))?;
        jobs.retain(|job| !job.state.lease().held(owner));
        Ok(jobs)
    }
}
