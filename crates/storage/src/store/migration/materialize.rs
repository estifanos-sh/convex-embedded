use super::step::{At, Ran};
use crate::keyspace::documents::{Image, Put, PutIds, Stored};
use crate::keyspace::names::Kind;
use crate::keyspace::record::{Record, Values};
use crate::store::writes::carried::{Candidate, unsealed};
use crate::store::{REVISIONS, StorageError, TablePlacement, Txn, devices_own};
use crate::types::Unreleased;
use value::{DocId, Value};

type DevicePage = (String, String, Vec<Stored>, crate::data::Data);

fn walked(bytes: &[u8]) -> Result<(u64, u64), StorageError> {
    let mut values = Values::new(bytes);
    let after = (values.int()?.cast_unsigned(), values.int()?.cast_unsigned());
    values.end()?;
    Ok(after)
}

impl Txn<'_> {
    /// docs/spec/storage/migration.md, Carried
    pub(super) fn materialize_writes(&self, unit: &At<'_>) -> Result<Ran, StorageError> {
        let after = unit.cursor.map(walked).transpose()?;
        let Some((at, pending)) = self.writes().walk(after)? else {
            return Ok(Ran {
                cursor: None,
                records: 0,
            });
        };
        // docs/spec/storage/migration.md, Carried
        let docs = match pending {
            Unreleased::Applied { docs, .. } => docs.into_vec(),
            Unreleased::Cut { envelope } => unsealed(&envelope)?.docs,
            Unreleased::Queued(_) | Unreleased::Refused { .. } => Vec::new(),
        };
        let identity = self
            .driver
            .keys(&mut |keys| keys.named(Kind::Identity, at.0))?;
        self.as_identity(&identity, &mut || {
            docs.iter().try_for_each(|&doc| self.materialize_row(doc))
        })?;
        let next = Record::default()
            .int(at.0.cast_signed())
            .int(at.1.cast_signed())
            .into_bytes();
        Ok(Ran {
            cursor: Some(next),
            records: 1,
        })
    }

    pub(super) fn materialize_documents(&self, unit: &At<'_>) -> Result<Ran, StorageError> {
        let cursor = unit.cursor.map(DocumentCursor::decode).transpose()?;
        let page = self.documents_page_read(unit.source, cursor.as_ref())?;
        let Some((table, identity, rows, data)) = page else {
            return Ok(Ran {
                cursor: None,
                records: 0,
            });
        };
        self.as_identity(&identity, &mut || {
            rows.iter()
                .try_for_each(|row| self.materialize_document(&table, &data, row))
        })?;
        let records = rows.len();
        let next = DocumentCursor {
            after: rows.last().map(|row| row.key.clone()),
            table,
            identity,
        };
        Ok(Ran {
            cursor: Some(next.encode()),
            records,
        })
    }

    fn as_identity(
        &self,
        identity: &str,
        run: &mut dyn FnMut() -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let previous = self.identity_key.read();
        self.identity_key.write(identity.into());
        let ran = run();
        self.identity_key.write(previous);
        ran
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

    fn documents_page_read(
        &self,
        source: i64,
        cursor: Option<&DocumentCursor>,
    ) -> Result<Option<DevicePage>, StorageError> {
        let schema = self
            .under(source, &mut || self.stored_schema_manifest())?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "the source generation has no stored schema manifest".to_owned(),
                )
            })?;
        let held = self.store().tables.lock();
        let mut defs: Vec<_> = schema
            .tables
            .iter()
            .filter(|def| cursor.is_none_or(|cursor| def.name >= cursor.table))
            .filter(|def| held.def(&def.name).is_some())
            .collect();
        drop(held);
        defs.sort_unstable_by(|left, right| left.name.cmp(&right.name));
        for def in defs {
            let after = cursor
                .filter(|cursor| cursor.table == def.name)
                .and_then(|cursor| cursor.after.as_deref());
            let data = crate::data::Data::of(def, def.validator()?.as_ref());
            let page = self.driver.keys(&mut |keys| {
                keys.documents_rows(source, &def.name, after, lsm::STEP, &data)
            })?;
            if let Some((identity, rows)) = page {
                return Ok(Some((def.name.clone(), identity, rows, data)));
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
            && (devices_own(fields.get("revId").and_then(Value::as_str))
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
        let image = Image::Put(Put {
            data: &Value::Object(fields).encode(),
            creation_time: row.doc.creation_time(),
            binding: &PutIds::default(),
        });
        self.commit((table_name, &row.id), image, &mut self.changed.borrow_mut())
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
