use crate::store::views::id::HOSTED_TABLE_META;
use crate::types::LocalDocumentId;

use std::collections::hash_map::Entry;

use super::{
    AuthoritativeRow, EmbeddedStore, FxHashMap, IdMapping, IdMappingContent, Ident, StorageError,
    Txn,
};

impl EmbeddedStore {
    pub(super) fn validate_id_mapping_table(&self, table: &str) -> Result<(), StorageError> {
        if matches!(table, "_storage" | "_scheduled_functions") {
            return Ok(());
        }
        self.replicated_def(table).map(|_| ())
    }
}

impl Txn<'_> {
    pub(super) fn id_write(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_write(&identity, mapping))
    }

    /// Keeps the length of `table`'s hosted ids as the row the deployment answered at snapshot
    /// `at` shows them. Every id of one table incarnation has its number's length, and a row the
    /// deployment holds at a snapshot belongs to the incarnation live then, so the row seen at the
    /// latest snapshot names the current one; a row of an earlier snapshot (an older page staged
    /// late) never replaces it, and a reference, which may outlive the incarnation it names, is
    /// never counted.
    pub(super) fn hosted_length_note(
        &self,
        table: &str,
        length: usize,
        at: f64,
    ) -> Result<(), StorageError> {
        if !at.is_finite() {
            return Ok(());
        }
        let key = format!("{HOSTED_TABLE_META}{table}");
        let held = self
            .read_meta(&key)?
            .and_then(|bytes| <[u8; 12]>::try_from(bytes.as_slice()).ok())
            .map(|bytes| {
                let mut seen = [0; 8];
                seen.copy_from_slice(&bytes[4..]);
                f64::from_le_bytes(seen)
            });
        if held.is_none_or(|held| at > held) {
            let length = u32::try_from(length).unwrap_or(u32::MAX);
            let mut bytes = [0; 12];
            bytes[..4].copy_from_slice(&length.to_le_bytes());
            bytes[4..].copy_from_slice(&at.to_le_bytes());
            self.write_meta(&key, &bytes)?;
        }
        Ok(())
    }

    /// `hosted_length_note` for each table `records` name, once: the row answered at the latest
    /// snapshot, the first of them on a tie, as noting each row in turn would leave it.
    pub(super) fn hosted_lengths_note(
        &self,
        records: &[std::borrow::Cow<'_, AuthoritativeRow>],
    ) -> Result<(), StorageError> {
        let mut newest: FxHashMap<&str, (usize, f64)> = FxHashMap::default();
        for record in records {
            let Some(at) = record.logical_clock.filter(|at| at.is_finite()) else {
                continue;
            };
            let length = record.server_document_id.len();
            match newest.entry(record.table.as_str()) {
                Entry::Occupied(mut held) if at > held.get().1 => {
                    held.insert((length, at));
                }
                Entry::Vacant(held) => {
                    held.insert((length, at));
                }
                Entry::Occupied(_) => {}
            }
        }
        for (table, (length, at)) in newest {
            Ident::decode(table)?;
            self.hosted_length_note(table, length, at)?;
        }
        Ok(())
    }

    /// The length of the hosted ids `table`'s rows hold or will hold (`Hosted::length`).
    pub(super) fn hosted_length(&self, table: &str) -> Result<usize, StorageError> {
        if self.store().def(table)?.placement != super::TablePlacement::Replicated {
            return Ok(value::Limits::SHORTEST_ID);
        }
        let Some(held) = self.read_meta(&format!("{HOSTED_TABLE_META}{table}"))? else {
            return Ok(value::Limits::SHORTEST_ID);
        };
        let length = held
            .get(..4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .filter(|_| held.len() == 12)
            .ok_or_else(|| {
                StorageError::Invariant(format!("hosted id length of {table} is not 12 bytes"))
            })?;
        Ok(usize::try_from(u32::from_le_bytes(length)).unwrap_or(value::Limits::SHORTEST_ID))
    }

    pub(super) fn id_read(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_read(&identity, table, local_id))
    }
}

impl Txn<'_> {
    /// `record` with every id its table's validator types bound to this device's id for the row
    /// or file it names, or `None` when it names none to rewrite.
    pub(super) fn localize(
        &self,
        record: &mut std::borrow::Cow<'_, AuthoritativeRow>,
    ) -> Result<(), StorageError> {
        if record.row.is_none() {
            return Ok(());
        }
        let runtime = self.store().runtime(&record.table)?;
        let Some(walk) = runtime.walk.as_ref() else {
            return Ok(());
        };
        let now = record.received_time;
        let rewrite = |value: &mut value::Value| {
            walk.rewrite(value, &mut |tables, id| {
                self.local_for(tables, id, Alias::Record(now))
            })
        };
        match record {
            // An owned record is rewritten in place; a lent one is copied only when an id in it
            // changes.
            std::borrow::Cow::Owned(owned) => {
                if let Some(value) = owned.row.as_mut() {
                    rewrite(value)?;
                }
            }
            std::borrow::Cow::Borrowed(lent) => {
                let Some(mut value) = lent.row.clone() else {
                    return Ok(());
                };
                if rewrite(&mut value)? {
                    *record = std::borrow::Cow::Owned(lent.with_row(Some(value)));
                }
            }
        }
        Ok(())
    }

    /// Binds every id `table`'s validator types in `value` that names a mapped row or file to its
    /// hosted id, as a push names it; an id with no hosted mapping yet stays the device's.
    pub(super) fn hosted_bind(
        &self,
        table: &str,
        value: &mut value::Value,
    ) -> Result<bool, StorageError> {
        let runtime = self.store().runtime(table)?;
        let Some(walk) = runtime.walk.as_ref() else {
            return Ok(false);
        };
        walk.rewrite(value, &mut |tables, id| {
            for table in tables {
                if LocalDocumentId::decode(table, id).is_none() {
                    continue;
                }
                if let Some(mapping) = self.id_read(table, id)? {
                    return Ok(mapping.convex_id().map(str::to_owned));
                }
            }
            Ok(None)
        })
    }

    /// The local id a hosted `id` in one of `tables` names: the row or file it resolves to
    /// (`id_hosted`), else its stable alias, which the row adopts when it arrives; `alias`
    /// decides whether that alias is recorded as its mapping, never which id is chosen. An id two
    /// tables could hold and neither maps is left as it came: a hosted id does not name its table.
    pub(super) fn local_for(
        &self,
        tables: &[String],
        id: &str,
        alias: Alias,
    ) -> Result<Option<String>, StorageError> {
        if !hosted(id) {
            return Ok(None);
        }
        let mut named = None;
        let mut candidates = 0;
        for table in tables {
            let scheduled = table == "_scheduled_functions";
            if !scheduled && table != "_storage" && self.store().replicated_def(table).is_err() {
                continue;
            }
            if let Some(mapping) = self.id_hosted(table, id)? {
                return Ok(Some(mapping.local_id));
            }
            // A job is named locally only by the settlement of the record that scheduled it: an
            // alias would name no job the device holds.
            if scheduled {
                continue;
            }
            candidates += 1;
            named = Some(table);
        }
        let Some(table) = named.filter(|_| candidates == 1) else {
            return Ok(None);
        };
        let local = super::remote::remote_doc_id_encode(table, id);
        if let Alias::Record(now) = alias {
            let mapping = IdMapping {
                table: table.clone(),
                local_id: local.clone(),
                mapping: IdMappingContent::Mapped {
                    convex_id: id.to_owned(),
                },
                created_time: now,
                updated_time: now,
            };
            self.id_write(&mapping)?;
        }
        Ok(Some(local))
    }

    /// The mapping hosted id `convex_id` of `table` resolves to, the one rule every hosted-to-local
    /// read follows: its live mapping, else the deleted one created last.
    pub(super) fn id_hosted(
        &self,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        let identity = self.identity_key.read();
        Ok(self
            .driver
            .keys(&mut |keys| keys.id_mapping_hosted(&identity, table, convex_id))?
            .filter(|mapping| {
                LocalDocumentId::decode(table, &mapping.local_id).is_some()
                    && mapping.local_id != convex_id
            }))
    }
}

/// Whether `local_for` records the alias it answers for an unmapped hosted id: a pull records
/// it, so the row adopts it when it arrives; a read derives it and writes nothing.
#[derive(Clone, Copy)]
pub(super) enum Alias {
    Record(i64),
    Derive,
}

/// Whether `id` has the shape of a hosted Convex id: base32 text of a table number, sixteen
/// random bytes and a checksum. A local id always holds a `|`.
fn hosted(id: &str) -> bool {
    (28..=40).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte.is_ascii_lowercase())
}
