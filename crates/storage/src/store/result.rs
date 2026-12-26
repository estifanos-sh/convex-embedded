pub(crate) mod view;

use super::Txn;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::collections::hash_map::Entry;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::StorageError;
use crate::keyspace::Keys;
use crate::keyspace::record::Record;
use crate::keyspace::results::{Confirmed, Stamp};
use crate::types::{Membership, PageStand, RemoteMember, ResultEntry, ResultSince};

fn listed<'r>(
    keys: &mut Keys<'_>,
    identity: &str,
    read: &[(&'r str, &'r str)],
    each: &mut Listed<'_, 'r>,
) -> Result<(), StorageError> {
    let mut pages = Vec::new();
    for &(table, local_id) in read {
        // docs/spec/storage/ids.md, First
        let server = match value::RowId::decode(local_id) {
            Some(value::RowId::Hosted { .. }) => Cow::Borrowed(local_id),
            Some(value::RowId::Minted { .. }) | None => {
                let Some(hosted) = keys.projection_hosted(identity, table, local_id)? else {
                    continue;
                };
                Cow::Owned(hosted)
            }
        };
        keys.membership_row_pages(identity, table, &server, &mut pages)?;
        if !each(keys, (table, local_id), &pages)? {
            break;
        }
    }
    Ok(())
}

type Listed<'a, 'r> =
    dyn FnMut(&mut Keys<'_>, (&'r str, &'r str), &[u64]) -> Result<bool, StorageError> + 'a;

impl Txn<'_> {
    pub(super) fn result_since(
        &self,
        key: &str,
        known: Option<&[u8]>,
    ) -> Result<Option<ResultSince>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.result_since(&identity, key, known))
    }

    pub(super) fn result_latest(
        &self,
        prefix: &str,
        except: &str,
    ) -> Result<Option<String>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.results_latest(&identity, prefix, except))
    }

    /// docs/spec/queries/pagination.yaml, Complete
    pub(super) fn result_confirm(
        &self,
        confirmed: Confirmed,
        live: &[(String, String)],
        left: &[((String, String), i64)],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.results_confirm(&identity, confirmed, live, left))
    }

    /// docs/spec/queries/pagination.yaml, Keep
    pub(crate) fn result_write(
        &self,
        entry: &ResultEntry,
        landed: Option<i64>,
        members: Option<(&str, &Membership)>,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let holds = self.result_held(entry, members)?;
        let record = entry.record(Record::default(), &holds).into_bytes();
        let digest = value::Domain::RESULT.hash(&record);
        let held = self
            .driver
            .keys(&mut |keys| keys.result_part_digest(&identity, &entry.key, &entry.position))?;
        let kept = self
            .driver
            .keys(&mut |keys| keys.result_kept(&identity, &entry.key, &entry.position))?;
        let part = entry.part();
        if let Some((_, stamp)) = held.filter(|(held, _)| *held == digest) {
            let after = entry.unheld(&holds);
            self.driver.keys(&mut |keys| {
                if stamp.valid().is_none() && landed.is_some() {
                    keys.result_digest_write(
                        &identity,
                        (&entry.key, &entry.position),
                        &digest,
                        (stamp, Stamp::new(landed, false)),
                    )?;
                }
                keys.result_left_write(&identity, &entry.key, &entry.position, false)?;
                for member in &kept {
                    keys.result_kept_write(&identity, &entry.key, &entry.position, member, false)?;
                    if !after.contains(member) {
                        keys.result_member_write(&identity, member, &part, false)?;
                    }
                }
                Ok(())
            })?;
            return Ok(false);
        }
        let before_stamp = held.map_or_default(|(_, stamp)| stamp);
        let stamp = Stamp::new(landed, before_stamp.live());
        let mut before = match held {
            Some(_) => self
                .driver
                .keys(&mut |keys| keys.result_part_stored(&identity, &entry.key, &entry.position))?
                .map_or_default(|stored| stored.unheld),
            None => FxHashSet::default(),
        };
        before.extend(kept.iter().cloned());
        let after = entry.unheld(&holds);
        let mut record = Some(record);
        self.driver.keys(&mut |keys| {
            keys.result_write(
                &identity,
                entry,
                (record.take().unwrap_or_default(), &digest),
                (before_stamp, stamp),
            )?;
            keys.result_left_write(&identity, &entry.key, &entry.position, false)?;
            for member in &kept {
                keys.result_kept_write(&identity, &entry.key, &entry.position, member, false)?;
            }
            for member in before.difference(&after) {
                keys.result_member_write(&identity, member, &part, false)?;
            }
            for member in after.difference(&before) {
                keys.result_member_write(&identity, member, &part, true)?;
            }
            Ok(())
        })?;
        Ok(true)
    }

    /// docs/spec/sync/pages.yaml, Unchanged
    pub(super) fn result_unchanged(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            Ok(keys
                .result_kept(&identity, &entry.key, &entry.position)?
                .is_empty()
                && keys.result_part_same(&identity, entry)?)
        })
    }

    /// docs/spec/sync/pages.yaml, Unchanged
    fn result_held(
        &self,
        entry: &ResultEntry,
        members: Option<(&str, &Membership)>,
    ) -> Result<Vec<bool>, StorageError> {
        let Some(page) = &entry.page else {
            return Ok(Vec::new());
        };
        let identity = self.identity_key.read();
        let held = |keys: &mut crate::keyspace::Keys<'_>, rows: &[crate::types::ResultRow]| {
            let Some(held) = keys.membership_page(&identity, page)? else {
                return Ok(vec![false; rows.len()]);
            };
            keys.memberships_hold(&identity, held, rows)
        };
        match members.filter(|(written, _)| written == page) {
            Some((_, Membership::Whole(members))) => {
                let members = members
                    .iter()
                    .map(|print| (&*print.table, &*print.id))
                    .collect::<FxHashSet<_>>();
                Ok(entry
                    .rows
                    .iter()
                    .map(|row| members.contains(&(row.table.as_str(), row.row_id.as_str())))
                    .collect())
            }
            Some((_, Membership::Changed { items, .. })) => {
                let (listed, nested) = entry.rows.split_at((*items).min(entry.rows.len()));
                let mut holds = vec![true; listed.len()];
                if !nested.is_empty() {
                    holds.extend(self.driver.keys(&mut |keys| held(keys, nested))?);
                }
                Ok(holds)
            }
            None => self.driver.keys(&mut |keys| held(keys, &entry.rows)),
        }
    }

    pub(super) fn result_part_disclosed(
        &self,
        key: &str,
        position: &str,
    ) -> Result<Option<(String, FxHashSet<RemoteMember>)>, StorageError> {
        let identity = self.identity_key.read();
        let Some(stored) = self
            .driver
            .keys(&mut |keys| keys.result_part_stored(&identity, key, position))?
        else {
            return Ok(None);
        };
        let mut disclosed = stored.entry.disclosed();
        disclosed.extend(
            self.driver
                .keys(&mut |keys| keys.result_kept(&identity, key, position))?,
        );
        Ok(Some((stored.entry.part(), disclosed)))
    }

    pub(super) fn result_keep(
        &self,
        key: &str,
        position: &str,
        members: &[RemoteMember],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            if keys.result_part_holds(&identity, key, position)? != Some(true) {
                return Ok(());
            }
            let part = ResultEntry::part_of(key, position);
            for member in members {
                keys.result_kept_write(&identity, key, position, member, true)?;
                keys.result_member_write(&identity, member, &part, true)?;
            }
            Ok(())
        })
    }

    /// docs/spec/queries/watches.yaml, Upgraded
    pub(crate) fn result_withheld(
        &self,
        read: &[(&str, &str)],
        live: Option<&dyn Fn(&str) -> bool>,
    ) -> Result<bool, StorageError> {
        let Some(live) = live else {
            return Ok(false);
        };
        let identity = self.identity_key.read();
        let mut awake = FxHashMap::default();
        let mut unlisted = Vec::new();
        let mut dormant = false;
        self.driver.keys(&mut |keys| {
            listed(keys, &identity, read, &mut |keys, row, pages| {
                let mut shown = false;
                for page in pages {
                    if let Some(&seen) = awake.get(page) {
                        shown = seen;
                    } else {
                        let name = keys.membership_page_name(&identity, *page)?;
                        shown = name.is_some_and(|name| live(&name));
                        awake.insert(*page, shown);
                    }
                    if shown {
                        break;
                    }
                }
                if pages.is_empty() {
                    unlisted.push(row);
                } else {
                    dormant = !shown;
                }
                Ok(!dormant)
            })
        })?;
        drop(identity);
        if dormant {
            return Ok(true);
        }
        for (table, local_id) in unlisted {
            if !self.remote_insert_waits(table, local_id)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// docs/spec/mutations/online.yaml, Woken
    pub(crate) fn result_unconfirmed(
        &self,
        read: &[(&str, &str)],
        stand: &dyn Fn(&str) -> PageStand,
    ) -> Result<Option<Vec<String>>, StorageError> {
        let identity = self.identity_key.read();
        let mut standings: FxHashMap<u64, (PageStand, String)> = FxHashMap::default();
        let mut unconfirmed = Vec::new();
        self.driver.keys(&mut |keys| {
            listed(
                keys,
                &identity,
                read,
                &mut |keys, (table, local_id), pages| {
                    let (mut counted, mut asked, mut dormant) = (false, false, None);
                    for &page in pages {
                        let standing = match standings.entry(page) {
                            Entry::Occupied(held) => held.get().0,
                            Entry::Vacant(slot) => {
                                let name = keys.membership_page_name(&identity, page)?;
                                let name = name.unwrap_or_default();
                                slot.insert((stand(&name), name)).0
                            }
                        };
                        match standing {
                            PageStand::Counted => {
                                counted = true;
                                break;
                            }
                            PageStand::Asked => asked = true,
                            PageStand::Dormant => {
                                dormant.get_or_insert(page);
                            }
                            PageStand::Other => {}
                        }
                    }
                    if !counted && (asked || dormant.is_some()) {
                        unconfirmed.push((table, local_id, dormant.filter(|_| !asked)));
                    }
                    Ok(true)
                },
            )
        })?;
        drop(identity);
        let mut waits = false;
        let mut wake = BTreeSet::new();
        for (table, local_id, page) in unconfirmed {
            if !self.remote_insert_waits(table, local_id)? {
                waits = true;
                wake.extend(page);
            }
        }
        Ok(waits.then(|| {
            wake.iter()
                .filter_map(|page| Some(standings.get(page)?.1.clone()))
                .collect()
        }))
    }

    /// docs/spec/files/hosted.yaml, Leaves
    pub(crate) fn result_delete(&self, key: &str) -> Result<Vec<String>, StorageError> {
        let identity = self.identity_key.read();
        let positions = self
            .driver
            .keys(&mut |keys| keys.result_positions(&identity, key))?;
        let mut files = Vec::new();
        for position in positions {
            files.extend(
                self.result_part_delete(key, &position)?
                    .into_iter()
                    .flatten(),
            );
        }
        self.driver.keys(&mut |keys| {
            for position in keys.results_left(&identity, key)? {
                keys.result_left_write(&identity, key, &position, false)?;
            }
            Ok(())
        })?;
        Ok(files)
    }

    /// docs/spec/files/hosted.yaml, Leaves
    pub(crate) fn result_part_delete(
        &self,
        key: &str,
        position: &str,
    ) -> Result<Option<Vec<String>>, StorageError> {
        let identity = self.identity_key.read();
        let Some(stored) = self.driver.keys(&mut |keys| {
            keys.result_left_write(&identity, key, position, false)?;
            keys.result_part_stored(&identity, key, position)
        })?
        else {
            return Ok(None);
        };
        let part = stored.entry.part();
        let mut indexed = stored.unheld;
        self.driver.keys(&mut |keys| {
            for member in keys.result_kept(&identity, key, position)? {
                keys.result_kept_write(&identity, key, position, &member, false)?;
                indexed.insert(member);
            }
            keys.result_part_delete(&identity, key, position)?;
            for member in &indexed {
                keys.result_member_write(&identity, member, &part, false)?;
            }
            Ok(())
        })?;
        drop(identity);
        self.remote_files_drop((key, position)).map(Some)
    }

    pub(super) fn result_member_disclosed(
        &self,
        member: &RemoteMember,
        except: &[String],
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.result_member_disclosed(&identity, member, except))
    }
}
