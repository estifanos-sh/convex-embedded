use super::{origin_hash, origin_key, OriginKind, RowHead, StorageError, Txn, ORIGIN_FLAGS_NONE};
use crate::push::{Image, Push, Runtime, Unset};
use crate::types::{Origin, OriginRecord};
use value::{Object, Value};

impl Txn<'_> {
    pub(super) fn origin_write(
        &self,
        kind: OriginKind,
        record_key: &[u8],
        payload: Vec<u8>,
    ) -> Result<(), StorageError> {
        self.origin_write_for_identity(&self.identity_key.read(), kind, record_key, payload)
    }

    pub(super) fn origin_write_for_identity(
        &self,
        identity_key: &str,
        kind: OriginKind,
        record_key: &[u8],
        payload: Vec<u8>,
    ) -> Result<(), StorageError> {
        self.origin_write_for_generation_identity(
            self.driver.generation(),
            identity_key,
            kind,
            record_key,
            payload,
        )
    }

    pub(super) fn origin_write_for_generation_identity(
        &self,
        generation: i64,
        identity_key: &str,
        kind: OriginKind,
        record_key: &[u8],
        payload: Vec<u8>,
    ) -> Result<(), StorageError> {
        let kind = kind as i64;
        let payload_hash = origin_hash(identity_key, kind, record_key, ORIGIN_FLAGS_NONE, &payload);
        self.origin_record_write(
            generation,
            &OriginRecord {
                identity_key: identity_key.to_owned(),
                kind,
                record_key: record_key.to_vec(),
                flags: ORIGIN_FLAGS_NONE,
                payload,
                payload_hash,
            },
        )
    }

    #[inline(never)]
    pub(super) fn origin_record_write(
        &self,
        generation: i64,
        record: &OriginRecord,
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            keys.origin_write(generation, record)?;
            Ok(())
        })
    }

    pub(super) fn origin_delete(
        &self,
        kind: OriginKind,
        record_key: &[u8],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.origin_delete(keys.generation, &identity, kind as i64, record_key)?;
            Ok(())
        })
    }

    pub(super) fn origin_record_put(
        &self,
        record_key: &[u8],
        origin: &Origin,
    ) -> Result<(), StorageError> {
        self.origin_write(origin.kind(), record_key, origin.encode())
    }

    pub(super) fn origin_remote_projection_write(
        &self,
        head: &RowHead,
        row: Option<&value::Value>,
    ) -> Result<(), StorageError> {
        self.origin_remote_projection_payload_write(head, Origin::projection_payload(head, row))
    }

    /// Keeps the row the deployment accepted for `head`'s row, made into `payload` before the
    /// row moved, while a pending local write stands on the row; once none does, the documents
    /// hold that row and the record goes.
    pub(super) fn origin_remote_projection_payload_write(
        &self,
        head: &RowHead,
        payload: Vec<u8>,
    ) -> Result<(), StorageError> {
        let key = origin_key(&[head.table.as_bytes(), head.local_document_id.as_bytes()]);
        if self.row_has_pending_edit(&head.table, &head.local_document_id)? {
            self.origin_write(OriginKind::RemoteProjection, &key, payload)
        } else {
            self.origin_delete(OriginKind::RemoteProjection, &key)
        }
    }

    /// Before a local write first stands on synced row `local_id` of `table`, keeps the row the
    /// documents hold, which is the one the deployment last accepted.
    pub(super) fn origin_base_capture(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        if self.row_has_pending_edit(table, local_id)? {
            return Ok(());
        }
        let Some(head) = self.remote_doc_read(table, local_id)? else {
            return Ok(());
        };
        let table_runtime = self.store().runtime(table)?;
        let row = self
            .documents(&table_runtime, |documents| documents.read(local_id))?
            .map(|doc| {
                table_runtime.layout.data.object(
                    &head.server_document_id,
                    doc.creation_time(),
                    doc.data(),
                    &[],
                )
            })
            .transpose()?;
        self.origin_write(
            OriginKind::RemoteProjection,
            &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            Origin::projection_payload_encoded(&head, row.as_ref().map(|(row, _)| row.as_slice())),
        )
    }

    /// Forgets the accepted row of `table`'s row `local_id` once no pending write stands on it.
    pub(super) fn origin_base_forget(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        self.origin_delete(
            OriginKind::RemoteProjection,
            &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
        )
    }

    /// The row the documents hold for a synced row no pending write stands on, as the deployment
    /// delivered it: its plain fields, its creation time and the deployment's id.
    fn documents_accepted_row(&self, head: &RowHead) -> Result<Option<value::Value>, StorageError> {
        let table = self.store().runtime(&head.table)?;
        let Some(doc) =
            self.documents(&table, |documents| documents.read(&head.local_document_id))?
        else {
            return Ok(None);
        };
        let mut fields = table.layout.data.decode(doc.data())?;
        fields.insert(
            "_id".to_owned(),
            value::Value::String(head.server_document_id.clone()),
        );
        fields.insert(
            "_creationTime".to_owned(),
            value::Value::Float64(doc.creation_time()),
        );
        Ok(Some(value::Value::Object(fields)))
    }

    /// The row the server last accepted for `table`'s row `local_id`: the one its origin record
    /// keeps while a pending write stands on the row, else the one the documents hold.
    pub(super) fn origin_accepted_row(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::RemoteProjection as i64,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            )
        })?;
        drop(identity);
        if let Some(record) = record {
            return match Origin::decode(record.kind, &record.payload)? {
                Origin::RemoteProjection { row, .. } => Ok(row),
                _ => Ok(None),
            };
        }
        match self.remote_doc_read(table, local_id)? {
            Some(head) => self.documents_accepted_row(&head),
            None => Ok(None),
        }
    }

    /// Holds `push` as the store keeps it: its runtime once among the partition's queued runtimes,
    /// and each image as what its write changed against its row's queued base, the row's image in
    /// the first push the store held for it, which a row no held push names takes from this one.
    /// Each push counts once on its runtime and each image once on its base.
    pub(super) fn queued_hold(&self, push: &mut Push) -> Result<(), StorageError> {
        let mut runtimes =
            self.queued_runtimes(self.driver.generation(), &self.identity_key.read())?;
        let at = runtimes
            .iter()
            .position(|(runtime, uses)| *uses > 0 && *runtime == push.runtime)
            .or_else(|| runtimes.iter().position(|(_, uses)| *uses == 0))
            .unwrap_or(runtimes.len());
        let runtime = std::mem::replace(
            &mut push.runtime,
            Runtime {
                schema_hash: String::new(),
                module_graph_hash: String::new(),
                contract_id: String::new(),
            },
        );
        match runtimes.get_mut(at) {
            Some((held, uses)) => {
                *held = runtime;
                *uses = uses.saturating_add(1);
            }
            None => runtimes.push((runtime, 1)),
        }
        push.runtime_at = u32::try_from(at).map_err(|_| unheld())?;
        self.origin_record_put(&[], &Origin::QueuedRuntimes(runtimes))?;
        let mut unset = Vec::new();
        for (at, image) in push.after_images.iter_mut().enumerate() {
            let Image::Value {
                table,
                row_id,
                value,
                ..
            } = image
            else {
                continue;
            };
            let key = origin_key(&[table.as_bytes(), row_id.as_bytes()]);
            let whole = std::mem::replace(value, Value::Object(Object::new()));
            let uses = match self.queued_base_read(&key)? {
                None if matches!(whole, Value::Object(_)) => {
                    self.origin_record_put(&key, &Origin::QueuedBase(whole))?;
                    0
                }
                None => return Err(unheld()),
                Some((base, uses)) => {
                    let (changed, absent) = changed(&base, whole)?;
                    *value = Value::Object(changed);
                    if !absent.is_empty() {
                        unset.push(Unset {
                            image: u32::try_from(at).map_err(|_| unheld())?,
                            fields: absent,
                        });
                    }
                    uses
                }
            };
            self.origin_record_put(&key, &Origin::QueuedBaseUses(uses.saturating_add(1)))?;
        }
        push.unset = unset;
        Ok(())
    }

    /// Lets `push` go from its runtime and each of its images from its row's queued base, and each
    /// with its last.
    pub(super) fn queued_release(&self, push: &Push) -> Result<(), StorageError> {
        let mut runtimes =
            self.queued_runtimes(self.driver.generation(), &self.identity_key.read())?;
        if let Some((_, uses)) = usize::try_from(push.runtime_at)
            .ok()
            .and_then(|at| runtimes.get_mut(at))
        {
            *uses = uses.saturating_sub(1);
        }
        if runtimes.iter().all(|(_, uses)| *uses == 0) {
            self.origin_delete(OriginKind::QueuedRuntimes, &[])?;
        } else {
            self.origin_record_put(&[], &Origin::QueuedRuntimes(runtimes))?;
        }
        for image in &push.after_images {
            let Image::Value { table, row_id, .. } = image else {
                continue;
            };
            let key = origin_key(&[table.as_bytes(), row_id.as_bytes()]);
            let uses = self.queued_base_uses(&key)?;
            if uses > 1 {
                self.origin_record_put(&key, &Origin::QueuedBaseUses(uses.saturating_sub(1)))?;
            } else {
                self.origin_delete(OriginKind::QueuedBase, &key)?;
                self.origin_delete(OriginKind::QueuedBaseUses, &key)?;
            }
        }
        Ok(())
    }

    /// Rebuilds `push`, as `identity`'s partition of `generation` holds it, whole: its runtime's
    /// strings, and each image its row's queued base with what its write changed.
    pub(super) fn queued_read(
        &self,
        generation: i64,
        identity: &str,
        push: &mut Push,
    ) -> Result<(), StorageError> {
        push.runtime = usize::try_from(push.runtime_at)
            .ok()
            .and_then(|at| {
                self.queued_runtimes(generation, identity)
                    .map(|mut runtimes| (at < runtimes.len()).then(|| runtimes.swap_remove(at).0))
                    .transpose()
            })
            .transpose()?
            .ok_or_else(unheld)?;
        let mut unset = std::mem::take(&mut push.unset).into_iter().peekable();
        for (at, image) in push.after_images.iter_mut().enumerate() {
            let Image::Value {
                table,
                row_id,
                value,
                ..
            } = image
            else {
                continue;
            };
            let key = origin_key(&[table.as_bytes(), row_id.as_bytes()]);
            let record = self.driver.keys(&mut |keys| {
                keys.origin_read(generation, identity, OriginKind::QueuedBase as i64, &key)
            })?;
            let Some(Origin::QueuedBase(Value::Object(mut whole))) = record
                .map(|record| Origin::decode(record.kind, &record.payload))
                .transpose()?
            else {
                return Err(unheld());
            };
            if let Some(absent) = unset.next_if(|unset| usize::try_from(unset.image) == Ok(at)) {
                for field in &absent.fields {
                    whole.remove(field);
                }
            }
            let Value::Object(changed) = std::mem::replace(value, Value::Null) else {
                return Err(unheld());
            };
            for (field, changed) in changed {
                whole.insert(field, changed);
            }
            *value = Value::Object(whole);
        }
        Ok(())
    }

    /// `identity`'s queued runtimes in `generation`, each with how many pushes name it.
    fn queued_runtimes(
        &self,
        generation: i64,
        identity: &str,
    ) -> Result<Vec<(Runtime, i64)>, StorageError> {
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(generation, identity, OriginKind::QueuedRuntimes as i64, &[])
        })?;
        match record
            .map(|record| Origin::decode(record.kind, &record.payload))
            .transpose()?
        {
            None => Ok(Vec::new()),
            Some(Origin::QueuedRuntimes(runtimes)) => Ok(runtimes),
            Some(_) => Err(unheld()),
        }
    }

    /// The queued base of the row `key` names in the active partition, with how many images
    /// stand on it.
    fn queued_base_read(&self, key: &[u8]) -> Result<Option<(Object, i64)>, StorageError> {
        let uses = self.queued_base_uses(key)?;
        if uses == 0 {
            return Ok(None);
        }
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::QueuedBase as i64,
                key,
            )
        })?;
        drop(identity);
        match record
            .map(|record| Origin::decode(record.kind, &record.payload))
            .transpose()?
        {
            Some(Origin::QueuedBase(Value::Object(base))) => Ok(Some((base, uses))),
            _ => Err(unheld()),
        }
    }

    /// How many images stand on the queued base of the row `key` names in the active partition.
    fn queued_base_uses(&self, key: &[u8]) -> Result<i64, StorageError> {
        let identity = self.identity_key.read();
        let record = self.driver.keys(&mut |keys| {
            keys.origin_read(
                keys.generation,
                &identity,
                OriginKind::QueuedBaseUses as i64,
                key,
            )
        })?;
        drop(identity);
        match record
            .map(|record| Origin::decode(record.kind, &record.payload))
            .transpose()?
        {
            None => Ok(0),
            Some(Origin::QueuedBaseUses(uses)) => Ok(uses),
            Some(_) => Err(unheld()),
        }
    }
}

/// What `whole` holds that differs from `base`, and the fields `base` holds that `whole` lacks:
/// both objects, their fields in name order, so one pass compares them.
fn changed(base: &Object, whole: Value) -> Result<(Object, Vec<String>), StorageError> {
    let Value::Object(whole) = whole else {
        return Err(unheld());
    };
    let absent = base
        .keys()
        .filter(|field| !whole.contains_key(field))
        .map(str::to_owned)
        .collect();
    let mut changed = Object::new();
    for (field, value) in whole {
        if base.get(&field) != Some(&value) {
            changed.insert(field, value);
        }
    }
    Ok((changed, absent))
}

#[cold]
#[inline(never)]
fn unheld() -> StorageError {
    StorageError::IncompatibleStore("a queued push names what the queue does not hold".to_owned())
}
