use super::target::Target;
use crate::keyspace::bootstrap::{
    CANDIDATE_QUEUE_POLICY_CURSOR_KEY, CANDIDATE_QUEUE_POLICY_STATE_KEY, DeleteState, PolicyState,
};
use crate::keyspace::names::Kind;
use crate::keyspace::record::{Record, Values};
use crate::keyspace::writes::Partition;
use crate::store::writes::carried::sealed;
use crate::store::{MigrationStep, StorageError, Txn};
use crate::types::{CommitSeq, Unreleased};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct QueuePolicyCursor {
    pub after: Option<(Partition, CommitSeq)>,
    /// docs/spec/storage/migration.md, Policy
    pub cutting: Option<Partition>,
}

impl QueuePolicyCursor {
    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        let int = |value: u64| value.cast_signed();
        Record::default()
            .opt_int(self.after.map(|(partition, _)| int(partition)))
            .opt_int(self.after.map(|(_, seq)| int(seq)))
            .opt_int(self.cutting.map(int))
            .into_bytes()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let partition = values.opt_int()?.map(i64::cast_unsigned);
        let seq = values.opt_int()?.map(i64::cast_unsigned);
        let cutting = values.opt_int()?.map(i64::cast_unsigned);
        values.end()?;
        Ok(Self {
            after: partition.zip(seq),
            cutting,
        })
    }
}

impl Txn<'_> {
    pub(crate) fn queue_policy_step(
        &self,
        target: &Target,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        self.ensure_candidate(generation)?;
        let state = match self.bootstrap_read(CANDIDATE_QUEUE_POLICY_STATE_KEY)? {
            None => PolicyState::Collection,
            Some(bytes) => PolicyState::decode(&bytes).ok_or_else(|| phase_invalid(&bytes))?,
        };
        if state == PolicyState::Complete {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let bound = self.driver.generation();
        self.driver.generation_write(generation);
        let step = self.atomic(|| self.queue_policy_entry(target, generation));
        self.driver.generation_write(bound);
        step
    }

    /// docs/spec/storage/migration.md, Policy
    fn queue_policy_entry(
        &self,
        target: &Target,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let mut cursor = self
            .bootstrap_read(CANDIDATE_QUEUE_POLICY_CURSOR_KEY)?
            .map(|bytes| QueuePolicyCursor::decode(&bytes))
            .transpose()?
            .unwrap_or_default();
        let Some((at, pending)) = self.writes().walk(cursor.after)? else {
            self.write_bootstrap(
                CANDIDATE_QUEUE_POLICY_STATE_KEY,
                PolicyState::Complete.bytes(),
            )?;
            self.bootstrap_delete(CANDIDATE_QUEUE_POLICY_CURSOR_KEY)?;
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        };
        let (partition, _) = at;
        match pending {
            Unreleased::Queued(record) | Unreleased::Refused { record, .. } => {
                let cut = cursor.cutting == Some(partition) || {
                    let identity = self
                        .driver
                        .keys(&mut |keys| keys.named(Kind::Identity, partition))?;
                    let mut push = record.push.clone();
                    self.queued_read(generation, &identity, &mut push)?;
                    !target.admits(&push, &self.owned())?
                };
                if cut {
                    cursor.cutting = Some(partition);
                    let envelope = sealed(record);
                    self.writes().put(at, &Unreleased::Cut { envelope })?;
                }
            }
            Unreleased::Cut { .. } => cursor.cutting = Some(partition),
            Unreleased::Applied { .. } => {}
        }
        cursor.after = Some(at);
        self.write_bootstrap(CANDIDATE_QUEUE_POLICY_CURSOR_KEY, &cursor.encode())?;
        Ok(MigrationStep {
            done: false,
            records: 1,
        })
    }

    pub(crate) fn ensure_candidate(&self, generation: i64) -> Result<(), StorageError> {
        let active_generation = self
            .bootstrap_i64_read(crate::keyspace::bootstrap::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        if self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_DELETE_STATE_KEY)?
            .as_deref()
            == Some(DeleteState::Authorized.bytes())
        {
            return Err(StorageError::Unsatisfiable(
                "candidate generation is authorized only for deletion".to_owned(),
            ));
        }
        if self.bootstrap_i64_read(crate::keyspace::bootstrap::CANDIDATE_GENERATION_KEY)?
            == Some(generation)
            && self.bootstrap_i64_read(crate::keyspace::bootstrap::CANDIDATE_SOURCE_KEY)?
                == Some(active_generation)
        {
            return Ok(());
        }
        Err(StorageError::Unsatisfiable(
            "candidate generation is not owned by the active generation".to_owned(),
        ))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn phase_invalid(bytes: &[u8]) -> StorageError {
    StorageError::IncompatibleStore(format!(
        "candidate queue policy phase is invalid: {}",
        String::from_utf8_lossy(bytes)
    ))
}
