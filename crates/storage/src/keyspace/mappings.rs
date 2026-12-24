//! docs/spec/storage/layout.md, Mappings

use std::borrow::Cow;

use super::Keys;
use super::documents::{id_field, read_id};
use super::hosted::Hosted;
use super::key::Key;
use super::record::{Record, Values, packed_corrupt};
use super::table::Table;
use crate::error::StorageError;
use crate::types::{Birth, IdMap, IdMappingContent, RowHead};

const LOCAL: i64 = 0;
const MAPPED: i64 = 1;
const DELETED: i64 = 2;
const DELETED_HOSTED: i64 = 3;
const OWN: i64 = 4;
const OWN_DELETED: i64 = 5;
const HELD: i64 = 6;
const PLACED: i64 = 7;

enum Found<'a> {
    Mapped(Stored<'a>),
    Held(String),
}

struct Stored<'a> {
    mapping: IdMappingContent,
    created_time: i64,
    updated_time: i64,
    head: Option<&'a [u8]>,
}

impl Stored<'_> {
    fn named(self, table: &str, local_id: &str) -> IdMap {
        IdMap {
            table: table.to_owned(),
            local_id: local_id.to_owned(),
            mapping: self.mapping,
            created_time: self.created_time,
            updated_time: self.updated_time,
        }
    }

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
        PLACED => IdMappingContent::Placed {
            convex_id: values.packed()?,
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
    Ok(Found::Mapped(Stored {
        mapping,
        created_time,
        updated_time: created_time.wrapping_add(values.int()?),
        head: values.opt_bytes()?,
    }))
}

type Held<'c> = (Cow<'c, str>, Vec<u8>);

type Mapped<'b> = (IdMap, Option<&'b [u8]>);

fn own(mapping: &IdMap) -> bool {
    mapping.convex_id() == Some(mapping.local_id.as_str())
}

fn encode(mapping: &IdMap, head: Option<&[u8]>) -> Vec<u8> {
    record(
        &mapping.mapping,
        &mapping.local_id,
        mapping.created_time,
        mapping.updated_time,
        head,
    )
}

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
        (IdMappingContent::Placed { convex_id }, _) => {
            Record::default().int(PLACED).packed(convex_id)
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
        .int(head.birth.byte())
        .opt_packed(head.server_base.as_deref())
        .int(head.updated_time)
        .int(head.logical_clock)
        .into_bytes()
}

/// docs/spec/storage/end.md, Corrupt
struct Head<'a> {
    current_rev_id: &'a str,
    held: bool,
    birth: Birth,
    server_base: Option<&'a [u8]>,
    updated_time: i64,
    logical_clock: i64,
}

impl<'a> Head<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        Ok(Self {
            current_rev_id: values.text_ref()?,
            held: values.flag()?,
            birth: Birth::decode(values.int()?)?,
            server_base: values.opt_packed_ref()?,
            updated_time: values.int()?,
            logical_clock: values.int()?,
        })
    }
}

fn head_decode(mapping: IdMap, bytes: &[u8]) -> Result<RowHead, StorageError> {
    let server_document_id = mapping.mapping.into_convex_id().ok_or_else(unmapped)?;
    let head = Head::read(bytes)?;
    Ok(RowHead {
        table: mapping.table,
        local_document_id: mapping.local_id,
        current_rev_id: head.current_rev_id.to_owned(),
        server_document_id,
        held: head.held,
        birth: head.birth,
        server_base: head
            .server_base
            .map(|base| Hosted::uncolumn(base).ok_or_else(packed_corrupt))
            .transpose()?,
        updated_time: head.updated_time,
        logical_clock: head.logical_clock,
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unstated() -> StorageError {
    StorageError::corrupt("a mapping's state", "an unknown state".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unmapped() -> StorageError {
    StorageError::corrupt(
        "the hosted id a projected row maps to",
        "no mapping".to_owned(),
    )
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

    fn deleted_key(
        &self,
        identity: &str,
        mapping: &IdMap,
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

    fn unfind(&mut self, identity: &str, mapping: &IdMap) -> Result<(), StorageError> {
        if let Some(entry) = self.deleted_key(identity, mapping)? {
            self.delete(entry);
            return Ok(());
        }
        let Some(convex_id) = mapping.mapping.hosted() else {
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

    pub(crate) fn id_mapping_internal(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<[u8; 16]>, StorageError> {
        Ok(self
            .id_mapping_read(identity, table, local_id)?
            .and_then(|mapping| mapping.mapping.hosted().and_then(Hosted::decode))
            .map(|hosted| hosted.internal))
    }

    pub(crate) fn id_mapping_read(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMap>, StorageError> {
        self.stored(identity, table, local_id, |stored| {
            stored.named(table, local_id)
        })
    }

    /// docs/spec/sync/pages.yaml, Adopt
    pub(crate) fn id_mapping_created(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<(IdMappingContent, i64)>, StorageError> {
        self.stored(identity, table, local_id, |stored| {
            (stored.mapping, stored.created_time)
        })
    }

    pub(crate) fn id_mapping_content(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMappingContent>, StorageError> {
        self.stored(identity, table, local_id, |stored| stored.mapping)
    }

    fn stored<T>(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
        take: impl FnOnce(Stored<'_>) -> T,
    ) -> Result<Option<T>, StorageError> {
        let key = self.mapping_key(identity, table, local_id)?;
        Ok(self
            .decoded(key, |bytes| {
                Ok(match decode(local_id, bytes)? {
                    Found::Mapped(stored) => Some(take(stored)),
                    Found::Held(_) => None,
                })
            })?
            .flatten())
    }

    fn mapping_record(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let key = self.mapping_key(identity, table, id)?;
        self.read(key)
    }

    fn by_hosted<'c>(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &'c str,
    ) -> Result<Option<Held<'c>>, StorageError> {
        #[cfg(feature = "counters")]
        crate::HOSTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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

    fn projected(
        table: &str,
        local_id: &str,
        bytes: &[u8],
    ) -> Result<Option<(IdMap, Option<RowHead>)>, StorageError> {
        Self::mapped(table, local_id, bytes)?
            .map(|(mapping, head)| {
                let head = head
                    .map(|head| head_decode(mapping.clone(), head))
                    .transpose()?;
                Ok((mapping, head))
            })
            .transpose()
    }

    fn mapped<'b>(
        table: &str,
        local_id: &str,
        bytes: &'b [u8],
    ) -> Result<Option<Mapped<'b>>, StorageError> {
        Ok(match decode(local_id, bytes)? {
            Found::Mapped(stored) => {
                let head = stored.head;
                Some((stored.named(table, local_id), head))
            }
            Found::Held(_) => None,
        })
    }

    pub(crate) fn id_mapping_write(
        &mut self,
        identity: &str,
        mapping: &IdMap,
    ) -> Result<(), StorageError> {
        let record = self.mapping_record(identity, &mapping.table, &mapping.local_id)?;
        let mut head = None;
        let mut placed = None;
        if let Some(bytes) = &record
            && let Some((stored, kept)) = Self::mapped(&mapping.table, &mapping.local_id, bytes)?
        {
            // docs/spec/storage/ids.md, Settled
            if let (
                IdMappingContent::Placed { convex_id: held },
                IdMappingContent::Mapped { convex_id },
            ) = (&stored.mapping, &mapping.mapping)
                && held == convex_id
            {
                placed = Some(IdMap {
                    mapping: IdMappingContent::Placed {
                        convex_id: convex_id.clone(),
                    },
                    ..mapping.clone()
                });
            }
            self.unfind(identity, &stored)?;
            head = kept;
        }
        let mapping = placed.as_ref().unwrap_or(mapping);
        if let Some(convex_id) = mapping.mapping.hosted() {
            let holder = if own(mapping) {
                match record.as_deref() {
                    Some(bytes) => match decode(convex_id, bytes)? {
                        Found::Held(local_id) => Some(local_id),
                        Found::Mapped(..) => None,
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
            self.held_file(identity, mapping, convex_id)?;
        }
        self.mapping_file(identity, mapping, head)?;
        if let Some(entry) = self.deleted_key(identity, mapping)? {
            self.write(entry, Vec::new());
        }
        Ok(())
    }

    fn held_file(
        &mut self,
        identity: &str,
        mapping: &IdMap,
        convex_id: &str,
    ) -> Result<(), StorageError> {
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
        Ok(())
    }

    fn mapping_file(
        &mut self,
        identity: &str,
        mapping: &IdMap,
        head: Option<&[u8]>,
    ) -> Result<(), StorageError> {
        let key = self
            .mapping_key(identity, &mapping.table, &mapping.local_id)?
            .into_bytes();
        #[cfg(feature = "counters")]
        crate::FILED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.write(key, encode(mapping, head));
        Ok(())
    }

    /// docs/spec/storage/ids.md, Minted, First
    pub(crate) fn id_mapping_fresh(
        &mut self,
        identity: &str,
        mapping: &IdMap,
        landed: Option<&RowHead>,
    ) -> Result<(), StorageError> {
        if let Some(convex_id) = mapping.mapping.hosted() {
            self.held_file(identity, mapping, convex_id)?;
        }
        self.mapping_file(identity, mapping, landed.map(head_encode).as_deref())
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
        let own = IdMap {
            local_id: hosted.to_owned(),
            ..mapping
        };
        let key = self.mapping_key(identity, table, hosted)?.into_bytes();
        self.write(key, encode(&own, kept));
        self.lineage_write(identity, table, hosted, minted)?;
        Ok(true)
    }

    pub(crate) fn projection_read(
        &mut self,
        identity: &str,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let key = self.mapping_key(identity, table, local_document_id)?;
        Ok(self
            .decoded(key, |bytes| match decode(local_document_id, bytes)? {
                Found::Mapped(stored) => match stored.head {
                    Some(head) => {
                        head_decode(stored.named(table, local_document_id), head).map(Some)
                    }
                    None => Ok(None),
                },
                Found::Held(_) => Ok(None),
            })?
            .flatten())
    }

    /// docs/spec/storage/ids.md, First
    pub(crate) fn id_mapping_projected(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<(IdMap, Option<RowHead>)>, StorageError> {
        match self.mapping_record(identity, table, local_id)? {
            Some(bytes) => Self::projected(table, local_id, &bytes),
            None => Ok(None),
        }
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    pub(crate) fn projection_hosted(
        &mut self,
        identity: &str,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let key = self.mapping_key(identity, table, local_document_id)?;
        Ok(self
            .decoded(key, |bytes| match decode(local_document_id, bytes)? {
                Found::Mapped(Stored {
                    mapping,
                    head: Some(head),
                    ..
                }) => {
                    let hosted = mapping.into_convex_id().ok_or_else(unmapped)?;
                    Head::read(head)?;
                    Ok(Some(hosted))
                }
                Found::Mapped(_) | Found::Held(_) => Ok(None),
            })?
            .flatten())
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub(crate) fn projection_unclock(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<bool, StorageError> {
        let key = self.mapping_key(identity, table, local_id)?;
        let record = self
            .decoded(key, |bytes| {
                Ok(match decode(local_id, bytes)? {
                    Found::Mapped(stored) => stored.head.map(|head| {
                        let revision = Values::new(head).text_ref().unwrap_or_default();
                        let clipped = Record::default().text(revision).into_bytes();
                        stored.encode(local_id, Some(&clipped))
                    }),
                    Found::Held(_) => None,
                })
            })?
            .flatten();
        let Some(record) = record else {
            return Ok(false);
        };
        let key = self.mapping_key(identity, table, local_id)?;
        self.write(key, record);
        Ok(true)
    }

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
                    Found::Mapped(stored) => {
                        Some(stored.encode(local_id, Some(&head_encode(head))))
                    }
                    Found::Held(_) => None,
                })
            })?
            .flatten()
            .ok_or_else(unmapped)?;
        let key = self.mapping_key(identity, &head.table, local_id)?;
        #[cfg(feature = "counters")]
        crate::FILED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.write(key, record);
        Ok(())
    }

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
                    Found::Mapped(stored) if stored.head.is_some() => {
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
            Some((mapping, Some(head))) if mapping.mapping.hosted().is_some() => {
                head_decode(mapping, head).map(Some)
            }
            _ => Ok(None),
        }
    }

    pub(crate) fn id_mappings_page(
        &mut self,
        identity: &str,
        table: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<IdMap>, StorageError> {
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
                if let Found::Mapped(stored) = decode(&local_id, bytes)? {
                    out.push(stored.named(table, &local_id));
                }
                Ok(out.len() < limit)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn id_mapping_by_convex(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<IdMap>, StorageError> {
        let Some((local_id, bytes)) = self.by_hosted(identity, table, convex_id)? else {
            return Ok(None);
        };
        Ok(Self::mapped(table, &local_id, &bytes)?
            .map(|(mapping, _)| mapping)
            .filter(|mapping| mapping.mapping.hosted().is_some()))
    }

    pub(crate) fn id_mapping_hosted(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<IdMap>, StorageError> {
        Ok(self.id_mapping_found(identity, table, convex_id, false)?.0)
    }

    /// docs/spec/storage/ids.md, First
    pub(crate) fn id_mapping_headed(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
    ) -> Result<(Option<IdMap>, Option<RowHead>), StorageError> {
        self.id_mapping_found(identity, table, convex_id, true)
    }

    fn id_mapping_found(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
        headed: bool,
    ) -> Result<(Option<IdMap>, Option<RowHead>), StorageError> {
        let (found, head) = match self.by_hosted(identity, table, convex_id)? {
            Some((local_id, bytes)) if headed => Self::projected(table, &local_id, &bytes)?.unzip(),
            Some((local_id, bytes)) => (
                Self::mapped(table, &local_id, &bytes)?.map(|(mapping, _)| mapping),
                None,
            ),
            None => (None, None),
        };
        let head = head.flatten();
        if found
            .as_ref()
            .is_some_and(|found| found.mapping.hosted().is_some())
        {
            return Ok((found, head));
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
            (Some(own), Some(indexed)) if indexed.created_time > own.created_time => {
                (Some(indexed), None)
            }
            (Some(own), _) => (Some(own), head),
            (None, indexed) => (indexed, None),
        })
    }
}
