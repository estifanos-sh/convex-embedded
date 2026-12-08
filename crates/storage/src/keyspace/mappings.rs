//! Id mappings between local and hosted ids, each under the id it is found by,
//! `[IdMappings][identity][table][id]`, the id as a document key holds it (`id_field`):
//!
//! - a row's or file's mapping, under its local id: its state, the hosted id it maps to and its
//!   times (its update time as the time since its creation), and the head of the row the store adopted from the deployment under it when it holds
//!   one (its projection), every hosted id held packed (`hosted`). A row's head lives in its
//!   mapping, as it is found by hosted id and names the hosted id the mapping holds; a mapping
//!   deleted takes its head with it. A row the store files under its hosted id is its own
//!   mapping, whose state says so and which holds no second copy of the id.
//! - under a hosted id a live mapping of another local id holds, the local id that holds it, so
//!   every hosted id finds its live mapping by one key. At most one live mapping names a hosted id:
//!   writing another replaces it, the row's own mapping too.
//!
//! A deleted mapping's hosted id, other than a row's own, is indexed under
//! `[IdMappingsDeletedByConvex][identity][table][hosted id][creation time][local id]`, where
//! several may name one, the one created last ending its range.

use std::borrow::Cow;

use super::Keys;
use super::documents::{id_field, read_id};
use super::hosted::Hosted;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::{IdMapping, IdMappingContent, RowHead};

/// A record's state, its first column. A mapping of a row filed under its hosted id holds that id
/// as its key alone; a record `HELD` names the local id whose live mapping holds its key's hosted
/// id.
const LOCAL: i64 = 0;
const MAPPED: i64 = 1;
const DELETED: i64 = 2;
const DELETED_HOSTED: i64 = 3;
const OWN: i64 = 4;
const OWN_DELETED: i64 = 5;
const HELD: i64 = 6;

/// What a record under an id holds.
enum Found<'a> {
    /// The mapping of the id.
    Mapping(Stored<'a>),
    /// The local id whose live mapping holds the id, a hosted one.
    Held(String),
}

/// A mapping as its record holds it, read in place: all but the table and id it is kept under.
struct Stored<'a> {
    mapping: IdMappingContent,
    created_time: i64,
    updated_time: i64,
    /// The head's bytes, when the mapping holds one.
    head: Option<&'a [u8]>,
}

impl Stored<'_> {
    /// The mapping, kept under `table`'s id `local_id`.
    fn named(self, table: &str, local_id: &str) -> IdMapping {
        IdMapping {
            table: table.to_owned(),
            local_id: local_id.to_owned(),
            mapping: self.mapping,
            created_time: self.created_time,
            updated_time: self.updated_time,
        }
    }

    /// The record of the mapping, kept under the local id `local_id`, holding `head`.
    fn encode(&self, local_id: &str, head: Option<&[u8]>) -> Vec<u8> {
        record(
            &self.mapping,
            local_id,
            self.created_time,
            self.updated_time,
            head,
        )
    }
}

/// The record under the id `id`.
fn decode<'b>(id: &str, bytes: &'b [u8]) -> Result<Found<'b>, StorageError> {
    let mut values = Values::new(bytes);
    let mapping = match values.int()? {
        HELD => return Ok(Found::Held(values.text()?)),
        LOCAL => IdMappingContent::Local,
        MAPPED => IdMappingContent::Mapped {
            convex_id: values.packed()?,
        },
        DELETED => IdMappingContent::Deleted { convex_id: None },
        DELETED_HOSTED => IdMappingContent::Deleted {
            convex_id: Some(values.packed()?),
        },
        OWN => IdMappingContent::Mapped {
            convex_id: id.to_owned(),
        },
        OWN_DELETED => IdMappingContent::Deleted {
            convex_id: Some(id.to_owned()),
        },
        _ => return Err(unstated()),
    };
    let created_time = values.int()?;
    Ok(Found::Mapping(Stored {
        mapping,
        created_time,
        updated_time: created_time.wrapping_add(values.int()?),
        head: values.opt_bytes()?,
    }))
}

/// The local id a hosted id's mapping is kept under, and the record kept there.
type Held<'c> = (Cow<'c, str>, Vec<u8>);

/// A mapping, and its head's bytes when it holds one.
type Mapped<'b> = (IdMapping, Option<&'b [u8]>);

/// Whether `mapping` is of a row filed under the hosted id it holds.
fn own(mapping: &IdMapping) -> bool {
    mapping.convex_id() == Some(mapping.local_id.as_str())
}

fn encode(mapping: &IdMapping, head: Option<&[u8]>) -> Vec<u8> {
    record(
        &mapping.mapping,
        &mapping.local_id,
        mapping.created_time,
        mapping.updated_time,
        head,
    )
}

/// The record of the mapping `content`, kept under the local id `local_id`, holding `head`.
fn record(
    content: &IdMappingContent,
    local_id: &str,
    created_time: i64,
    updated_time: i64,
    head: Option<&[u8]>,
) -> Vec<u8> {
    let own = content.convex_id() == Some(local_id);
    let record = match (content, own) {
        (IdMappingContent::Local, _) => Record::default().int(LOCAL),
        (IdMappingContent::Mapped { .. }, true) => Record::default().int(OWN),
        (IdMappingContent::Deleted { .. }, true) => Record::default().int(OWN_DELETED),
        (IdMappingContent::Mapped { convex_id }, false) => {
            Record::default().int(MAPPED).packed(convex_id)
        }
        (IdMappingContent::Deleted { convex_id: None }, false) => Record::default().int(DELETED),
        (
            IdMappingContent::Deleted {
                convex_id: Some(convex_id),
            },
            false,
        ) => Record::default().int(DELETED_HOSTED).packed(convex_id),
    };
    record
        .int(created_time)
        .int(updated_time.wrapping_sub(created_time))
        .opt_bytes(head)
        .into_bytes()
}

fn head_encode(head: &RowHead) -> Vec<u8> {
    Record::default()
        .text(&head.current_rev_id)
        .flag(head.held)
        .opt_packed(head.server_base.as_deref())
        .int(head.updated_time)
        .int(head.logical_clock)
        .into_bytes()
}

fn head_decode(mapping: IdMapping, bytes: &[u8]) -> Result<RowHead, StorageError> {
    let server_document_id = mapping.mapping.into_convex_id().ok_or_else(unmapped)?;
    let mut values = Values::new(bytes);
    Ok(RowHead {
        table: mapping.table,
        local_document_id: mapping.local_id,
        current_rev_id: values.text()?,
        server_document_id,
        held: values.flag()?,
        server_base: values.opt_packed()?,
        updated_time: values.int()?,
        logical_clock: values.int()?,
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unstated() -> StorageError {
    StorageError::Decode {
        expected: "a mapping's state",
        index: 0,
        got: "an unknown state".to_owned(),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unmapped() -> StorageError {
    StorageError::Decode {
        expected: "the hosted id a projected row maps to",
        index: 0,
        got: "no mapping".to_owned(),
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

    /// The key of the index entry of a deleted mapping's hosted id, if it has one.
    fn deleted_key(
        &self,
        identity: &str,
        mapping: &IdMapping,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let IdMappingContent::Deleted {
            convex_id: Some(convex_id),
        } = &mapping.mapping
        else {
            return Ok(None);
        };
        if own(mapping) {
            return Ok(None);
        }
        let key = self
            .tabled(Table::IdMappingsDeletedByConvex, identity, &mapping.table)?
            .packed(convex_id)
            .int(mapping.created_time);
        Ok(Some(
            id_field(key, &mapping.table, &mapping.local_id).into_bytes(),
        ))
    }

    /// Drops what finds `mapping` by its hosted id: its deleted index entry, or the record under
    /// a hosted id it holds live.
    fn unfind(&mut self, identity: &str, mapping: &IdMapping) -> Result<(), StorageError> {
        if let Some(entry) = self.deleted_key(identity, mapping)? {
            self.delete(entry);
            return Ok(());
        }
        let IdMappingContent::Mapped { convex_id } = &mapping.mapping else {
            return Ok(());
        };
        if own(mapping) {
            return Ok(());
        }
        let key = self.mapping_key(identity, &mapping.table, convex_id)?;
        if let Some(bytes) = self.read(&key)?
            && matches!(decode(convex_id, &bytes)?, Found::Held(held) if held == mapping.local_id)
        {
            self.delete(key);
        }
        Ok(())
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
        Ok(self
            .decoded(key, |bytes| {
                Ok(match decode(local_id, bytes)? {
                    Found::Mapping(stored) => Some(stored.named(table, local_id)),
                    Found::Held(_) => None,
                })
            })?
            .flatten())
    }

    /// What the mapping of `table`'s row `local_id` maps to, read in place.
    pub(crate) fn id_mapping_content(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMappingContent>, StorageError> {
        let key = self.mapping_key(identity, table, local_id)?;
        Ok(self
            .decoded(key, |bytes| {
                Ok(match decode(local_id, bytes)? {
                    Found::Mapping(stored) => Some(stored.mapping),
                    Found::Held(_) => None,
                })
            })?
            .flatten())
    }

    /// The record under `table`'s id `id`, as stored.
    fn mapping_record(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let key = self.mapping_key(identity, table, id)?;
        self.read(key)
    }

    /// The record of the mapping hosted id `convex_id` names, with its local id: the row's own,
    /// live or deleted, or the live one the record under the hosted id names.
    fn by_hosted<'c>(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &'c str,
    ) -> Result<Option<Held<'c>>, StorageError> {
        let Some(bytes) = self.mapping_record(identity, table, convex_id)? else {
            return Ok(None);
        };
        let mut values = Values::new(&bytes);
        if values.int()? != HELD {
            return Ok(Some((Cow::Borrowed(convex_id), bytes)));
        }
        let local_id = values.text()?;
        Ok(self
            .mapping_record(identity, table, &local_id)?
            .map(|bytes| (Cow::Owned(local_id), bytes)))
    }

    /// The mapping a record under its local id holds, and its head's bytes; `None` for a record
    /// that names who holds a hosted id.
    fn mapped<'b>(
        table: &str,
        local_id: &str,
        bytes: &'b [u8],
    ) -> Result<Option<Mapped<'b>>, StorageError> {
        Ok(match decode(local_id, bytes)? {
            Found::Mapping(stored) => {
                let head = stored.head;
                Some((stored.named(table, local_id), head))
            }
            Found::Held(_) => None,
        })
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
        if let Some(bytes) = &record
            && let Some((stored, kept)) = Self::mapped(&mapping.table, &mapping.local_id, bytes)?
        {
            self.unfind(identity, &stored)?;
            head = kept;
        }
        if let IdMappingContent::Mapped { convex_id } = &mapping.mapping {
            // A row's own mapping is the record under its hosted id, which names any other that
            // holds it.
            let holder = if own(mapping) {
                match record.as_deref() {
                    Some(bytes) => match decode(convex_id, bytes)? {
                        Found::Held(local_id) => Some(local_id),
                        Found::Mapping(..) => None,
                    },
                    None => None,
                }
            } else {
                self.id_mapping_by_convex(identity, &mapping.table, convex_id)?
                    .map(|other| other.local_id)
                    .filter(|local_id| *local_id != mapping.local_id)
            };
            if let Some(local_id) = holder {
                self.id_mapping_delete(identity, &mapping.table, &local_id)?;
            }
            if !own(mapping) {
                let key = self.mapping_key(identity, &mapping.table, convex_id)?;
                self.write(
                    key,
                    Record::default()
                        .int(HELD)
                        .text(&mapping.local_id)
                        .into_bytes(),
                );
            }
        }
        let key = self
            .mapping_key(identity, &mapping.table, &mapping.local_id)?
            .into_bytes();
        self.write(key, encode(mapping, head));
        if let Some(entry) = self.deleted_key(identity, mapping)? {
            self.write(entry, Vec::new());
        }
        Ok(())
    }

    /// Writes the first mapping of a row whose id this commit minted, which no record holds
    /// (docs/spec/storage/ids.md, Minted).
    pub(crate) fn id_mapping_minted(
        &mut self,
        identity: &str,
        mapping: &IdMapping,
    ) -> Result<(), StorageError> {
        let key = self
            .mapping_key(identity, &mapping.table, &mapping.local_id)?
            .into_bytes();
        self.write(key, encode(mapping, None));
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
        self.unfind(identity, &held)?;
        let key = self.mapping_key(identity, table, local_id)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    /// Files the mapping of `table`'s row `minted`, which maps to `hosted`, under `hosted` as the
    /// row's own, keeping its head, with `minted` as its lineage; answers whether it held one.
    pub(crate) fn id_mapping_rekey(
        &mut self,
        identity: &str,
        table: &str,
        minted: &str,
        hosted: &str,
    ) -> Result<bool, StorageError> {
        let Some(bytes) = self.mapping_record(identity, table, minted)? else {
            return Ok(false);
        };
        let Some((mapping, kept)) = Self::mapped(table, minted, &bytes)? else {
            return Ok(false);
        };
        if mapping.convex_id() != Some(hosted) {
            return Ok(false);
        }
        self.unfind(identity, &mapping)?;
        let key = self.mapping_key(identity, table, minted)?.into_bytes();
        self.delete(key);
        let own = IdMapping {
            local_id: hosted.to_owned(),
            ..mapping
        };
        let key = self.mapping_key(identity, table, hosted)?.into_bytes();
        self.write(key, encode(&own, kept));
        self.lineage_write(identity, table, hosted, minted)?;
        Ok(true)
    }

    /// The head of `table`'s row `local_document_id`, kept in its mapping.
    pub(crate) fn projection_read(
        &mut self,
        identity: &str,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let key = self.mapping_key(identity, table, local_document_id)?;
        Ok(self
            .decoded(key, |bytes| match decode(local_document_id, bytes)? {
                Found::Mapping(stored) => match stored.head {
                    Some(head) => {
                        head_decode(stored.named(table, local_document_id), head).map(Some)
                    }
                    None => Ok(None),
                },
                Found::Held(_) => Ok(None),
            })?
            .flatten())
    }

    /// Writes a row's head into its mapping, which names the hosted id it reads back with.
    pub(crate) fn projection_write(
        &mut self,
        identity: &str,
        head: &RowHead,
    ) -> Result<(), StorageError> {
        let local_id = head.local_document_id.as_str();
        let key = self.mapping_key(identity, &head.table, local_id)?;
        let record = self
            .decoded(key, |bytes| {
                Ok(match decode(local_id, bytes)? {
                    Found::Mapping(stored) => {
                        Some(stored.encode(local_id, Some(&head_encode(head))))
                    }
                    Found::Held(_) => None,
                })
            })?
            .flatten()
            .ok_or_else(unmapped)?;
        let key = self.mapping_key(identity, &head.table, local_id)?;
        self.write(key, record);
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
        let record = self
            .decoded(key, |bytes| {
                Ok(match decode(local_document_id, bytes)? {
                    Found::Mapping(stored) if stored.head.is_some() => {
                        Some(stored.encode(local_document_id, None))
                    }
                    _ => None,
                })
            })?
            .flatten();
        let Some(record) = record else {
            return Ok(false);
        };
        let key = self.mapping_key(identity, table, local_document_id)?;
        self.write(key, record);
        Ok(true)
    }

    /// The head of the row the live mapping of hosted id `server_document_id` names.
    pub(crate) fn projection_by_server(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let Some((local_id, bytes)) = self.by_hosted(identity, table, server_document_id)? else {
            return Ok(None);
        };
        match Self::mapped(table, &local_id, &bytes)? {
            Some((mapping, Some(head)))
                if matches!(mapping.mapping, IdMappingContent::Mapped { .. }) =>
            {
                head_decode(mapping, head).map(Some)
            }
            _ => Ok(None),
        }
    }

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
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        self.range(
            prefix,
            after.as_deref(),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                let local_id = read_id(&mut fields, table)?;
                if let Found::Mapping(stored) = decode(&local_id, bytes)? {
                    out.push(stored.named(table, &local_id));
                }
                Ok(out.len() < limit)
            },
        )?;
        Ok(out)
    }

    /// The live mapping that names hosted id `convex_id`.
    pub(crate) fn id_mapping_by_convex(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        let Some((local_id, bytes)) = self.by_hosted(identity, table, convex_id)? else {
            return Ok(None);
        };
        Ok(Self::mapped(table, &local_id, &bytes)?
            .map(|(mapping, _)| mapping)
            .filter(|mapping| matches!(mapping.mapping, IdMappingContent::Mapped { .. })))
    }

    /// The mapping hosted id `convex_id` names: its live mapping, else the deleted one created
    /// last.
    pub(crate) fn id_mapping_hosted(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        let found = match self.by_hosted(identity, table, convex_id)? {
            Some((local_id, bytes)) => {
                Self::mapped(table, &local_id, &bytes)?.map(|(mapping, _)| mapping)
            }
            None => None,
        };
        if found
            .as_ref()
            .is_some_and(|found| matches!(found.mapping, IdMappingContent::Mapped { .. }))
        {
            return Ok(found);
        }
        let prefix = self
            .tabled(Table::IdMappingsDeletedByConvex, identity, table)?
            .packed(convex_id);
        let mut last = None;
        self.range(prefix, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            fields.int()?;
            last = Some(read_id(&mut fields, table)?);
            Ok(false)
        })?;
        let indexed = match last {
            Some(local_id) => self.id_mapping_read(identity, table, &local_id)?,
            None => None,
        };
        let own = found.filter(|found| found.convex_id() == Some(convex_id));
        Ok(match (own, indexed) {
            (Some(own), Some(indexed)) if indexed.created_time > own.created_time => Some(indexed),
            (Some(own), _) => Some(own),
            (None, indexed) => indexed,
        })
    }
}
