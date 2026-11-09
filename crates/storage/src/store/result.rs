use super::Txn;

use rustc_hash::FxHashSet;

use crate::error::StorageError;
use crate::keyspace::record::Record;
use crate::keyspace::results::{Confirmed, Stamp};
use crate::types::{RemoteMember, ResultEntry, ResultSince};

impl Txn<'_> {
    pub(super) fn result_read(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.result_read(&identity, key))
    }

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

    /// Writes one part of a result, the one `entry.position` names, landed at `landed`; whether
    /// it changed. A part whose stored record has the same digest is unchanged, and is not read
    /// at all. The rows the part it replaces kept are let go of either way
    /// (docs/spec/queries/pagination.yaml, Keep).
    pub(crate) fn result_write(
        &self,
        entry: &ResultEntry,
        landed: Option<i64>,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let holds = self.result_held(entry)?;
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
                keys.result_left_delete(&identity, &entry.key, &entry.position)?;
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
            keys.result_left_delete(&identity, &entry.key, &entry.position)?;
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

    /// Whether the page whose part `entry` is holds each row the part splices in, in order: a
    /// point read of that page's membership, which its own write, staged ahead of this one or
    /// earlier in it, has brought up to date.
    fn result_held(&self, entry: &ResultEntry) -> Result<Vec<bool>, StorageError> {
        let Some(page) = &entry.page else {
            return Ok(Vec::new());
        };
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let Some(held) = keys.membership_page(&identity, page)? else {
                return Ok(vec![false; entry.rows.len()]);
            };
            entry
                .rows
                .iter()
                .map(|row| keys.membership_holds(&identity, held, &row.table, &row.row_id))
                .collect()
        })
    }

    /// Every row the part of the result at `key` at `position` discloses as the store holds it:
    /// the rows it splices in and those it keeps after its page let go of them, beside the part.
    /// Its page's members are its page's membership, which the page's own writes let go of.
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

    /// Has the part of the result at `key` at `position` keep `members`, rows its page lets go of
    /// while the part stands, when the part holds its page's members: the part discloses them
    /// until its next write replaces or drops it, as it did when its page held them.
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
        key: &str,
        live: Option<&dyn Fn(&str) -> bool>,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            for subscription in keys.result_withheld(&identity, key)? {
                let Some(page) = keys.membership_page(&identity, &subscription)? else {
                    return Ok(true);
                };
                for member in keys.withheld(&identity, page)? {
                    if !keys.membership_row_held(
                        &identity,
                        &member.table,
                        &member.server_document_id,
                        live,
                    )? {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        })
    }

    /// Deletes every part of the result at `key`, and every mark of a part whose page left.
    pub(crate) fn result_delete(&self, key: &str) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let positions = self
            .driver
            .keys(&mut |keys| keys.result_positions(&identity, key))?;
        for position in positions {
            self.result_part_delete(key, &position)?;
        }
        self.driver.keys(&mut |keys| {
            for position in keys.results_left(&identity, key)? {
                keys.result_left_delete(&identity, key, &position)?;
            }
            Ok(())
        })
    }

    /// Deletes the part of the result at `key` the page at `position` holds; whether it held one.
    pub(crate) fn result_part_delete(
        &self,
        key: &str,
        position: &str,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let Some(stored) = self.driver.keys(&mut |keys| {
            keys.result_left_delete(&identity, key, position)?;
            keys.result_part_stored(&identity, key, position)
        })?
        else {
            return Ok(false);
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
        Ok(true)
    }

    /// Whether a retained result other than `except` discloses `member`.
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
