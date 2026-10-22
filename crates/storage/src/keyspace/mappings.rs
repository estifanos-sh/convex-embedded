//! Id mappings between local and hosted ids: `[IdMappings][identity][table][local id]` → the
//! hosted id, state and times, and the head of the row the store adopted from the deployment
//! under it when it holds one (its projection), every hosted id held packed (`hosted`). A row's
//! head lives in its mapping, as it is found by hosted id and names the hosted id the mapping
//! holds; a mapping deleted takes its head with it. A hosted id a live mapping holds is indexed under
//! `[IdMappingsByConvex][identity][table][hosted id][local id]`, where at most one live mapping
//! names a hosted id: writing another replaces it. A deleted mapping's hosted id is indexed under
//! `[IdMappingsDeletedByConvex][identity][table][hosted id][creation time][local id]`, where
//! several may name one, the one created last ending its range.

use super::documents::{id_field, read_id};
use super::hosted::Hosted;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{IdMapping, IdMappingContent, RowHead};

/// A mapping record: the mapping, and the head encoded within it when the row has one.
fn decode(
    table: String,
    local_id: String,
    bytes: &[u8],
) -> Result<(IdMapping, Option<&[u8]>), StorageError> {
    let mut values = Values::new(bytes);
    let convex_id = values.opt_packed()?;
    let mapping = match (values.flag()?, convex_id) {
        (true, convex_id) => IdMappingContent::Deleted { convex_id },
        (false, Some(convex_id)) => IdMappingContent::Mapped { convex_id },
        (false, None) => IdMappingContent::Local,
    };
    let mapping = IdMapping {
        table,
        local_id,
        mapping,
        created_time: values.int()?,
        updated_time: values.int()?,
    };
    Ok((mapping, values.opt_bytes()?))
}

fn encode(mapping: &IdMapping, head: Option<&[u8]>) -> Vec<u8> {
    Record::default()
        .opt_packed(mapping.convex_id())
        .flag(matches!(mapping.mapping, IdMappingContent::Deleted { .. }))
        .int(mapping.created_time)
        .int(mapping.updated_time)
        .opt_bytes(head)
        .into_bytes()
}

fn head_encode(head: &RowHead) -> Vec<u8> {
    Record::default()
        .text(&head.current_rev_id)
        .flag(head.held)
        .opt_packed(head.server_base.as_deref())
        .int(head.updated_time)
        .real(head.logical_clock)
        .into_bytes()
}

fn head_decode(mapping: IdMapping, bytes: &[u8]) -> Result<RowHead, StorageError> {
    let server_document_id = mapping
        .convex_id()
        .map(str::to_owned)
        .ok_or_else(unmapped)?;
    let mut values = Values::new(bytes);
    Ok(RowHead {
        table: mapping.table,
        local_document_id: mapping.local_id,
        current_rev_id: values.text()?,
        server_document_id,
        held: values.flag()?,
        server_base: values.opt_packed()?,
        updated_time: values.int()?,
        logical_clock: values.real()?,
    })
}

#[cold]
#[inline(never)]
fn unmapped() -> StorageError {
    StorageError::Decode {
        expected: "the hosted id a projected row maps to",
        index: 0,
        got: "no mapping".to_owned(),
    }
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
        let mut key = self
            .tabled(space, identity, &mapping.table)?
            .packed(convex_id);
        if space == Table::IdMappingsDeletedByConvex {
            key = key.int(mapping.created_time);
        }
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
            .map(|bytes| {
                decode(table.to_owned(), local_id.to_owned(), &bytes).map(|(held, _)| held)
            })
            .transpose()
    }

    /// The mapping record of `table`'s row `local_id`, as stored.
    fn mapping_record(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let key = self.mapping_key(identity, table, local_id)?;
        self.read(key.as_bytes())
    }

    /// Writes `mapping`, keeping the head the row's mapping held. A live mapping takes its hosted
    /// id from every other mapping that held it live, which leaves with its head.
    pub(crate) fn id_mapping_write(
        &mut self,
        identity: &str,
        mapping: &IdMapping,
    ) -> Result<(), StorageError> {
        let record = self.mapping_record(identity, &mapping.table, &mapping.local_id)?;
        let mut head = None;
        if let Some(bytes) = &record {
            let (stored, kept) = decode(mapping.table.clone(), mapping.local_id.clone(), bytes)?;
            if let Some(entry) = self.mapping_index_key(identity, &stored)? {
                self.delete(entry);
            }
            head = kept;
        }
        if let IdMappingContent::Mapped { convex_id } = &mapping.mapping {
            for held in
                self.id_mappings_by_convex(identity, &mapping.table, convex_id, usize::MAX)?
            {
                if held.local_id != mapping.local_id {
                    self.id_mapping_delete(identity, &held.table, &held.local_id)?;
                }
            }
        }
        let key = self
            .mapping_key(identity, &mapping.table, &mapping.local_id)?
            .into_bytes();
        self.write(key, encode(mapping, head));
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

    /// The head of `table`'s row `local_document_id`, kept in its mapping.
    pub(crate) fn projection_read(
        &mut self,
        identity: &str,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let Some(bytes) = self.mapping_record(identity, table, local_document_id)? else {
            return Ok(None);
        };
        let (mapping, head) = decode(table.to_owned(), local_document_id.to_owned(), &bytes)?;
        head.map(|head| head_decode(mapping, head)).transpose()
    }

    /// Writes a row's head into its mapping, which names the hosted id it reads back with.
    pub(crate) fn projection_write(
        &mut self,
        identity: &str,
        head: &RowHead,
    ) -> Result<(), StorageError> {
        let key = self.mapping_key(identity, &head.table, &head.local_document_id)?;
        let bytes = self.read(key.as_bytes())?.ok_or_else(unmapped)?;
        let (mapping, _) = decode(head.table.clone(), head.local_document_id.clone(), &bytes)?;
        self.write(key.into_bytes(), encode(&mapping, Some(&head_encode(head))));
        Ok(())
    }

    /// Deletes a row's head from its mapping; answers whether it held one.
    pub(crate) fn projection_delete(
        &mut self,
        identity: &str,
        table: &str,
        local_document_id: &str,
    ) -> Result<bool, StorageError> {
        let key = self.mapping_key(identity, table, local_document_id)?;
        let Some(bytes) = self.read(key.as_bytes())? else {
            return Ok(false);
        };
        let (mapping, head) = decode(table.to_owned(), local_document_id.to_owned(), &bytes)?;
        if head.is_none() {
            return Ok(false);
        }
        self.write(key.into_bytes(), encode(&mapping, None));
        Ok(true)
    }

    /// The head of the row the live mapping of hosted id `server_document_id` names.
    pub(crate) fn projection_by_server(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let Some(local_id) =
            self.id_mapping_by_convex_local(identity, table, server_document_id)?
        else {
            return Ok(None);
        };
        self.projection_read(identity, table, &local_id)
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

    /// Up to `limit` of the live mappings of `table` that name hosted id `convex_id`.
    fn id_mappings_by_convex(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
        limit: usize,
    ) -> Result<Vec<IdMapping>, StorageError> {
        let prefix = self
            .tabled(Table::IdMappingsByConvex, identity, table)?
            .packed(convex_id);
        let mut local_ids = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            limit,
            &mut |mut fields, _| {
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

    /// The local id of the live mapping that names hosted id `convex_id`, read from its index
    /// entry alone.
    fn id_mapping_by_convex_local(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let prefix = self
            .tabled(Table::IdMappingsByConvex, identity, table)?
            .packed(convex_id);
        let mut local_id = None;
        self.range(&prefix, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
            local_id = Some(read_id(&mut fields, table)?);
            Ok(false)
        })?;
        Ok(local_id)
    }

    /// The live mapping that names hosted id `convex_id`.
    pub(crate) fn id_mapping_by_convex(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        Ok(self
            .id_mappings_by_convex(identity, table, convex_id, 1)?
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
