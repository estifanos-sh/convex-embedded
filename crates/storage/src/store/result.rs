use super::{OriginKind, Txn};

use rustc_hash::FxHashSet;

use sha2::{Digest as _, Sha256};

use crate::error::StorageError;
use crate::keyspace::record::Record;
use crate::types::{RemoteMember, ResultEntry, ResultSince};

pub(super) fn result_disclosed_rows(result: Option<&ResultEntry>) -> FxHashSet<RemoteMember> {
    result.map_or_default(ResultEntry::disclosed)
}

impl Txn<'_> {
    pub(super) fn result_read(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.result_read(&identity, key))
    }

    pub(super) fn result_part_read(
        &self,
        key: &str,
        position: &str,
    ) -> Result<Option<ResultEntry>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.result_part_read(&identity, key, position))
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

    /// Writes one part of a result, the one `entry.position` names; whether it changed.
    /// A part whose stored record has the same digest is unchanged, and is not read at all.
    pub(crate) fn result_write(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let record = entry.record(Record::default()).into_bytes();
        let digest: [u8; 32] = Sha256::digest(&record).into();
        let held = self
            .driver
            .keys(&mut |keys| keys.result_part_digest(&identity, &entry.key, &entry.position))?;
        if held == Some(digest) {
            self.driver.keys(&mut |keys| {
                keys.result_left_delete(&identity, &entry.key, &entry.position)?;
                Ok(())
            })?;
            self.origin_remote_result_write(entry)?;
            return Ok(false);
        }
        let stored = match held {
            Some(_) => self
                .driver
                .keys(&mut |keys| keys.result_part_read(&identity, &entry.key, &entry.position))?,
            None => None,
        };
        let before = result_disclosed_rows(stored.as_ref());
        let after = entry.disclosed();
        let part = entry.part();
        let mut record = Some(record);
        self.driver.keys(&mut |keys| {
            keys.result_write(&identity, entry, record.take().unwrap_or_default(), &digest)?;
            keys.result_left_delete(&identity, &entry.key, &entry.position)?;
            for member in before.difference(&after) {
                keys.result_member_write(&identity, member, &part, false)?;
            }
            for member in after.difference(&before) {
                keys.result_member_write(&identity, member, &part, true)?;
            }
            Ok(())
        })?;
        self.origin_remote_result_write(entry)?;
        Ok(true)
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
            keys.result_part_read(&identity, key, position)
        })?
        else {
            return Ok(false);
        };
        let part = stored.part();
        let disclosed = stored.disclosed();
        self.driver.keys(&mut |keys| {
            keys.result_part_delete(&identity, key, position)?;
            keys.result_left_delete(&identity, key, position)?;
            for member in &disclosed {
                keys.result_member_write(&identity, member, &part, false)?;
            }
            Ok(())
        })?;
        self.origin_delete(OriginKind::RemoteResult, part.as_bytes())?;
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
