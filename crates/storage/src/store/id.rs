use crate::store::views::id::{HOSTED_NUMBER_META, HOSTED_TABLE_META};
use crate::types::{Filing, LocalDocumentId};

use std::collections::hash_map::Entry;

use super::{
    AuthoritativeRow, EmbeddedStore, FxHashMap, FxHashSet, IdMapping, IdMappingContent, Ident,
    StorageError, Txn,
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

    pub(super) fn id_minted(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_minted(&identity, mapping))
    }

    /// Keeps `table`'s deployment table number as the row the deployment answered at snapshot
    /// `at` shows it, and the table that number names. Every id of one table incarnation carries
    /// its number, and a row the deployment holds at a snapshot belongs to the incarnation live
    /// then, so the row seen at the latest snapshot names the current one; a row of an earlier
    /// snapshot (an older page staged late) never replaces it, and a reference, which may outlive
    /// the incarnation it names, is never counted.
    pub(super) fn hosted_number_note(
        &self,
        table: &str,
        number: u32,
        at: i64,
    ) -> Result<(), StorageError> {
        let key = format!("{HOSTED_TABLE_META}{table}");
        let held = self.meta_kept(&key)?.and_then(|bytes| {
            let (held, seen) = bytes.split_first_chunk()?;
            Some((
                u32::from_le_bytes(*held),
                i64::from_le_bytes(*seen.as_array()?),
            ))
        });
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

    /// `hosted_number_note` for each table `records` name, once: the row answered at the latest
    /// snapshot, the first of them on a tie, as noting each row in turn would leave it.
    pub(super) fn hosted_numbers_note(
        &self,
        records: &[std::borrow::Cow<'_, AuthoritativeRow>],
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

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn hosted_members_note(
        &self,
        members: &[crate::types::RemoteMember],
        at: i64,
    ) -> Result<(), StorageError> {
        let mut noted = FxHashSet::default();
        for member in members {
            if !noted.insert(member.table.as_str()) {
                continue;
            }
            if let Some(hosted) = value::Hosted::decode(&member.server_document_id) {
                self.hosted_number_note(&member.table, hosted.table, at)?;
            }
        }
        Ok(())
    }

    /// [`Self::hosted_number`] as a validator asks it: a number this store cannot read is one it
    /// has not learned, which the deployment's replay judges.
    pub(super) fn numbers(&self) -> impl Fn(&str) -> Option<u32> + '_ {
        |table| self.hosted_number(table).ok().flatten()
    }

    /// The deployment table number of `table`'s rows, once a page or settlement carried one.
    pub(super) fn hosted_number(&self, table: &str) -> Result<Option<u32>, StorageError> {
        let Some(held) = self.meta_kept(&format!("{HOSTED_TABLE_META}{table}"))? else {
            return Ok(None);
        };
        let number = held
            .get(..4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .filter(|_| held.len() == 12)
            .ok_or_else(|| {
                StorageError::Invariant(format!("hosted table number of {table} is not 12 bytes"))
            })?;
        Ok(Some(u32::from_le_bytes(number)))
    }

    /// The table deployment table number `number` names, once a page or settlement carried one
    /// of its rows.
    pub(super) fn hosted_table(&self, number: u32) -> Result<Option<String>, StorageError> {
        self.read_meta(&format!("{HOSTED_NUMBER_META}{number}"))?
            .map(|bytes| {
                String::from_utf8(bytes).map_err(|_| {
                    StorageError::Invariant(format!("table of hosted number {number} is not text"))
                })
            })
            .transpose()
    }

    /// The length of the hosted ids `table`'s rows hold or will hold (`Hosted::length`): the
    /// length of base32 text of its number's varint, sixteen bytes and a two-byte checksum.
    pub(super) fn hosted_length(&self, table: &str) -> Result<usize, StorageError> {
        if self.store().def(table)?.placement != super::TablePlacement::Replicated {
            return Ok(value::Limits::SHORTEST_ID);
        }
        Ok(self
            .hosted_number(table)?
            .map_or(value::Limits::SHORTEST_ID, |number| {
                ((value::Writer::width(u64::from(number)) + 18) * 8).div_ceil(5)
            }))
    }

    /// docs/spec/fields/lineage.yaml, Pair: files each pair `named` the store lacks.
    pub(crate) fn id_name(
        &self,
        named: &[crate::types::RemoteIdMapping],
    ) -> Result<(Vec<String>, Option<crate::types::CommitResult>), StorageError> {
        let mut filed = Vec::new();
        for pair in named {
            let (table, hosted, lineage) = (
                pair.table.as_str(),
                pair.server_document_id.as_str(),
                pair.local_document_id.as_str(),
            );
            self.store().validate_id_mapping_table(table)?;
            if self.id_read(table, lineage)?.is_some()
                || self.lineage_read(table, hosted)?.as_deref() == Some(lineage)
            {
                continue;
            }
            let identity = self.identity_key.read();
            self.driver
                .keys(&mut |keys| keys.lineage_write(&identity, table, hosted, lineage))?;
            filed.push(lineage.to_owned());
        }
        let commit = self.refs_paired(&filed)?;
        Ok((filed, commit))
    }

    /// The other id of the lineage pair `id` is one of in `table`: a hosted id's lineage, or the
    /// hosted id a lineage names, for a row the store files under its hosted id that another
    /// replica inserted offline (docs/spec/fields/lineage.yaml, Pair).
    pub(super) fn lineage_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .lineage_entry(table, id)?
            .filter(|other| !Self::renaming(id, other)))
    }

    /// The id a replay minted again for the row this device minted `id` for, which the store
    /// files the row under or reaches it by (docs/spec/storage/ids.md, Renamed).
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

    /// Whether the entry `id` keys names a rename rather than a lineage pair: a pair joins a
    /// minted id to a hosted one, a rename two minted ids.
    fn renaming(id: &str, other: &str) -> bool {
        let minted = |text| {
            matches!(
                value::RowId::decode(text),
                Some(value::RowId::Minted { .. })
            )
        };
        minted(id) && minted(other)
    }

    /// Records each id `minted` renames, minted before for the row of `inserts` at its place that a
    /// replay minted again, as reaching the id minted now, unless the store already files a row
    /// under it or holds its pair (docs/spec/storage/ids.md, Renamed).
    pub(super) fn id_rename(
        &self,
        inserts: &[(String, String)],
        minted: &[(String, String)],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        for ((table, _), (from, to)) in inserts.iter().zip(minted) {
            if self.id_content(table, from)?.is_some() || self.lineage_entry(table, from)?.is_some()
            {
                continue;
            }
            self.driver
                .keys(&mut |keys| keys.lineage_rename(&identity, table, from, to))?;
        }
        Ok(())
    }

    /// Files each kept `(table, from, to)` the store neither files a row under nor keys an entry
    /// by: a pair when `to` is hosted, a rename when it is minted (docs/spec/storage/ids.md, Reset).
    pub(super) fn id_keep(&self, pairs: &[(String, String, String)]) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        for (table, from, to) in pairs {
            if self.id_content(table, from)?.is_some() || self.lineage_entry(table, from)?.is_some()
            {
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

    /// The row `id` names in `table` (`Filing`): a minted id by the mapping of the row filed
    /// under it, else by its lineage once its settlement filed the row under its hosted id; a
    /// hosted id by the mapping it resolves to (`id_hosted`). A minted id of another table, or of
    /// a table that does not replicate, names no row it maps.
    pub(super) fn id_resolve<'a>(
        &self,
        table: &str,
        id: value::RowId<'a>,
    ) -> Result<Filing<'a>, StorageError> {
        match id {
            value::RowId::Minted {
                text,
                table: minted,
                ..
            } => {
                if minted != table || self.store().validate_id_mapping_table(minted).is_err() {
                    return Ok(Filing::Unbound(std::borrow::Cow::Borrowed(text)));
                }
                if let Some(mapping) = self.id_content(minted, text)? {
                    return Ok(Filing::Minted {
                        id: std::borrow::Cow::Borrowed(text),
                        hosted: mapping.into_convex_id(),
                    });
                }
                if let Some(hosted) = self.lineage_read(minted, text)? {
                    return Ok(Filing::Hosted(hosted));
                }
                let renamed = self.renamed_read(minted, text)?;
                Ok(
                    match renamed
                        .as_deref()
                        .and_then(value::RowId::decode)
                        .map(|row| self.id_resolve(table, row))
                        .transpose()?
                    {
                        Some(Filing::Hosted(hosted)) => Filing::Hosted(hosted),
                        Some(Filing::Minted { id, hosted }) => Filing::Minted {
                            id: std::borrow::Cow::Owned(id.into_owned()),
                            hosted,
                        },
                        Some(Filing::Unbound(_)) | None => {
                            Filing::Unbound(std::borrow::Cow::Borrowed(text))
                        }
                    },
                )
            }
            value::RowId::Hosted { text, .. } => {
                Ident::decode(table)?;
                self.store().validate_id_mapping_table(table)?;
                let Some(mapping) = self.id_hosted(table, text)? else {
                    return Ok(Filing::Unbound(std::borrow::Cow::Borrowed(text)));
                };
                if mapping.local_id == text {
                    return Ok(Filing::Hosted(mapping.local_id));
                }
                Ok(Filing::Minted {
                    id: std::borrow::Cow::Owned(mapping.local_id),
                    hosted: mapping.mapping.into_convex_id(),
                })
            }
        }
    }

    /// The mapping of the row `id` names in `table`, resolved as `id_resolve` resolves it.
    pub(super) fn id_mapping(
        &self,
        table: &str,
        id: value::RowId<'_>,
    ) -> Result<Option<IdMapping>, StorageError> {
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

    /// Names, at any position in `value`, each id this device minted for a row whose settlement
    /// answered its hosted id by that hosted id.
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

    /// What the mapping of `table`'s row `local_id` maps to, read in place.
    pub(super) fn id_content(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMappingContent>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_content(&identity, table, local_id))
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
        let Some(row) = record.row.as_ref() else {
            return Ok(());
        };
        let runtime = self.store().runtime(&record.table)?;
        let Some(walk) = runtime.walk.as_ref() else {
            return Ok(());
        };
        let now = record.received_time;
        if let Some(bound) = walk.rewrite_encoded(row, &mut |tables, id| {
            self.local_for(tables, id, Alias::Record(now))
        })? {
            match record {
                std::borrow::Cow::Owned(owned) => owned.row = Some(bound),
                std::borrow::Cow::Borrowed(lent) => {
                    *record = std::borrow::Cow::Owned(lent.with_row(Some(bound)));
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

    /// The local id a hosted `id` in one of `tables` names when it is not `id` itself: the row
    /// this device inserted under the id it minted, or the file it resolves to (`id_hosted`);
    /// `None` keeps `id`, the id every other row is filed under. An unmapped file's id is its
    /// stable alias, which the file adopts when it arrives; `alias` decides whether that alias is
    /// recorded as its mapping, never which id is chosen. An id two tables could hold and neither
    /// maps is left as it came: a hosted id does not name its table.
    pub(super) fn local_for(
        &self,
        tables: &[String],
        id: &str,
        alias: Alias,
    ) -> Result<Option<String>, StorageError> {
        if value::Hosted::decode(id).is_none() {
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
                return Ok((mapping.local_id != id).then_some(mapping.local_id));
            }
            // A job is named locally only by the settlement of the record that scheduled it: an
            // alias would name no job the device holds.
            if scheduled {
                continue;
            }
            candidates += 1;
            named = Some(table);
        }
        let Some(table) = named.filter(|table| candidates == 1 && *table == "_storage") else {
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
                mapping.local_id == convex_id
                    || LocalDocumentId::decode(table, &mapping.local_id).is_some()
            }))
    }
}

/// Whether `local_for` records the alias it answers for an unmapped file's hosted id: a pull
/// records it, so the file adopts it when it arrives; a read derives it and writes nothing.
#[derive(Clone, Copy)]
pub(super) enum Alias {
    Record(i64),
    Derive,
}
