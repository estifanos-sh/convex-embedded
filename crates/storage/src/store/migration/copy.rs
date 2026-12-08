use std::ops::{Bound, ControlFlow};

use rustc_hash::FxHashSet;

use crate::keyspace::Keys;
use crate::keyspace::bootstrap::CopyState;
use crate::keyspace::counts::Count;
use crate::keyspace::documents::read_id;
use crate::keyspace::key::{Fields, Key};
use crate::keyspace::names::Kind;
use crate::keyspace::record::{Record, Values};
use crate::keyspace::replicas::ReplicaRecord;
use crate::keyspace::table::Table;
use crate::store::{
    IDENTITY_STATE_META, MigrationStep, OriginCursor, StorageError, TablePlacement, Txn,
    origin_record_check,
};

/// Entries the table copy reads from the engine at once, between checks of its step's bytes.
const COPY_PAGE: usize = 64;

/// Where the replica copy resumes: past the identity whose replica it copied last.
#[derive(Debug, Default)]
pub(in crate::store) struct ReplicaCursor {
    pub(in crate::store) identity_key: String,
}

impl ReplicaCursor {
    pub(in crate::store) fn encode(&self) -> Vec<u8> {
        Record::default().text(&self.identity_key).into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let cursor = Self {
            identity_key: values.text()?,
        };
        values.end()?;
        Ok(cursor)
    }
}

struct CandidateReplica {
    identity_key: String,
    replica: ReplicaRecord,
}

impl Txn<'_> {
    pub(crate) fn candidate_origin_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        match self.candidate_copy_state_read()? {
            Some(CopyState::Origins | CopyState::Complete) => {}
            Some(CopyState::Tables) => {
                return self.candidate_tables_copy_step(source_generation, candidate_generation);
            }
            Some(CopyState::Holds) => {
                return self.candidate_holds_copy_step(source_generation, candidate_generation);
            }
            _ => return self.candidate_replicas_copy_step(source_generation, candidate_generation),
        }
        if self.candidate_origin_copy_complete()? {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let cursor = self.candidate_origin_copy_cursor_read()?;
        let page = self.origin_page_read(source_generation, &cursor, usize::MAX)?;
        if page.is_empty() {
            self.atomic(|| {
                self.write_bootstrap(
                    crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY,
                    CopyState::Complete.bytes(),
                )?;
                self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)
            })?;
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        }
        for record in &page {
            origin_record_check(record)?;
        }
        let Some(last) = page.last() else {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        };
        let next = OriginCursor {
            identity_key: last.identity_key.clone(),
            kind: last.kind,
            record_key: last.record_key.clone(),
        };
        let encoded = next.encode();
        let records = page.len();
        self.atomic(|| {
            for record in &page {
                self.origin_record_write(candidate_generation, record)?;
            }
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY,
                &encoded,
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records,
        })
    }

    fn candidate_copy_phase_advance(
        &self,
        phase: CopyState,
    ) -> Result<MigrationStep, StorageError> {
        self.atomic(|| {
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY,
                phase.bytes(),
            )?;
            self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)
        })?;
        Ok(MigrationStep {
            done: false,
            records: 0,
        })
    }

    /// The copy's state, or none before it starts; a value no state spells is refused.
    fn candidate_copy_state_read(&self) -> Result<Option<CopyState>, StorageError> {
        self.bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY)?
            .map(|bytes| {
                CopyState::decode(&bytes).ok_or_else(|| {
                    StorageError::IncompatibleStore(format!(
                        "candidate copy state is invalid: {}",
                        String::from_utf8_lossy(&bytes)
                    ))
                })
            })
            .transpose()
    }

    fn candidate_replicas_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let cursor = self.candidate_replica_cursor_read()?;
        let page = self.candidate_replicas_read(&cursor.identity_key)?;
        let Some(last) = page.last() else {
            return self.candidate_copy_phase_advance(CopyState::Tables);
        };
        let next = ReplicaCursor {
            identity_key: last.identity_key.clone(),
        };
        self.driver.generation_write(candidate_generation);
        let written = self.atomic(|| {
            for replica in &page {
                self.write_replica_for_identity(&replica.identity_key, &replica.replica)?;
            }
            self.candidate_replica_cursor_write(&next)
        });
        self.driver.generation_write(source_generation);
        written?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    /// Copies one step of the tables a candidate carries from the source generation, entry for
    /// entry ([`Table::CARRIED`]): only the generation in front of a key changes, and each
    /// subscription named back from its ordinal gets the page record holding that ordinal alone
    /// ([`Keys::subscription_carried`]), as its page records are not carried. The cursor is the
    /// table's place in that list and the last key copied.
    fn candidate_tables_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let cursor = self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .unwrap_or_default();
        let (mut at, mut after) = match cursor.split_first() {
            Some((at, after)) => (usize::from(*at), Some(after.to_vec())),
            None => (0, None),
        };
        let budget = lsm::STEP;
        let mut copied: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        let mut bytes = 0;
        let mut texts = None;
        while let Some(table) = Table::CARRIED.get(at) {
            let from = Keys::table_at(*table, source_generation).into_bytes();
            let to = Keys::table_at(*table, candidate_generation).into_bytes();
            let end = Key::past(&from);
            let mut page: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
            self.driver.keys(&mut |keys| {
                let lower = after
                    .as_deref()
                    .map_or(Bound::Included(from.as_slice()), Bound::Excluded);
                keys.visit(
                    lower,
                    Bound::Excluded(end.as_slice()),
                    lsm::Order::Asc,
                    COPY_PAGE,
                    &mut |key, value| {
                        page.push((key.to_vec(), value.to_vec()));
                        ControlFlow::Continue(())
                    },
                )
            })?;
            let Some((last, _)) = page.last() else {
                at += 1;
                after = None;
                continue;
            };
            after = Some(last.clone());
            for (key, value) in page {
                let rest = key.get(from.len()..).unwrap_or_default();
                if !carried(*table, rest)?
                    || !self.candidate_held_carried(
                        *table,
                        rest,
                        candidate_generation,
                        &mut texts,
                    )?
                {
                    continue;
                }
                bytes += key.len() + value.len();
                if *table == Table::Subscriptions {
                    copied.push(Keys::subscription_carried(
                        candidate_generation,
                        rest,
                        &value,
                    )?);
                }
                let mut moved = to.clone();
                moved.extend_from_slice(rest);
                copied.push((moved, value));
            }
            if bytes >= budget {
                break;
            }
        }
        let Some(table) = u8::try_from(at).ok().filter(|_| at < Table::CARRIED.len()) else {
            return self.atomic(|| {
                self.driver.keys(&mut |keys| {
                    for (key, value) in std::mem::take(&mut copied) {
                        keys.write(key, value);
                    }
                    Ok(())
                })?;
                self.candidate_copy_phase_advance(CopyState::Holds)
            });
        };
        let mut next = vec![table];
        next.extend_from_slice(after.as_deref().unwrap_or_default());
        let records = copied.len();
        self.atomic(|| {
            self.driver.keys(&mut |keys| {
                for (key, value) in std::mem::take(&mut copied) {
                    keys.write(key, value);
                }
                Ok(())
            })?;
            self.write_bootstrap(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY, &next)
        })?;
        Ok(MigrationStep {
            done: false,
            records,
        })
    }

    /// Holds for the candidate, a step's bytes of them at a time, the bytes of every file the
    /// source generation holds: its stored files, and those a deleted file's pending upload
    /// keeps. The cursor is the last hold's identity and storage id.
    fn candidate_holds_copy_step(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let after = self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| -> Result<(String, String), StorageError> {
                let mut values = Values::new(&bytes);
                let cursor = (values.text()?, values.text()?);
                values.end()?;
                Ok(cursor)
            })
            .transpose()?;
        let budget = lsm::STEP;
        let page = self.driver.keys(&mut |keys| {
            let held = keys.holds_page(
                source_generation,
                None,
                after
                    .as_ref()
                    .map(|(identity, storage_id)| (identity.as_str(), storage_id.as_str())),
                budget,
            )?;
            let mut page = Vec::with_capacity(held.len());
            for (identity, storage_id) in held {
                let sha256 = keys.hold_read(source_generation, &identity, &storage_id)?;
                page.push((identity, storage_id, sha256));
            }
            Ok(page)
        })?;
        let Some((identity, storage_id, _)) = page.last() else {
            return self.candidate_copy_phase_advance(CopyState::Origins);
        };
        let next = Record::default()
            .text(identity)
            .text(storage_id)
            .into_bytes();
        self.atomic(|| {
            for (identity, storage_id, sha256) in &page {
                if let Some(sha256) = sha256 {
                    self.file_hold(candidate_generation, identity, storage_id, sha256)?;
                }
            }
            self.write_bootstrap(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY, &next)
        })?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    /// Whether an entry of a held field's table, keyed `rest` past the table's prefix, is one of
    /// a field the candidate still holds as chunks: one it no longer holds is left with
    /// its records, so no reopen resumes a record a field nobody holds would wait on
    /// (docs/spec/storage/migration.md, Policy). `held` is the candidate's such fields, read
    /// once a step meets the first held entry.
    fn candidate_held_carried(
        &self,
        table: Table,
        rest: &[u8],
        candidate_generation: i64,
        held: &mut Option<FxHashSet<(String, String)>>,
    ) -> Result<bool, StorageError> {
        if !matches!(
            table,
            Table::FieldHeld | Table::FieldHeldDocs | Table::FieldHeldRecords
        ) {
            return Ok(true);
        }
        let held = match held {
            Some(held) => held,
            None => held.insert(self.candidate_held(candidate_generation)?),
        };
        let named = self.driver.keys(&mut |keys| {
            let mut fields = Fields::new(rest, 0);
            fields.ordinal()?;
            let table = keys.named(Kind::Table, fields.ordinal()?)?;
            read_id(&mut fields, &table)?;
            Ok((table, keys.named(Kind::Field, fields.ordinal()?)?))
        })?;
        Ok(held.contains(&named))
    }

    /// The fields the candidate's schema holds as chunks, by table and field.
    fn candidate_held(
        &self,
        candidate_generation: i64,
    ) -> Result<FxHashSet<(String, String)>, StorageError> {
        let bound = self.driver.generation();
        self.driver.generation_write(candidate_generation);
        let schema = self.stored_schema_manifest();
        self.driver.generation_write(bound);
        let schema = schema?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "the candidate generation has no stored schema manifest".to_owned(),
            )
        })?;
        let mut held = FxHashSet::default();
        for table in &schema.tables {
            if table.placement != TablePlacement::Replicated {
                continue;
            }
            for field in &table.merge_fields {
                if field.held()? {
                    held.insert((table.name.clone(), field.field.clone()));
                }
            }
        }
        Ok(held)
    }

    fn candidate_replica_cursor_read(&self) -> Result<ReplicaCursor, StorageError> {
        self.bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| {
                ReplicaCursor::decode(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate replica copy cursor is invalid: {error}"
                    ))
                })
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn candidate_replica_cursor_write(&self, cursor: &ReplicaCursor) -> Result<(), StorageError> {
        self.write_bootstrap(
            crate::keyspace::bootstrap::CANDIDATE_COPY_STATE_KEY,
            CopyState::Replicas.bytes(),
        )?;
        self.write_bootstrap(
            crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY,
            &cursor.encode(),
        )
    }

    fn candidate_replicas_read(
        &self,
        identity_key: &str,
    ) -> Result<Vec<CandidateReplica>, StorageError> {
        let budget = lsm::STEP;
        Ok(self
            .driver
            .keys(&mut |keys| keys.replicas_after(identity_key, budget))?
            .into_iter()
            .map(|(identity_key, replica)| CandidateReplica {
                identity_key,
                replica,
            })
            .collect())
    }

    fn candidate_origin_copy_complete(&self) -> Result<bool, StorageError> {
        Ok(self.candidate_copy_state_read()? == Some(CopyState::Complete))
    }

    fn candidate_origin_copy_cursor_read(&self) -> Result<OriginCursor, StorageError> {
        Ok(self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| {
                OriginCursor::decode(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate copy cursor is corrupt: {error}"
                    ))
                })
            })
            .transpose()?
            .unwrap_or_default())
    }
}

/// Whether an entry of `table`, keyed `rest` past the table's prefix, is one a candidate carries:
/// every entry of a carried table, but of `Counts` only a partition's upload count and its count
/// of rows a room's render stands on (its envelope count comes back with the envelopes its origin
/// records rebuild), and of `Meta` only
/// the identity state and its results' confirmation (the candidate writes its own schema).
fn carried(table: Table, rest: &[u8]) -> Result<bool, StorageError> {
    let name = |rest: &[u8]| -> Result<String, StorageError> {
        let mut fields = Fields::new(rest, 0);
        fields.ordinal()?;
        fields.text()
    };
    Ok(match table {
        Table::Counts => {
            let name = name(rest)?;
            name == Count::Uploads.name() || name == Count::Standing.name()
        }
        Table::Meta => {
            let name = name(rest)?;
            name == IDENTITY_STATE_META || name == crate::keyspace::results::CONFIRMED_META
        }
        _ => true,
    })
}
