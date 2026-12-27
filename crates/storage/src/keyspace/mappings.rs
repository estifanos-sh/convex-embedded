//! docs/spec/storage/layout.md, Mappings

use std::borrow::Cow;

use super::Keys;
use super::documents::{id_field, read_id};
use super::hosted::Hosted;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::{IdMap, IdMappingContent};

const LOCAL: i64 = 0;
const MAPPED: i64 = 1;
const DELETED: i64 = 2;
const DELETED_HOSTED: i64 = 3;
const OWN: i64 = 4;
const OWN_DELETED: i64 = 5;
const HELD: i64 = 6;
const PLACED: i64 = 7;

enum Entry {
    Row {
        content: IdMappingContent,
        created_time: i64,
        updated_time: i64,
    },
    Alias(String),
}

enum Found<'m> {
    Live(&'m str),
    Deleted(&'m str),
}

impl<'m> Found<'m> {
    fn of(mapping: &'m IdMap) -> Option<Self> {
        let found = match &mapping.mapping {
            IdMappingContent::Mapped { convex_id } | IdMappingContent::Placed { convex_id } => {
                Some(Self::Live(convex_id))
            }
            IdMappingContent::Deleted { convex_id } => convex_id.as_deref().map(Self::Deleted),
            IdMappingContent::Local => None,
        };
        found.filter(|_| mapping.convex_id() != Some(mapping.local_id.as_str()))
    }
}

impl Entry {
    fn decode(id: &str, bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let content = match values.int()? {
            HELD => return values.text().map(Self::Alias),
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
        Ok(Self::Row {
            content,
            created_time,
            updated_time: created_time.wrapping_add(values.int()?),
        })
    }

    fn mapping(self, table: &str, local_id: &str) -> Option<IdMap> {
        match self {
            Self::Row {
                content,
                created_time,
                updated_time,
            } => Some(IdMap {
                table: table.to_owned(),
                local_id: local_id.to_owned(),
                mapping: content,
                created_time,
                updated_time,
            }),
            Self::Alias(_) => None,
        }
    }
}

fn encode(mapping: &IdMap) -> Vec<u8> {
    let own = mapping.convex_id() == Some(mapping.local_id.as_str());
    let record = match (&mapping.mapping, own) {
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
        .int(mapping.created_time)
        .int(mapping.updated_time.wrapping_sub(mapping.created_time))
        .into_bytes()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unstated() -> StorageError {
    StorageError::corrupt("a mapping's state", "an unknown state".to_owned())
}

impl Keys<'_> {
    fn mapping_key(&self, identity: &str, table: &str, id: &str) -> Result<Key, StorageError> {
        self.rowed(Table::IdMappings, identity, table, id)
    }

    fn deleted_key(
        &self,
        identity: &str,
        mapping: &IdMap,
        convex_id: &str,
    ) -> Result<Vec<u8>, StorageError> {
        let key = self
            .tabled(Table::IdMappingsDeletedByConvex, identity, &mapping.table)?
            .packed(convex_id)
            .int(mapping.created_time);
        Ok(id_field(key, &mapping.table, &mapping.local_id).into_bytes())
    }

    fn entry(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
    ) -> Result<Option<Entry>, StorageError> {
        let key = self.mapping_key(identity, table, id)?;
        self.decoded(key, |bytes| Entry::decode(id, bytes))
    }

    fn hosted_entry<'c>(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &'c str,
    ) -> Result<Option<(Cow<'c, str>, Entry)>, StorageError> {
        #[cfg(feature = "counters")]
        crate::HOSTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(match self.entry(identity, table, convex_id)? {
            Some(Entry::Alias(local_id)) => self
                .entry(identity, table, &local_id)?
                .map(|entry| (Cow::Owned(local_id), entry)),
            entry => entry.map(|entry| (Cow::Borrowed(convex_id), entry)),
        })
    }

    pub(crate) fn id_mapping_read(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMap>, StorageError> {
        Ok(self
            .entry(identity, table, local_id)?
            .and_then(|entry| entry.mapping(table, local_id)))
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

    /// docs/spec/sync/pages.yaml, Adopt
    pub(crate) fn id_mapping_created(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<(IdMappingContent, i64)>, StorageError> {
        Ok(match self.entry(identity, table, local_id)? {
            Some(Entry::Row {
                content,
                created_time,
                ..
            }) => Some((content, created_time)),
            Some(Entry::Alias(_)) | None => None,
        })
    }

    pub(crate) fn id_mapping_content(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMappingContent>, StorageError> {
        Ok(self
            .id_mapping_created(identity, table, local_id)?
            .map(|(content, _)| content))
    }

    fn mapping_file(&mut self, identity: &str, mapping: &IdMap) -> Result<(), StorageError> {
        match Found::of(mapping) {
            Some(Found::Live(convex_id)) => {
                let key = self.mapping_key(identity, &mapping.table, convex_id)?;
                let alias = Record::default().int(HELD).text(&mapping.local_id);
                self.write(key, alias.into_bytes());
            }
            Some(Found::Deleted(convex_id)) => {
                let key = self.deleted_key(identity, mapping, convex_id)?;
                self.write(key, Vec::new());
            }
            None => {}
        }
        let key = self.mapping_key(identity, &mapping.table, &mapping.local_id)?;
        #[cfg(feature = "counters")]
        crate::FILED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.write(key, encode(mapping));
        Ok(())
    }

    fn mapping_unfile(&mut self, identity: &str, mapping: &IdMap) -> Result<(), StorageError> {
        match Found::of(mapping) {
            Some(Found::Live(convex_id)) => {
                if matches!(
                    self.entry(identity, &mapping.table, convex_id)?,
                    Some(Entry::Alias(local_id)) if local_id == mapping.local_id
                ) {
                    let key = self.mapping_key(identity, &mapping.table, convex_id)?;
                    self.delete(key);
                }
            }
            Some(Found::Deleted(convex_id)) => {
                let key = self.deleted_key(identity, mapping, convex_id)?;
                self.delete(key);
            }
            None => {}
        }
        Ok(())
    }

    fn holder(
        &mut self,
        identity: &str,
        mapping: &IdMap,
        alias: Option<String>,
    ) -> Result<Option<String>, StorageError> {
        match mapping.mapping.hosted() {
            None => Ok(None),
            Some(convex_id) if convex_id == mapping.local_id => Ok(alias),
            Some(convex_id) => Ok(self
                .id_mapping_by_convex(identity, &mapping.table, convex_id)?
                .map(|other| other.local_id)
                .filter(|local_id| *local_id != mapping.local_id)),
        }
    }

    pub(crate) fn id_mapping_write(
        &mut self,
        identity: &str,
        mapping: &IdMap,
    ) -> Result<Option<String>, StorageError> {
        let (table, local_id) = (mapping.table.as_str(), mapping.local_id.as_str());
        let (stored, alias) = match self.entry(identity, table, local_id)? {
            Some(Entry::Alias(other)) => (None, Some(other)),
            entry => (entry.and_then(|entry| entry.mapping(table, local_id)), None),
        };
        let mut written = Cow::Borrowed(mapping);
        if let Some(stored) = stored {
            // docs/spec/storage/ids.md, Settled
            if let (
                IdMappingContent::Placed { convex_id: held },
                IdMappingContent::Mapped { convex_id },
            ) = (&stored.mapping, &mapping.mapping)
                && held == convex_id
            {
                written.to_mut().mapping = stored.mapping.clone();
            }
            self.mapping_unfile(identity, &stored)?;
        }
        let displaced = self.holder(identity, &written, alias)?;
        if let Some(local_id) = &displaced {
            self.id_mapping_delete(identity, table, local_id)?;
        }
        self.mapping_file(identity, &written)?;
        Ok(displaced)
    }

    /// docs/spec/storage/ids.md, Minted, First
    pub(crate) fn id_mapping_fresh(
        &mut self,
        identity: &str,
        mapping: &IdMap,
    ) -> Result<(), StorageError> {
        self.mapping_file(identity, mapping)
    }

    pub(crate) fn id_mapping_delete(
        &mut self,
        identity: &str,
        table: &str,
        local_id: &str,
    ) -> Result<(), StorageError> {
        if let Some(held) = self.id_mapping_read(identity, table, local_id)? {
            self.mapping_unfile(identity, &held)?;
            let key = self.mapping_key(identity, table, local_id)?;
            self.delete(key);
        }
        Ok(())
    }

    pub(crate) fn id_mapping_rekey(
        &mut self,
        identity: &str,
        table: &str,
        minted: &str,
        hosted: &str,
    ) -> Result<bool, StorageError> {
        let Some(mapping) = self
            .id_mapping_read(identity, table, minted)?
            .filter(|mapping| mapping.convex_id() == Some(hosted))
        else {
            return Ok(false);
        };
        self.mapping_unfile(identity, &mapping)?;
        let key = self.mapping_key(identity, table, minted)?;
        self.delete(key);
        let own = IdMap {
            local_id: hosted.to_owned(),
            ..mapping
        };
        let key = self.mapping_key(identity, table, hosted)?;
        self.write(key, encode(&own));
        self.lineage_write(identity, table, hosted, minted)?;
        Ok(true)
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
            .map(|local_id| self.mapping_key(identity, table, local_id))
            .transpose()?;
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        self.range(
            prefix,
            after.as_ref().map(Key::as_bytes),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                let local_id = read_id(&mut fields, table)?;
                out.extend(Entry::decode(&local_id, bytes)?.mapping(table, &local_id));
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
        Ok(self
            .hosted_entry(identity, table, convex_id)?
            .and_then(|(local_id, entry)| entry.mapping(table, &local_id))
            .filter(|mapping| mapping.mapping.hosted().is_some()))
    }

    /// docs/spec/storage/ids.md, Kept
    pub(crate) fn id_mappings_deleted(
        &self,
        identity: &str,
        table: &str,
    ) -> Result<bool, StorageError> {
        self.held(self.tabled(Table::IdMappingsDeletedByConvex, identity, table)?)
    }

    fn id_mapping_gone(
        &mut self,
        identity: &str,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<IdMap>, StorageError> {
        let prefix = self
            .tabled(Table::IdMappingsDeletedByConvex, identity, table)?
            .packed(convex_id);
        let mut last = None;
        self.range(prefix, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            fields.int()?;
            last = Some(read_id(&mut fields, table)?);
            Ok(false)
        })?;
        last.map_or(Ok(None), |local_id| {
            self.id_mapping_read(identity, table, &local_id)
        })
    }

    /// docs/spec/storage/ids.md, First, Kept
    pub(crate) fn id_mapping_hosted(
        &mut self,
        identity: &str,
        table: &str,
        (convex_id, deleted): (&str, bool),
    ) -> Result<Option<IdMap>, StorageError> {
        let found = self
            .hosted_entry(identity, table, convex_id)?
            .and_then(|(local_id, entry)| entry.mapping(table, &local_id));
        let live = found
            .as_ref()
            .is_some_and(|found| found.mapping.hosted().is_some());
        if live || !deleted {
            return Ok(found);
        }
        let own = found.filter(|found| found.convex_id() == Some(convex_id));
        let gone = self.id_mapping_gone(identity, table, convex_id)?;
        let newer = |gone: &IdMap| {
            own.as_ref()
                .is_none_or(|own| gone.created_time > own.created_time)
        };
        Ok(gone.filter(newer).or(own))
    }
}
