//! Id mappings between local and hosted ids: `[IdMappings][identity][table][local id]` → the
//! hosted id, state and times, every hosted id held packed (`hosted`). A hosted id a live mapping holds is indexed under
//! `[IdMappingsByConvex][identity][table][hosted id][local id]`, where at most one live mapping
//! names a hosted id: writing another replaces it. A deleted mapping's hosted id is indexed under
//! `[IdMappingsDeletedByConvex]` the same way.

use super::documents::{id_field, read_id};
use super::hosted::Hosted;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{IdMapping, IdMappingContent};

fn decode(table: String, local_id: String, bytes: &[u8]) -> Result<IdMapping, StorageError> {
    let mut values = Values::new(bytes);
    let convex_id = values.opt_packed()?;
    let state = values.text()?;
    let mapping = IdMappingContent::decode(&state, convex_id).ok_or(StorageError::Decode {
        expected: "id mapping state",
        index: 3,
        got: state,
    })?;
    Ok(IdMapping {
        table,
        local_id,
        mapping,
        created_time: values.int()?,
        updated_time: values.int()?,
    })
}

/// The index a mapping's hosted id is kept in, if any.
fn index(mapping: &IdMapping) -> Option<(Table, &str)> {
    match &mapping.mapping {
        IdMappingContent::Local => None,
        IdMappingContent::Mapped { convex_id } => Some((Table::IdMappingsByConvex, convex_id)),
        IdMappingContent::Deleted { convex_id } => convex_id
            .as_deref()
            .map(|convex_id| (Table::IdMappingsDeletedByConvex, convex_id)),
    }
}

impl Keys<'_> {
    fn mapping_key(
        &self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Key, StorageError> {
        self.rowed(Table::IdMappings, identity, table, local_id)
    }

    fn mapping_index_key(
        &self,
        identity: &str,
        mapping: &IdMapping,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let Some((space, convex_id)) = index(mapping) else {
            return Ok(None);
        };
        let key = self
            .tabled(space, identity, &mapping.table)?
            .packed(convex_id)
            .int(mapping.created_time);
        Ok(Some(
            id_field(key, &mapping.table, &mapping.local_id).into_bytes(),
        ))
    }

    /// The internal id of the live hosted id `table`'s row `local_id` maps to, if any.
    pub(crate) fn id_mapping_internal(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<[u8; 16]>, StorageError> {
        Ok(self
            .id_mapping_read(identity, table, local_id)?
            .and_then(|mapping| match mapping.mapping {
                IdMappingContent::Mapped { convex_id } => Hosted::decode(&convex_id),
                _ => None,
            })
            .map(|hosted| hosted.internal))
    }

    pub(crate) fn id_mapping_read(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        let key = self.mapping_key(identity, table, local_id)?;
        self.read(key.as_bytes())?
            .map(|bytes| decode(table.to_owned(), local_id.to_owned(), &bytes))
            .transpose()
    }

    pub(crate) fn id_mapping_write(
        &mut self,
        identity: &str,
        mapping: &IdMapping,
    ) -> Result<(), StorageError> {
        self.id_mapping_delete(identity, &mapping.table, &mapping.local_id)?;
        if let IdMappingContent::Mapped { convex_id } = &mapping.mapping {
            for held in self.id_mappings_by_convex(
                identity,
                Table::IdMappingsByConvex,
                &mapping.table,
                convex_id,
                usize::MAX,
            )? {
                self.id_mapping_delete(identity, &held.table, &held.local_id)?;
            }
        }
        let key = self
            .mapping_key(identity, &mapping.table, &mapping.local_id)?
            .into_bytes();
        let record = Record::default()
            .opt_packed(mapping.convex_id())
            .text(mapping.mapping.as_str())
            .int(mapping.created_time)
            .int(mapping.updated_time);
        self.write(key, record.into_bytes());
        if let Some(entry) = self.mapping_index_key(identity, mapping)? {
            self.write(entry, Vec::new());
        }
        Ok(())
    }

    pub(crate) fn id_mapping_delete(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        let Some(held) = self.id_mapping_read(identity, table, local_id)? else {
            return Ok(());
        };
        if let Some(entry) = self.mapping_index_key(identity, &held)? {
            self.delete(entry);
        }
        let key = self.mapping_key(identity, table, local_id)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    /// `table`'s mappings by creation time and local id.
    /// Up to `limit` of `table`'s mappings past the local id `after`, by local id.
    pub(crate) fn id_mappings_page(
        &mut self,
        identity: &str,
        table: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<IdMapping>, StorageError> {
        let prefix = self.tabled(Table::IdMappings, identity, table)?;
        let after = after
            .map(|local_id| {
                self.mapping_key(identity, table, local_id)
                    .map(Key::into_bytes)
            })
            .transpose()?;
        let mut local_ids = Vec::new();
        self.range(
            &prefix,
            after.as_deref(),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, _| {
                local_ids.push(read_id(&mut fields, table)?);
                Ok(true)
            },
        )?;
        let mut out = Vec::with_capacity(local_ids.len());
        for local_id in local_ids {
            out.extend(self.id_mapping_read(identity, table, &local_id)?);
        }
        Ok(out)
    }

    /// Up to `limit` of `table`'s mappings an index under `prefix` names, in its order: each
    /// entry's last two fields are a creation time and a local id.
    fn id_mappings_indexed(
        &mut self,
        identity: &str,
        table: &str,
        prefix: &Key,
        limit: usize,
    ) -> Result<Vec<IdMapping>, StorageError> {
        let mut local_ids = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            limit,
            &mut |mut fields, _| {
                fields.int()?;
                local_ids.push(read_id(&mut fields, table)?);
                Ok(true)
            },
        )?;
        let mut out = Vec::with_capacity(local_ids.len());
        for local_id in local_ids {
            if let Some(mapping) = self.id_mapping_read(identity, table, &local_id)? {
                out.push(mapping);
            }
        }
        Ok(out)
    }

    fn id_mappings_by_convex(
        &mut self,
        identity: &str,
        space: Table,
        table: &str,
        convex_id: &str,
        limit: usize,
    ) -> Result<Vec<IdMapping>, StorageError> {
        let prefix = self.tabled(space, identity, table)?.packed(convex_id);
        self.id_mappings_indexed(identity, table, &prefix, limit)
    }

    /// The live mapping that names hosted id `convex_id`.
    pub(crate) fn id_mapping_by_convex(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        Ok(self
            .id_mappings_by_convex(identity, Table::IdMappingsByConvex, table, convex_id, 1)?
            .into_iter()
            .next())
    }

    /// The least hosted id a live mapping of `table` names, else a deleted one's.
    pub(crate) fn id_mapping_any(
        &mut self,
        identity: &str,
        table: &str,
    ) -> Result<Option<String>, StorageError> {
        for space in [Table::IdMappingsByConvex, Table::IdMappingsDeletedByConvex] {
            let prefix = self.tabled(space, identity, table)?;
            let mut found = None;
            self.range(&prefix, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
                found = Some(fields.packed()?);
                Ok(false)
            })?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// The mapping hosted id `convex_id` names: its live mapping, else the deleted one created
    /// last.
    pub(crate) fn id_mapping_hosted(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        if let Some(live) = self.id_mapping_by_convex(identity, table, convex_id)? {
            return Ok(Some(live));
        }
        let prefix = self
            .tabled(Table::IdMappingsDeletedByConvex, identity, table)?
            .packed(convex_id);
        let mut last = None;
        self.range(&prefix, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            fields.int()?;
            last = Some(read_id(&mut fields, table)?);
            Ok(false)
        })?;
        match last {
            Some(local_id) => self.id_mapping_read(identity, table, &local_id),
            None => Ok(None),
        }
    }
}
