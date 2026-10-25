use crate::keyspace::bootstrap::MaterializeState;
use crate::keyspace::documents::Stored;
use crate::keyspace::record::{Record, Values};
use crate::push::Image;
use crate::store::{
    json_decode, millis, origin_disposition_decode, origin_hash, origin_key, push_decode,
    record_mutation, DocWrite, FxHashSet, MigrationStep, OriginCursor, OriginKind, OriginRecord,
    RowChangeOp, RowHead, RowKey, StorageError, TablePlacement, Txn, ORIGIN_FLAG_DISCARDED,
    ORIGIN_FLAG_QUARANTINED, REMOTE_PUSH_ENVELOPE_PREFIX,
};
use crate::types::Origin;
use value::Value;

/// A page of a source generation's device documents: its table, identity, rows, and the codec
/// the generation wrote them under.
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
                })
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
        let next = OriginCursor {
            identity_key: last.identity_key.clone(),
            kind: last.kind,
            record_key: last.record_key.clone(),
        };
        let encoded = next.encode();
        self.atomic(|| {
            for record in &page {
                self.materialize_checked_origin_record(generation, record)?;
            }
            self.write_bootstrap(
                crate::keyspace::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY,
                MaterializeState::Running.bytes(),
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
        // A page ends at what one maintenance step moves, so a step that carries large payloads
        // (a blob's record, a retained result) costs what any bounded step does.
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
        let expected = origin_hash(
            &record.identity_key,
            record.kind,
            &record.record_key,
            record.flags,
            &record.payload,
        );
        if expected != record.payload_hash {
            return Err(StorageError::IncompatibleStore(
                "originated record checksum mismatch; candidate was not activated".to_owned(),
            ));
        }
        if record.flags & (ORIGIN_FLAG_QUARANTINED | ORIGIN_FLAG_DISCARDED) != 0 {
            origin_disposition_decode(record)?;
            return Ok(());
        }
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
            Origin::QueuedBase(_) | Origin::QueuedRuntimes(_) => Ok(()),
            Origin::RemoteProjection { head, row } => {
                self.materialize_remote_projection(&head, row)
            }
            Origin::Threshold(_) | Origin::Marker => Err(StorageError::IncompatibleStore(
                "candidate queue policy metadata reached materialization".to_owned(),
            )),
        }
    }

    /// Copies one page of the source generation's documents into the candidate, table by table
    /// in name order (a table the candidate's schema drops keeps none of its rows), each row read under its codec and written under the candidate's; answers
    /// `done` once every table is copied. A row is kept once, in its generation's documents, so
    /// the source generation is its only copy: a device row's, and a synced row's no pending
    /// write stands on. A synced row's own origin records rebuilt it otherwise, and a row only a
    /// pending insert made, which its push carried, is not copied.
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

    /// The generation whose documents materialization copies.
    fn documents_source(&self) -> Result<i64, StorageError> {
        self.bootstrap_i64_read(crate::keyspace::bootstrap::CANDIDATE_SOURCE_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate has no source generation; the active store was preserved".to_owned(),
                )
            })
    }

    /// The next page of the source generation's documents past `cursor`, with their table and
    /// identity; `None` once no table has rows left.
    fn documents_page_read(
        &self,
        source: i64,
        cursor: Option<&DocumentCursor>,
    ) -> Result<Option<DevicePage>, StorageError> {
        let bound = self.driver.generation();
        self.driver.generation_write(source);
        let schema = self.stored_schema_manifest();
        self.driver.generation_write(bound);
        let schema = schema?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "the source generation has no stored schema manifest".to_owned(),
            )
        })?;
        let held = self.store().tables.lock();
        let mut tables: Vec<&str> = schema
            .tables
            .iter()
            .map(|table| table.name.as_str())
            .filter(|table| held.contains_key(*table))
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
            let page = self
                .driver
                .keys(&mut |keys| keys.documents_rows(source, table, after, budget))?;
            if let Some((identity, rows)) = page {
                let def = schema.tables.iter().find(|def| def.name == table);
                let data = match def {
                    Some(def) => crate::data::Data::of(
                        def,
                        def.document
                            .as_ref()
                            .map(value::Encoded::value)
                            .transpose()
                            .map_err(|refusal| {
                                StorageError::Invariant(format!("a held validator: {refusal}"))
                            })?
                            .as_ref(),
                    ),
                    None => crate::data::Data::default(),
                };
                return Ok(Some((table.to_owned(), identity, rows, data)));
            }
        }
        Ok(None)
    }

    /// Copies a source document, read under the codec of the generation that wrote it, unless
    /// it is a synced row's whose pending write the candidate rebuilt from its origin records, or
    /// a row only a pending insert made.
    fn materialize_document(
        &self,
        table_name: &str,
        source: &crate::data::Data,
        row: &Stored,
    ) -> Result<(), StorageError> {
        let table = self.store().runtime(table_name)?;
        if table.def.placement == TablePlacement::Replicated
            && !self.document_carried(table_name, &row.id)?
        {
            return Ok(());
        }
        let fields = source.decode(row.doc.data())?;
        let doc = table.layout.data.doc(
            &Value::Object(fields).encode(),
            row.doc.creation_time(),
            &table.merged,
        )?;
        // The partition's entries were dropped as materialization entered it, so the write,
        // which skips entries whose keys it leaves unchanged, may not write them: they are
        // written again once the row holds the document, whose search terms they derive.
        let held = doc.clone();
        self.doc_put(&table, &row.id, doc, false)?;
        self.texts_documents(&table, &mut |documents, texts| {
            documents.index(&row.id, &held, texts)
        })
    }

    /// Whether the candidate takes a synced row's document from the source: the row is the
    /// deployment's (it has a head) and no pending write stands on it, whose envelope or accepted
    /// row the candidate's origin records hold.
    fn document_carried(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        if self.read_dirty_head(table, id)?.is_some() {
            return Ok(false);
        }
        let identity = self.identity_key.read();
        let accepted = self.driver.keys(&mut |keys| {
            keys.origin_hash_read(
                keys.generation,
                &identity,
                OriginKind::RemoteProjection as i64,
                &origin_key(&[table.as_bytes(), id.as_bytes()]),
            )
        })?;
        drop(identity);
        Ok(accepted.is_none() && self.remote_doc_read(table, id)?.is_some())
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
            let Some(table) = self.store().tables.lock().get(table_name).cloned() else {
                continue;
            };
            if table.def.placement != TablePlacement::Replicated {
                continue;
            }
            let op = match after_image {
                Image::Value {
                    value,
                    creation_time,
                    ..
                } => {
                    if !matches!(value, Value::Object(_)) {
                        return Err(json_decode("push after-image value"));
                    }
                    // An after-image whose indexed column holds what no index can is not kept.
                    let Ok(doc) =
                        table
                            .layout
                            .data
                            .doc(&value.encode(), *creation_time, &table.merged)
                    else {
                        continue;
                    };
                    self.doc_put(&table, document_id, doc, false)?;
                    RowChangeOp::Write
                }
                Image::Deleted { .. } => RowChangeOp::Delete,
            };
            self.write_dirty_head(
                &RowKey {
                    table: table_name.clone(),
                    document_id: document_id.clone(),
                },
                op,
                commit_seq,
                millis(push.mutation_time),
                push.mutation_time,
                local_inserts.contains(document_id.as_str()),
            )?;
        }
        self.fields_bases_hold(&push.mutation_id, &push.bases)?;
        self.watermark_write_for_identity(
            &record.identity_key,
            &format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{}", push.mutation_id),
            commit_seq,
            0,
        )
    }

    fn materialize_remote_projection(
        &self,
        head: &RowHead,
        row: Option<value::Value>,
    ) -> Result<(), StorageError> {
        let definition = self.store().replicated_def(&head.table)?;
        let table = self.store().runtime(&head.table)?;
        if self
            .read_dirty_head(&head.table, &head.local_document_id)?
            .is_none()
        {
            if let Some(row) = row {
                let write = DocWrite::listed(
                    &definition,
                    &head.local_document_id,
                    crate::data::Data::fields(row)?,
                    head.updated_time,
                );
                self.doc_write(&write, &table, false)?;
            }
        }
        self.remote_doc_write(head)
    }
}

/// Where the document copy resumes: the table and identity partition it is in, and the key of the
/// last document it copied there.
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
