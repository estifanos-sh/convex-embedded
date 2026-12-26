//! docs/spec/fields/log.yaml

use rustc_hash::FxHashMap;
use sequence::Writer;

use super::places::at_place;
use crate::error::StorageError;
use crate::fields::{Follow, Followed, Ground, Meta, Stand};
use crate::keyspace::Keys;
use crate::keyspace::fields::FieldPlace;
use crate::store::Txn;
use crate::types::RemoteMember;

impl Txn<'_> {
    pub(super) fn fields_settled(&self) {
        let leaving: Vec<Vec<u8>> = {
            let mut residents = self.store().fields.lock();
            let touched = std::mem::take(&mut residents.touched);
            touched
                .into_iter()
                .filter(|key| !residents.working(key))
                .collect()
        };
        self.fields_leaving(&leaving);
    }

    pub(super) fn fields_answering(
        &self,
        (writer, dot): (Writer, u64),
        places: &[FieldPlace],
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        for place in places {
            let key = self.fields_key(place)?;
            if !self.store().fields.lock().folds.contains_key(&key) {
                continue;
            }
            let pending = self.driver.keys(&mut |keys| {
                keys.field_own_after(at_place(&identity, place), &writer, dot, 1)
            })?;
            let mut residents = self.store().fields.lock();
            if pending.is_empty() {
                residents.answering.remove(&key);
                residents.touched.insert(key);
            } else {
                residents.touched.remove(&key);
                residents.answering.insert(key);
            }
        }
        Ok(())
    }

    pub(super) fn fields_leaving(&self, leaving: &[Vec<u8>]) {
        let mut residents = self.store().fields.lock();
        for key in leaving {
            if !residents.reading.contains(key) {
                residents.leave(key);
            }
        }
    }

    pub(crate) fn fields_reading(&self, places: &[FieldPlace]) -> Result<(), StorageError> {
        for place in places {
            let key = self.fields_key(place)?;
            let mut residents = self.store().fields.lock();
            residents.reading.insert(key.clone());
            residents.named.insert(key);
        }
        Ok(())
    }

    pub(super) fn fields_flipped(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let key = self.fields_key(place)?;
        let mut residents = self.store().fields.lock();
        if residents.named.contains(&key) {
            residents.changed.insert(place.clone());
        }
        Ok(())
    }

    pub(super) fn fields_read(&self, place: &FieldPlace) -> Result<bool, StorageError> {
        let key = self.fields_key(place)?;
        Ok(self.store().fields.lock().named.contains(&key))
    }

    pub(crate) fn fields_unfollowed(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let key = self.fields_key(place)?;
        self.store().fields.lock().named.remove(&key);
        self.fields_released(place)
    }

    pub(super) fn fields_released(&self, place: &FieldPlace) -> Result<(), StorageError> {
        let key = self.fields_key(place)?;
        let mut residents = self.store().fields.lock();
        residents.reading.remove(&key);
        if !residents.working(&key) {
            residents.leave(&key);
        }
        Ok(())
    }

    pub(crate) fn fields_unfollowed_all(&self) {
        let mut residents = self.store().fields.lock();
        residents.reading.clear();
        residents.named.clear();
    }

    fn fields_follow_of(
        keys: &Keys<'_>,
        identity: &str,
        place: &FieldPlace,
        meta: &Meta,
    ) -> Result<Follow, StorageError> {
        let grant = match meta.unlanded() {
            Some(unlanded) => Some(unlanded.grant.clone()),
            None => keys
                .field_grant_read(at_place(identity, place))?
                .filter(|grant| !grant.cap.is_empty()),
        };
        let (cap, up_to) = grant.map_or((None, None), |grant| (Some(grant.cap), Some(grant.up_to)));
        Ok(Follow {
            table: place.0.clone(),
            row: place.1.clone(),
            field: place.2.clone(),
            name: crate::store::reference(&place.0, &place.1, &place.2),
            cursor: meta.cursor,
            cap,
            up_to,
            stand: match &meta.ground {
                Ground::Followed => Stand::Followed,
                Ground::Unlanded(unlanded) => Stand::Unlanded {
                    opened: unlanded.opened,
                },
                Ground::Landed => Stand::Landed,
            },
            waits: meta.round.is_some(),
        })
    }

    pub(crate) fn fields_followed(&self) -> Result<Vec<Follow>, StorageError> {
        let identity = self.fields_identity();
        self.driver.keys(&mut |keys| {
            keys.field_metas(&identity)?
                .into_iter()
                .map(|(place, meta)| Self::fields_follow_of(keys, &identity, &place, &meta))
                .collect()
        })
    }

    pub(crate) fn fields_changed(&self) -> Result<Vec<Follow>, StorageError> {
        let changed: Vec<FieldPlace> = self.store().fields.lock().changed.iter().cloned().collect();
        let identity = self.fields_identity();
        self.driver.keys(&mut |keys| {
            let mut out = Vec::with_capacity(changed.len());
            for place in &changed {
                if let Some(meta) = keys.field_meta_read(at_place(&identity, place))? {
                    out.push(Self::fields_follow_of(keys, &identity, place, &meta)?);
                }
            }
            Ok(out)
        })
    }

    pub(crate) fn fields_disclosed(&self, subscription: &str) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        let members = self
            .driver
            .keys(&mut |keys| keys.memberships(&identity, subscription))?;
        self.fields_named(&members, &crate::store::remote::Ids::default())
    }

    /// docs/spec/sync/remote.yaml, Transited; docs/spec/storage/ids.md, Cost
    pub(in crate::store) fn fields_named(
        &self,
        members: &[RemoteMember],
        ids: &crate::store::remote::Ids,
    ) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        for member in members {
            let runtime = match self.store().runtime(&member.table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            if runtime.def.merge_fields.is_empty() {
                continue;
            }
            let row = match ids.get(&member.table, &member.server_document_id) {
                Some(filing) => filing.local().map(str::to_owned),
                None => self
                    .id_hosted(&member.table, &member.server_document_id)?
                    .map(|mapping| mapping.local_id),
            };
            let Some(row) = row else {
                continue;
            };
            for def in &runtime.def.merge_fields {
                names.push(crate::store::reference(&member.table, &row, &def.field));
            }
        }
        Ok(names)
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn fields_texts(
        &self,
        texts: &[(&str, &str, &str)],
    ) -> Result<Vec<Option<String>>, StorageError> {
        texts
            .iter()
            .map(|(table, hosted, field)| {
                Ok(self
                    .id_hosted(table, hosted)?
                    .map(|mapping| crate::store::reference(table, &mapping.local_id, field)))
            })
            .collect()
    }

    /// docs/spec/fields/log.yaml, Unlisted
    pub(in crate::store) fn fields_unlisting(
        &self,
        member: RemoteMember,
        at: Option<i64>,
    ) -> Result<(), StorageError> {
        if !self
            .fields_waiting(&member.table, &member.server_document_id)?
            .is_empty()
        {
            self.store()
                .fields
                .lock()
                .unlist(member, at.unwrap_or(i64::MIN));
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unlisted
    pub(crate) fn fields_unlisted(&self, through: i64) -> Result<(), StorageError> {
        let due = self.store().fields.lock().unlisted_through(through);
        if due.is_empty() {
            return Ok(());
        }
        self.atomic(|| {
            for (_, member) in &due {
                if self.membership_row_has_edge(member)?
                    || self.result_member_disclosed(member, &[])?
                {
                    continue;
                }
                for place in self.fields_waiting(&member.table, &member.server_document_id)? {
                    self.fields_let_go(&place)?;
                }
            }
            Ok(())
        })?;
        self.store().fields.lock().settled(due);
        Ok(())
    }

    fn fields_waiting(&self, table: &str, hosted: &str) -> Result<Vec<FieldPlace>, StorageError> {
        let runtime = match self.store().runtime(table) {
            Ok(runtime) => runtime,
            Err(StorageError::InvalidIdent(_)) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        if runtime.def.merge_fields.is_empty() {
            return Ok(Vec::new());
        }
        let Some(mapping) = self.id_hosted(table, hosted)? else {
            return Ok(Vec::new());
        };
        let identity = self.fields_identity();
        let row = mapping.local_id;
        let mut waiting = Vec::new();
        for def in &runtime.def.merge_fields {
            let place = (table.to_owned(), row.clone(), def.field.clone());
            if self
                .driver
                .keys(&mut |keys| keys.field_meta_read(at_place(&identity, &place)))?
                .is_some_and(|meta| meta.unlanded().is_some())
            {
                waiting.push(place);
            }
        }
        Ok(waiting)
    }

    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) fn fields_follows(
        &self,
        members: &[(&str, &str)],
    ) -> Result<Vec<Followed>, StorageError> {
        let identity = self.fields_identity();
        let mut tables = FxHashMap::default();
        let mut out = Vec::new();
        for (table, hosted) in members {
            let runtime = match self.store().runtime(table) {
                Ok(runtime) => runtime,
                Err(StorageError::InvalidIdent(_)) => continue,
                Err(error) => return Err(error),
            };
            let followed = if let Some(followed) = tables.get(table) {
                *followed
            } else {
                let followed = !runtime.def.merge_fields.is_empty()
                    && self
                        .driver
                        .keys(&mut |keys| keys.field_metas_in(&identity, table))?;
                tables.insert(*table, followed);
                followed
            };
            if !followed {
                continue;
            }
            let Some(mapping) = self.id_hosted(table, hosted)? else {
                continue;
            };
            let row = mapping.local_id;
            for def in &runtime.def.merge_fields {
                let place = ((*table).to_owned(), row.clone(), def.field.clone());
                let Some(meta) = self
                    .driver
                    .keys(&mut |keys| keys.field_meta_read(at_place(&identity, &place)))?
                else {
                    continue;
                };
                let owed = self.fields_owed(&place)?.is_some();
                let pending = owed || self.fields_recorded(&place)?;
                let grant = self.fields_grant(&place.0, &place.1, &place.2)?;
                out.push(Followed {
                    reference: crate::store::reference(table, hosted, &def.field),
                    hosted: (*hosted).to_owned(),
                    grant,
                    place,
                    cursor: meta.cursor,
                    owed,
                    pending,
                    bound: meta
                        .unlanded()
                        .map(|unlanded| unlanded.grant.up_to)
                        .or_else(|| meta.round.and_then(|round| round.bound)),
                });
            }
        }
        Ok(out)
    }

    pub(crate) fn fields_hosted(&self, table: &str, row: &str) -> Result<String, StorageError> {
        Ok(self
            .id_read(table, row)?
            .and_then(|mapping| mapping.mapping.into_convex_id())
            .unwrap_or_else(|| row.to_owned()))
    }

    pub(crate) fn fields_disclosers(
        &self,
        table: &str,
        row: &str,
    ) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        let hosted = self.fields_hosted(table, row)?;
        self.driver
            .keys(&mut |keys| keys.membership_row_subscriptions(&identity, table, &hosted))
    }
}
