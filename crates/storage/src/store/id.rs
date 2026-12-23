use crate::store::views::id::{HOSTED_NUMBER_META, HOSTED_TABLE_META};
use crate::types::{KeptId, KeptIds, LocalDocumentId, Locus};

use std::collections::hash_map::Entry;

use super::{
    AuthoritativeRow, EmbeddedStore, FxHashMap, IdMap, IdMappingContent, Ident, StorageError, Txn,
};

impl EmbeddedStore {
    pub(super) fn validate_id_mapping_table(&self, table: &str) -> Result<(), StorageError> {
        if Self::system(table) {
            return Ok(());
        }
        self.replicated_def(table).map(|_| ())
    }

    /// docs/spec/storage/ids.md, Normalize
    pub(super) fn system(table: &str) -> bool {
        matches!(table, "_storage" | "_scheduled_functions")
    }
}

impl Txn<'_> {
    pub(super) fn id_write(&self, mapping: &IdMap) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_write(&identity, mapping))
    }

    /// docs/spec/storage/ids.md, First
    pub(super) fn id_landed(
        &self,
        mapping: &IdMap,
        head: &crate::types::RowHead,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_fresh(&identity, mapping, Some(head)))
    }

    pub(super) fn id_minted(&self, mapping: &IdMap) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_fresh(&identity, mapping, None))
    }

    pub(super) fn hosted_number_note(
        &self,
        table: &str,
        number: u32,
        at: i64,
    ) -> Result<(), StorageError> {
        let key = format!("{HOSTED_TABLE_META}{table}");
        let held = self
            .meta_kept(&key)?
            .map(|bytes| {
                let (held, seen) = bytes
                    .split_first_chunk()
                    .and_then(|(held, seen)| Some((*held, *seen.as_array()?)))
                    .ok_or_else(|| unhosted(table))?;
                Ok::<_, StorageError>((u32::from_le_bytes(held), i64::from_le_bytes(seen)))
            })
            .transpose()?;
        if held.is_some_and(|(_, seen)| at <= seen) {
            return Ok(());
        }
        let mut bytes = [0; 12];
        bytes[..4].copy_from_slice(&number.to_le_bytes());
        bytes[4..].copy_from_slice(&at.to_le_bytes());
        self.write_meta(&key, &bytes)?;
        if held.is_none_or(|(held, _)| held != number) {
            self.write_meta(&format!("{HOSTED_NUMBER_META}{number}"), table.as_bytes())?;
        }
        Ok(())
    }

    /// docs/spec/storage/ids.md, Tables
    pub(super) fn hosted_numbers_note<'r>(
        &self,
        records: impl Iterator<Item = &'r AuthoritativeRow>,
    ) -> Result<(), StorageError> {
        let mut newest: FxHashMap<&str, (u32, i64)> = FxHashMap::default();
        for record in records {
            let Some(at) = record.logical_clock else {
                continue;
            };
            let Some(number) = value::Hosted::decode(&record.server_document_id) else {
                continue;
            };
            match newest.entry(record.table.as_str()) {
                Entry::Occupied(mut held) if at > held.get().1 => {
                    held.insert((number.table, at));
                }
                Entry::Vacant(held) => {
                    held.insert((number.table, at));
                }
                Entry::Occupied(_) => {}
            }
        }
        for (table, (number, at)) in newest {
            Ident::decode(table)?;
            self.hosted_number_note(table, number, at)?;
        }
        Ok(())
    }

    /// docs/spec/runtime/schema.yaml, Checked
    pub(super) fn owned(&self) -> impl Fn(&str, u32) -> Result<value::Owned, StorageError> + '_ {
        |table, number| {
            let held = self.hosted_number(table)?;
            if held == Some(number) {
                return Ok(value::Owned::Own);
            }
            Ok(match self.hosted_table(number)? {
                Some(found) => value::Owned::Other(found),
                None if held.is_none() => value::Owned::Own,
                None => value::Owned::Nowhere,
            })
        }
    }

    pub(super) fn hosted_number(&self, table: &str) -> Result<Option<u32>, StorageError> {
        let Some(held) = self.meta_kept(&format!("{HOSTED_TABLE_META}{table}"))? else {
            return Ok(None);
        };
        let number = held
            .get(..4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .filter(|_| held.len() == 12)
            .ok_or_else(|| unhosted(table))?;
        Ok(Some(u32::from_le_bytes(number)))
    }

    pub(super) fn hosted_table(&self, number: u32) -> Result<Option<String>, StorageError> {
        self.read_meta(&format!("{HOSTED_NUMBER_META}{number}"))?
            .map(|bytes| {
                String::from_utf8(bytes).map_err(|_| {
                    StorageError::corrupt(
                        "a hosted table record",
                        format!("table of hosted number {number} is not text"),
                    )
                })
            })
            .transpose()
    }

    /// docs/spec/runtime/limits/documents.yaml, Learned
    pub(super) fn hosted_length(&self, table: &str) -> Result<usize, StorageError> {
        if !EmbeddedStore::system(table)
            && self.store().def(table)?.placement != super::TablePlacement::Replicated
        {
            return Ok(value::Limits::SHORTEST_ID);
        }
        Ok(self
            .hosted_number(table)?
            .map_or(value::Limits::SHORTEST_ID, |number| {
                ((value::Writer::width(u64::from(number)) + 18) * 8).div_ceil(5)
            }))
    }

    /// docs/spec/fields/lineage.yaml, Pair; docs/spec/storage/ids.md, First
    pub(crate) fn id_name(
        &self,
        named: &[crate::types::RemoteIdMap],
    ) -> Result<crate::types::Pairs, StorageError> {
        let mut filed = Vec::new();
        let mut hosted_ids = Vec::new();
        for pair in named {
            let (table, hosted, minted) = (
                pair.table.as_str(),
                pair.server_document_id.as_str(),
                pair.local_document_id.as_str(),
            );
            self.store().validate_id_mapping_table(table)?;
            let own = self.id_read(table, minted)?;
            if own
                .as_ref()
                .is_some_and(|mapping| mapping.convex_id().is_some())
                || self.lineage_read(table, hosted)?.as_deref() == Some(minted)
            {
                continue;
            }
            hosted_ids.push(hosted.to_owned());
            // docs/spec/storage/ids.md, Settled
            if own.is_some() || self.doc_has(table, minted)? || self.room_rowed(table, minted)? {
                let convex_id = hosted.to_owned();
                let mapping = if own.is_some() {
                    IdMappingContent::Mapped { convex_id }
                } else {
                    IdMappingContent::Placed { convex_id }
                };
                self.id_placed(table, minted, mapping)?;
                continue;
            }
            let identity = self.identity_key.read();
            self.driver
                .keys(&mut |keys| keys.lineage_write(&identity, table, hosted, minted))?;
            filed.push(minted.to_owned());
        }
        Ok(crate::types::Pairs {
            filed,
            hosted: hosted_ids,
        })
    }

    /// docs/spec/storage/ids.md, First; docs/spec/sync/peers.yaml, Placed
    fn id_placed(
        &self,
        table: &str,
        minted: &str,
        mapping: IdMappingContent,
    ) -> Result<(), StorageError> {
        // docs/spec/storage/ids.md, Tables
        if let Some(number) = mapping.hosted().and_then(value::Hosted::decode) {
            self.hosted_number_note(table, number.table, i64::MIN)?;
        }
        let now = self.store().clock.lock().reading.now_ms();
        self.id_write(&IdMap {
            table: table.to_owned(),
            local_id: minted.to_owned(),
            mapping,
            created_time: now,
            updated_time: now,
        })
    }

    /// docs/spec/fields/lineage.yaml, Pair
    pub(super) fn lineage_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .lineage_entry(table, id)?
            .filter(|other| !Self::renaming(id, other)))
    }

    /// docs/spec/storage/ids.md, Settled; docs/spec/fields/lineage.yaml, Pair
    pub(super) fn pair_read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        match value::RowId::decode(id) {
            Some(value::RowId::Minted { .. }) => {
                if let Some(mapping) = self.id_read(table, id)? {
                    return Ok(mapping
                        .convex_id()
                        .filter(|hosted| *hosted != id)
                        .map(str::to_owned));
                }
            }
            Some(value::RowId::Hosted { .. }) => {
                if let Some(mapping) = self.id_hosted(table, id)?
                    && mapping.local_id != id
                {
                    return Ok(Some(mapping.local_id));
                }
            }
            None => {}
        }
        self.lineage_read(table, id)
    }

    /// docs/spec/storage/ids.md, Renamed
    pub(super) fn renamed_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .lineage_entry(table, id)?
            .filter(|other| Self::renaming(id, other)))
    }

    fn lineage_entry(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.lineage_read(&identity, table, id))
    }

    fn renaming(id: &str, other: &str) -> bool {
        let minted = |text| {
            matches!(
                value::RowId::decode(text),
                Some(value::RowId::Minted { .. })
            )
        };
        minted(id) && minted(other)
    }

    /// docs/spec/storage/ids.md, Reset
    pub(super) fn id_keep(&self, pairs: &[(String, String, String)]) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        for (table, from, to) in pairs {
            let own = value::Hosted::decode(from).is_some()
                && value::Minted::decode(to).is_some_and(|minted| minted.table == table);
            let key = if own { to } else { from };
            if self.id_content(table, key)?.is_some() || self.lineage_entry(table, key)?.is_some() {
                continue;
            }
            if own {
                let now = self.store().clock.lock().reading.now_ms();
                self.id_write(&IdMap {
                    table: table.clone(),
                    local_id: to.clone(),
                    mapping: IdMappingContent::Mapped {
                        convex_id: from.clone(),
                    },
                    created_time: now,
                    updated_time: now,
                })?;
                continue;
            }
            self.driver.keys(&mut |keys| {
                if Self::renaming(from, to) {
                    keys.lineage_rename(&identity, table, from, to)
                } else {
                    keys.lineage_write(&identity, table, to, from)
                }
            })?;
        }
        Ok(())
    }

    /// docs/spec/storage/ids.md, Absent
    pub(super) fn id_resolve<'a>(
        &self,
        table: &str,
        id: value::RowId<'a>,
    ) -> Result<Locus<'a>, StorageError> {
        match id {
            value::RowId::Minted {
                text,
                table: minted,
                ..
            } => {
                if minted != table || self.store().validate_id_mapping_table(minted).is_err() {
                    return Ok(Locus::Unbound(std::borrow::Cow::Borrowed(text)));
                }
                if let Some(mapping) = self.id_content(minted, text)? {
                    return Ok(Locus::Minted {
                        id: std::borrow::Cow::Borrowed(text),
                        hosted: mapping.into_convex_id(),
                    });
                }
                if let Some(hosted) = self.lineage_read(minted, text)? {
                    // docs/spec/storage/ids.md, Files
                    if minted == "_storage" {
                        return Ok(Locus::Hosted(hosted));
                    }
                    return Ok(Locus::Minted {
                        id: std::borrow::Cow::Borrowed(text),
                        hosted: Some(hosted),
                    });
                }
                let renamed = self.renamed_read(minted, text)?;
                Ok(
                    match renamed
                        .as_deref()
                        .and_then(value::RowId::decode)
                        .map(|row| self.id_resolve(table, row))
                        .transpose()?
                    {
                        Some(Locus::Hosted(hosted)) => Locus::Hosted(hosted),
                        Some(Locus::Minted { id, hosted }) => Locus::Minted {
                            id: std::borrow::Cow::Owned(id.into_owned()),
                            hosted,
                        },
                        Some(Locus::Unbound(_)) | None => {
                            Locus::Unbound(std::borrow::Cow::Borrowed(text))
                        }
                    },
                )
            }
            value::RowId::Hosted { text, .. } => {
                Ident::decode(table)?;
                self.store().validate_id_mapping_table(table)?;
                let Some(mapping) = self.id_hosted(table, text)? else {
                    return Ok(Locus::Unbound(std::borrow::Cow::Borrowed(text)));
                };
                if mapping.local_id == text {
                    return Ok(Locus::Hosted(mapping.local_id));
                }
                Ok(Locus::Minted {
                    id: std::borrow::Cow::Owned(mapping.local_id),
                    hosted: mapping.mapping.into_convex_id(),
                })
            }
        }
    }

    pub(super) fn id_mapping(
        &self,
        table: &str,
        id: value::RowId<'_>,
    ) -> Result<Option<IdMap>, StorageError> {
        Ident::decode(table)?;
        self.store().validate_id_mapping_table(table)?;
        match id {
            value::RowId::Minted {
                text,
                table: minted,
                ..
            } => {
                if minted != table {
                    return Ok(None);
                }
                if let Some(mapping) = self.id_read(table, text)? {
                    return Ok(Some(mapping));
                }
                if let Some(hosted) = self.lineage_read(table, text)? {
                    return self.id_read(table, &hosted);
                }
                match self.renamed_read(table, text)? {
                    Some(renamed) => match value::RowId::decode(&renamed) {
                        Some(row) => self.id_mapping(table, row),
                        None => Ok(None),
                    },
                    None => Ok(None),
                }
            }
            value::RowId::Hosted { text, .. } => self.id_hosted(table, text),
        }
    }

    pub(super) fn hosted_names(
        &self,
        value: &value::Value,
    ) -> Result<FxHashMap<String, String>, StorageError> {
        let mut held = Vec::new();
        value.held_minted(&mut |id| held.push(id.to_owned()));
        let mut hosted = FxHashMap::default();
        for id in held {
            let Some(row) = value::RowId::decode(&id) else {
                continue;
            };
            let Some(table) = row.table() else {
                continue;
            };
            if let Some(named) = self.id_resolve(table, row)?.hosted() {
                hosted.insert(id, named);
            }
        }
        Ok(hosted)
    }

    pub(super) fn id_content(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMappingContent>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_content(&identity, table, local_id))
    }

    /// docs/spec/sync/pages.yaml, Adopt
    pub(super) fn id_created(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<(IdMappingContent, i64)>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_created(&identity, table, local_id))
    }

    pub(super) fn id_read(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMap>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_read(&identity, table, local_id))
    }
}

impl Txn<'_> {
    /// docs/spec/storage/ids.md, Cost; docs/spec/fields/lineage.yaml, Inline
    pub(super) fn localize(
        &self,
        record: &mut std::borrow::Cow<'_, AuthoritativeRow>,
        unfiled: Option<&IdMap>,
        resolved: &mut FxHashMap<String, FxHashMap<String, String>>,
    ) -> Result<KeptIds, StorageError> {
        let mut kept = KeptIds::default();
        let Some(row) = record.row.as_ref() else {
            return Ok(kept);
        };
        let runtime = self.store().runtime(&record.table)?;
        let Some(walk) = runtime.walk.as_ref() else {
            return Ok(kept);
        };
        let now = record.received_time;
        if let Some(bound) = walk.rewrite_encoded(row, &mut |tables, id| match unfiled {
            // docs/spec/storage/ids.md, Reached
            Some(own) if own.convex_id() == Some(id) && tables.contains(&own.table) => {
                Ok((own.local_id != id).then(|| own.local_id.clone()))
            }
            _ => match record.pairs.lineage(tables, id) {
                None => self.local_kept(tables, id, Alias::Record(now), &mut kept),
                Some((table, lineage)) => {
                    let held = resolved.get(table).and_then(|filed| filed.get(id));
                    let local_id = match held {
                        Some(local_id) => Some(local_id.clone()),
                        None => self.id_hosted(table, id)?.map(|held| {
                            resolved
                                .entry(table.to_owned())
                                .or_default()
                                .insert(id.to_owned(), held.local_id.clone());
                            held.local_id
                        }),
                    };
                    Ok(match local_id {
                        None => Some(lineage),
                        Some(local_id) if local_id != id => Some(local_id),
                        Some(_) => {
                            let (sought, unnamed) = (tables.to_vec(), Vec::new());
                            kept.insert(id.to_owned(), KeptId { sought, unnamed });
                            None
                        }
                    })
                }
            },
        })? {
            match record {
                std::borrow::Cow::Owned(owned) => owned.row = Some(bound),
                std::borrow::Cow::Borrowed(lent) => {
                    *record = std::borrow::Cow::Owned(lent.with_row(Some(bound)));
                }
            }
        }
        Ok(kept)
    }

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

    /// docs/spec/storage/ids.md, First
    pub(super) fn local_bind(
        &self,
        table: &str,
        fields: &mut value::Object,
    ) -> Result<KeptIds, StorageError> {
        let mut kept = KeptIds::default();
        let runtime = self.store().runtime(table)?;
        let Some(walk) = runtime.walk.as_ref() else {
            return Ok(kept);
        };
        for (name, value) in fields.iter_mut() {
            if let Some(field) = walk.field(name) {
                field.rewrite(value, &mut |tables, id| {
                    self.local_kept(tables, id, Alias::Derive, &mut kept)
                })?;
            }
        }
        Ok(kept)
    }

    /// docs/spec/storage/ids.md, Cost, Unnamed
    fn local_kept(
        &self,
        tables: &[String],
        id: &str,
        alias: Alias,
        kept: &mut KeptIds,
    ) -> Result<Option<String>, StorageError> {
        Ok(match self.local_sought(tables, id, alias)? {
            Sought::Filed(local) => Some(local),
            Sought::Unhosted => None,
            Sought::Kept(unnamed) => {
                let sought = tables.to_vec();
                kept.insert(id.to_owned(), KeptId { sought, unnamed });
                None
            }
        })
    }

    pub(super) fn local_for(
        &self,
        tables: &[String],
        id: &str,
        alias: Alias,
    ) -> Result<Option<String>, StorageError> {
        Ok(match self.local_sought(tables, id, alias)? {
            Sought::Filed(local) => Some(local),
            Sought::Unhosted | Sought::Kept(_) => None,
        })
    }

    /// docs/spec/storage/ids.md, Unnamed
    pub(super) fn local_sought(
        &self,
        tables: &[String],
        id: &str,
        alias: Alias,
    ) -> Result<Sought, StorageError> {
        if value::Hosted::decode(id).is_none() {
            return Ok(Sought::Unhosted);
        }
        let mut named = None;
        let mut unnamed = Vec::new();
        let mut candidates = 0;
        for table in tables {
            let scheduled = table == "_scheduled_functions";
            if !scheduled && table != "_storage" && self.store().replicated_def(table).is_err() {
                continue;
            }
            if let Some(mapping) = self.id_hosted(table, id)? {
                return Ok(if mapping.local_id == id {
                    Sought::Kept(Vec::new())
                } else {
                    Sought::Filed(mapping.local_id)
                });
            }
            if scheduled {
                continue;
            }
            candidates += 1;
            named = Some(table);
            if table != "_storage" {
                unnamed.push(table.clone());
            }
        }
        let Some(table) = named.filter(|table| candidates == 1 && *table == "_storage") else {
            return Ok(Sought::Kept(unnamed));
        };
        let local = super::remote::remote_doc_id_encode(table, id);
        if let Alias::Record(now) = alias {
            let mapping = IdMap {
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
        Ok(Sought::Filed(local))
    }

    /// docs/spec/storage/ids.md, First
    pub(super) fn rowed<'r>(
        &self,
        table: &str,
        row: &'r str,
    ) -> Result<super::order::Rowed<'r>, StorageError> {
        let Some(id) = value::RowId::decode(row) else {
            return Ok(super::order::Rowed::unread(row));
        };
        let hosted = matches!(id, value::RowId::Hosted { .. });
        let locus = self.id_resolve(table, id)?;
        let document = super::order::Facts::located(row, Some(&locus));
        let filed = match locus {
            _ if !hosted => std::borrow::Cow::Borrowed(row),
            Locus::Minted { id, .. } => std::borrow::Cow::Owned(id.into_owned()),
            Locus::Hosted(_) | Locus::Unbound(_) => match self.lineage_read(table, row)? {
                Some(minted) => std::borrow::Cow::Owned(minted),
                None => std::borrow::Cow::Borrowed(row),
            },
        };
        Ok(super::order::Rowed { filed, document })
    }

    pub(super) fn id_hosted(
        &self,
        table: &str,
        convex_id: &str,
    ) -> Result<Option<IdMap>, StorageError> {
        let identity = self.identity_key.read();
        let found = self
            .driver
            .keys(&mut |keys| keys.id_mapping_hosted(&identity, table, convex_id))?;
        Ok(Self::hosted_local(table, convex_id, found))
    }

    /// docs/spec/storage/ids.md, First
    pub(super) fn id_hosted_headed(
        &self,
        table: &str,
        convex_id: &str,
    ) -> Result<super::remote::Found, StorageError> {
        let identity = self.identity_key.read();
        let (found, head) = self
            .driver
            .keys(&mut |keys| keys.id_mapping_headed(&identity, table, convex_id))?;
        let mapping = Self::hosted_local(table, convex_id, found);
        Ok(super::remote::Found {
            head: head.filter(|_| mapping.is_some()),
            mapping,
        })
    }

    /// docs/spec/storage/ids.md, First
    pub(super) fn id_projected(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<(IdMap, Option<crate::types::RowHead>)>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_projected(&identity, table, local_id))
    }

    fn hosted_local(table: &str, convex_id: &str, found: Option<IdMap>) -> Option<IdMap> {
        found.filter(|mapping| {
            mapping.local_id == convex_id
                || LocalDocumentId::decode(table, &mapping.local_id).is_some()
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum Alias {
    Record(i64),
    Derive,
}

/// docs/spec/storage/ids.md, First, Unnamed
pub(super) enum Sought {
    Unhosted,
    Filed(String),
    Kept(Vec<String>),
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unhosted(table: &str) -> StorageError {
    StorageError::corrupt(
        "a hosted table record",
        format!("hosted table number of {table} is not 12 bytes"),
    )
}
