use crate::keyspace::bootstrap::MaterializeState;
use crate::keyspace::documents::Stored;
use crate::keyspace::record::{Record, Values};
use crate::push::Image;
use crate::store::{
    DocWrite, FxHashSet, MigrationStep, OriginCursor, OriginRecord, REVISIONS, RowChangeOp,
    RowHead, StorageError, TablePlacement, Txn, devices_own, millis, push_decode, record_mutation,
};
use crate::types::{CommitSource, Origin, WriteBatch};
use std::borrow::Cow;
use value::Value;

type DevicePage = (String, String, Vec<Stored>, crate::data::Data);

impl Txn<'_> {
    pub(crate) fn materialize_candidate_step(
        &self,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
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
        let cursor = self
            .bootstrap_read(crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY)?
            .map(|bytes| {
                OriginCursor::decode(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate materialization cursor is corrupt: {error}"
                    ))
                })
            })
            .transpose()?
            .unwrap_or_default();
        let page = self.origin_page_read(generation, &cursor, usize::MAX)?;
        if page.is_empty() {
            self.atomic(|| {
                self.write_bootstrap(
                    crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
                    MaterializeState::Documents.bytes(),
                )?;
                self.bootstrap_delete(crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY)
            })?;
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        }
        let Some(last) = page.last() else {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        };
        let next = last.cursor();
        let encoded = next.encode();
        self.atomic(|| {
            for record in &page {
                self.materialize_checked_origin_record(generation, record)?;
            }
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
                MaterializeState::Started.bytes(),
            )?;
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY,
                &encoded,
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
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

    fn materialize_checked_origin_record(
        &self,
        generation: i64,
        record: &OriginRecord,
    ) -> Result<(), StorageError> {
        let origin = Origin::decode(record.kind, &record.payload)?;
        let previous_identity = self.identity_key.read();
        self.identity_key.write(record.identity_key.as_str().into());
        let materialized = self.materialize_origin_record(generation, record, origin);
        self.identity_key.write(previous_identity);
        materialized
    }

    fn materialize_origin_record(
        &self,
        generation: i64,
        record: &OriginRecord,
        origin: Origin,
    ) -> Result<(), StorageError> {
        match origin {
            Origin::PushEnvelope(envelope) => {
                self.materialize_push_envelope(generation, record, &envelope)
            }
            Origin::PushCut(envelope) => self.materialize_push_cut(record, &envelope),
            Origin::QueuedBase(_)
            | Origin::Removed { .. }
            | Origin::Unmade
            | Origin::QueuedRuntimes(_)
            | Origin::PushAuthor(_)
            | Origin::PushReads(_)
            | Origin::PushShown(_)
            | Origin::PushFrames(_)
            | Origin::PushRooms(_)
            | Origin::PushWritten(_)
            | Origin::PushSealed(_)
            | Origin::PushAllocated(_)
            | Origin::PushSeals(_)
            | Origin::PushForwarded(_)
            | Origin::PushLaid(_)
            | Origin::PushReplayed(_)
            | Origin::RemoteProjection { head: None, .. } => Ok(()),
            Origin::RemoteProjection {
                head: Some(head),
                row,
                applied,
                ..
            } => self.materialize_remote_projection(&head, applied.or(row)),
            Origin::Threshold(_) | Origin::Marker => Err(StorageError::IncompatibleStore(
                "candidate queue policy metadata reached materialization".to_owned(),
            )),
        }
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
        if table.def.placement == TablePlacement::Replicated
            && !own
            && !self.document_carried(table_name, &row.id)?
        {
            return Ok(());
        }
        self.rows_write(
            &mut WriteBatch {
                doc_writes: vec![DocWrite {
                    table: table_name.to_owned(),
                    id: row.id.clone(),
                    data: Cow::Owned(Value::Object(fields).encode()),
                    creation_time: row.doc.creation_time(),
                    insert: false,
                }],
                ..WriteBatch::default()
            },
            CommitSource::Remote,
        )?;
        Ok(())
    }

    fn document_carried(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        if self.read_dirty_head(table, id)?.is_some() {
            return Ok(false);
        }
        let accepted = self
            .origin_projection(table, id)?
            .is_some_and(|projection| projection.head.is_some());
        Ok(!accepted && self.remote_doc_read(table, id)?.is_some())
    }

    /// docs/spec/storage/migration.md, Policy
    fn materialize_push_cut(
        &self,
        record: &OriginRecord,
        envelope: &[u8],
    ) -> Result<(), StorageError> {
        let push = push_decode(record_mutation(record)?, envelope)?;
        self.commit_seq_note(push.commit_seq);
        self.header_write(
            &record.identity_key,
            push.commit_seq,
            &push.mutation_id,
            (0, push.counter),
        )
    }

    fn materialize_push_envelope(
        &self,
        generation: i64,
        record: &OriginRecord,
        envelope: &[u8],
    ) -> Result<(), StorageError> {
        let mut push = push_decode(record_mutation(record)?, envelope)?;
        self.queued_read(generation, &record.identity_key, &mut push)?;
        let commit_seq = push.commit_seq;
        self.commit_seq_note(commit_seq);
        let local_inserts = push
            .inserts
            .iter()
            .map(|insert| insert.local_id.as_str())
            .collect::<FxHashSet<_>>();
        let source = self.documents_source()?;
        for after_image in &push.after_images {
            let (Image::Value {
                table: table_name,
                row_id: document_id,
                ..
            }
            | Image::Deleted {
                table: table_name,
                row_id: document_id,
            }) = after_image;
            let table = match self.store().runtime(table_name) {
                Ok(table) => table,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            if table.def.placement != TablePlacement::Replicated {
                continue;
            }
            // docs/spec/storage/outbox.md, Hidden; docs/spec/sync/auth/partitions.yaml, Clear
            let shown = self.sourced(source, &mut || {
                self.read_dirty_head(table_name, document_id)
            })?;
            if shown.is_none() {
                continue;
            }
            let op = match after_image {
                Image::Value {
                    value,
                    creation_time,
                    ..
                } => {
                    if !matches!(value, Value::Object(_)) {
                        return Err(StorageError::corrupt(
                            "a push's after-image",
                            "no object".to_owned(),
                        ));
                    }
                    let data = value.encode();
                    if table.layout.data.fits(&data).is_err() {
                        continue;
                    }
                    self.rows_write(
                        &mut WriteBatch {
                            doc_writes: vec![DocWrite {
                                table: table_name.clone(),
                                id: document_id.clone(),
                                data: Cow::Owned(data),
                                creation_time: *creation_time,
                                insert: false,
                            }],
                            ..WriteBatch::default()
                        },
                        CommitSource::Remote,
                    )?;
                    RowChangeOp::Write
                }
                Image::Deleted { .. } => RowChangeOp::Delete,
            };
            self.write_dirty_head(
                (table_name, document_id),
                op,
                commit_seq,
                millis(push.mutation_time),
                local_inserts.contains(document_id.as_str()),
            )?;
        }
        self.header_write(
            &record.identity_key,
            commit_seq,
            &push.mutation_id,
            (0, push.counter),
        )
    }

    fn materialize_remote_projection(
        &self,
        head: &RowHead,
        row: Option<value::Value>,
    ) -> Result<(), StorageError> {
        let definition = self.store().replicated_def(&head.table)?;
        self.store().runtime(&head.table)?;
        if self
            .read_dirty_head(&head.table, &head.local_document_id)?
            .is_none()
            && let Some(row) = row
        {
            let write = DocWrite::encoded(
                &definition,
                &head.local_document_id,
                std::borrow::Cow::Owned(row.encode()),
                head.updated_time,
            )?;
            self.rows_write(
                &mut WriteBatch {
                    doc_writes: vec![write],
                    ..WriteBatch::default()
                },
                CommitSource::Remote,
            )?;
        }
        self.remote_doc_write(head)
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
