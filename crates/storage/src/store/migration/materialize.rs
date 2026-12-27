use crate::keyspace::bootstrap::MaterializeState;
use crate::keyspace::documents::Stored;
use crate::keyspace::names::Kind;
use crate::keyspace::record::{Record, Values};
use crate::store::writes::carried::{Candidate, unsealed};
use crate::store::{
    DocWrite, MigrationStep, OriginCursor, OriginRecord, REVISIONS, StorageError, TablePlacement,
    Txn, devices_own,
};
use crate::types::{Unreleased, WriteBatch};
use std::borrow::Cow;
use value::{DocId, Value};

type DevicePage = (String, String, Vec<Stored>, crate::data::Data);

impl Txn<'_> {
    pub(crate) fn materialize_candidate_step(&self) -> Result<MigrationStep, StorageError> {
        match self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY)?
            .as_deref()
            .and_then(MaterializeState::decode)
        {
            Some(MaterializeState::Complete) => {
                return Ok(MigrationStep {
                    done: true,
                    records: 0,
                });
            }
            Some(MaterializeState::Documents) => return self.materialize_documents_step(),
            _ => {}
        }
        self.atomic(|| self.materialize_write_step())
    }

    /// docs/spec/storage/migration.md, Carried
    fn materialize_write_step(&self) -> Result<MigrationStep, StorageError> {
        let after = self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY)?
            .map(|bytes| -> Result<(u64, u64), StorageError> {
                let mut values = Values::new(&bytes);
                let after = (values.int()?.cast_unsigned(), values.int()?.cast_unsigned());
                values.end()?;
                Ok(after)
            })
            .transpose()?;
        let Some((at, pending)) = self.writes().walk(after)? else {
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
                MaterializeState::Documents.bytes(),
            )?;
            self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY)?;
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        };
        // docs/spec/storage/migration.md, Carried
        let docs = match pending {
            Unreleased::Applied { docs, .. } => docs.into_vec(),
            Unreleased::Cut { envelope } => unsealed(&envelope)?.docs,
            Unreleased::Queued(_) | Unreleased::Refused { .. } => Vec::new(),
        };
        if !docs.is_empty() {
            let identity = self
                .driver
                .keys(&mut |keys| keys.named(Kind::Identity, at.0))?;
            let previous = self.identity_key.read();
            self.identity_key.write(identity.into());
            let written = docs.iter().try_for_each(|&doc| self.materialize_row(doc));
            self.identity_key.write(previous);
            written?;
        }
        let next = Record::default()
            .int(at.0.cast_signed())
            .int(at.1.cast_signed())
            .into_bytes();
        self.write_bootstrap(
            crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
            MaterializeState::Started.bytes(),
        )?;
        self.write_bootstrap(
            crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY,
            &next,
        )?;
        Ok(MigrationStep {
            done: false,
            records: 1,
        })
    }

    fn materialize_row(&self, doc: DocId) -> Result<(), StorageError> {
        let Candidate::Rebuilt { row, standing } = self.writes().candidate(doc)? else {
            return Ok(());
        };
        let (table, id) = self.driver.keys(&mut |keys| keys.doc_names(doc))?;
        let now_ms = self.store().clock.lock().reading.now_ms();
        if let Some(row) = row {
            self.adopt_accepted_row(&table, &id, Some(Value::Object(row)), now_ms, false)?;
        }
        if let Some(standing) = standing {
            self.write_dirty_head(
                (&table, &id),
                standing.op,
                i64::try_from(standing.seq)
                    .map_err(|_| StorageError::corrupt("a commit sequence", String::new()))?,
                crate::clock::millis(standing.time),
                standing.fresh,
            )?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(in crate::store) fn origin_page_read(
        &self,
        generation: i64,
        after: &OriginCursor,
        page_size: usize,
    ) -> Result<Vec<OriginRecord>, StorageError> {
        let bytes = lsm::STEP;
        self.driver.keys(&mut |keys| {
            keys.origin_page(
                generation,
                (&after.identity_key, after.kind, &after.record_key),
                page_size,
                bytes,
            )
        })
    }

    fn materialize_documents_step(&self) -> Result<MigrationStep, StorageError> {
        let source = self.documents_source()?;
        let cursor = self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY)?
            .map(|bytes| DocumentCursor::decode(&bytes))
            .transpose()?;
        let Some((table, identity, rows, data)) =
            self.documents_page_read(source, cursor.as_ref())?
        else {
            self.atomic(|| {
                self.write_bootstrap(
                    crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
                    MaterializeState::Complete.bytes(),
                )?;
                self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY)
            })?;
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        };
        let records = rows.len();
        let next = DocumentCursor {
            after: rows.last().map(|row| row.key.clone()),
            table: table.clone(),
            identity: identity.clone(),
        };
        self.atomic(|| {
            let previous_identity = self.identity_key.read();
            self.identity_key.write(identity.as_str().into());
            let written = rows
                .iter()
                .try_for_each(|row| self.materialize_document(&table, &data, row));
            self.identity_key.write(previous_identity);
            written?;
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY,
                &next.encode(),
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records,
        })
    }

    fn sourced<T>(
        &self,
        source: i64,
        read: &mut dyn FnMut() -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let bound = self.driver.generation();
        self.driver.generation_write(source);
        let answer = read();
        self.driver.generation_write(bound);
        answer
    }

    fn documents_source(&self) -> Result<i64, StorageError> {
        self.bootstrap_i64_read(crate::keyspace::bootstrap::CANDIDATE_SOURCE_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate has no source generation; the active store was preserved".to_owned(),
                )
            })
    }

    fn documents_page_read(
        &self,
        source: i64,
        cursor: Option<&DocumentCursor>,
    ) -> Result<Option<DevicePage>, StorageError> {
        let schema = self.sourced(source, &mut || self.stored_schema_manifest())?;
        let schema = schema.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "the source generation has no stored schema manifest".to_owned(),
            )
        })?;
        let held = self.store().tables.lock();
        let mut tables: Vec<&str> = schema
            .tables
            .iter()
            .map(|table| table.name.as_str())
            .filter(|table| held.def(table).is_some())
            .collect();
        drop(held);
        tables.sort_unstable();
        let budget = lsm::STEP;
        for table in tables {
            let after = match cursor {
                Some(cursor) if table < cursor.table.as_str() => continue,
                Some(cursor) if table == cursor.table => cursor.after.as_deref(),
                _ => None,
            };
            let def = schema.tables.iter().find(|def| def.name == table);
            let data = match def {
                Some(def) => crate::data::Data::of(def, def.validator()?.as_ref()),
                None => crate::data::Data::default(),
            };
            let page = self
                .driver
                .keys(&mut |keys| keys.documents_rows(source, table, after, budget, &data))?;
            if let Some((identity, rows)) = page {
                return Ok(Some((table.to_owned(), identity, rows, data)));
            }
        }
        Ok(None)
    }

    fn materialize_document(
        &self,
        table_name: &str,
        source: &crate::data::Data,
        row: &Stored,
    ) -> Result<(), StorageError> {
        let table = self.store().runtime(table_name)?;
        let fields = source.decode(row.doc.data())?;
        // docs/spec/mutations/revisions.yaml, Own; docs/spec/storage/migration.md, Carried
        let own = table_name == REVISIONS
            && (devices_own(fields.get("origin").and_then(Value::as_str))
                || self.read_dirty_head(table_name, &row.id)?.is_some());
        // docs/spec/storage/migration.md, Carried
        if table.def.placement == TablePlacement::Replicated
            && !own
            && table_name != REVISIONS
            && !matches!(
                self.writes()
                    .candidate(self.writes().doc(table_name, &row.id)?)?,
                Candidate::Shown
            )
        {
            return Ok(());
        }
        self.rows_write(&mut WriteBatch {
            doc_writes: vec![DocWrite {
                table: table_name.to_owned(),
                id: row.id.clone(),
                data: Cow::Owned(Value::Object(fields).encode()),
                creation_time: row.doc.creation_time(),
                insert: false,
            }],
            ..WriteBatch::default()
        })?;
        Ok(())
    }
}

pub(in crate::store) struct DocumentCursor {
    pub(in crate::store) table: String,
    pub(in crate::store) identity: String,
    pub(in crate::store) after: Option<Vec<u8>>,
}

impl DocumentCursor {
    pub(in crate::store) fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.table)
            .text(&self.identity)
            .opt_bytes(self.after.as_deref())
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let cursor = Self {
            table: values.text()?,
            identity: values.text()?,
            after: values.opt_bytes()?.map(<[u8]>::to_vec),
        };
        values.end()?;
        Ok(cursor)
    }
}
