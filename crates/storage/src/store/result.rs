use super::{OriginKind, Txn};

use rustc_hash::FxHashSet;

use crate::error::StorageError;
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

    pub(super) fn result_since(
        &self,
        key: &str,
        known: Option<&[u8]>,
    ) -> Result<Option<ResultSince>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.result_since(&identity, key, known))
    }

    pub(crate) fn result_write(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let stored = self.result_read(&entry.key)?;
        if let Some(stored) = &stored {
            if (&stored.skeleton_hash, &stored.rows, &stored.members)
                == (&entry.skeleton_hash, &entry.rows, &entry.members)
            {
                self.origin_remote_result_write(stored)?;
                return Ok(false);
            }
        }
        let before = result_disclosed_rows(stored.as_ref());
        let after = entry.disclosed();
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.result_write(&identity, entry);
            for member in before.difference(&after) {
                keys.result_member_write(&identity, member, &entry.key, false);
            }
            for member in after.difference(&before) {
                keys.result_member_write(&identity, member, &entry.key, true);
            }
            Ok(())
        })?;
        self.origin_remote_result_write(entry)?;
        Ok(true)
    }

    pub(crate) fn result_delete(&self, key: &str) -> Result<(), StorageError> {
        let disclosed = result_disclosed_rows(self.result_read(key)?.as_ref());
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.result_delete(&identity, key);
            for member in &disclosed {
                keys.result_member_write(&identity, member, key, false);
            }
            Ok(())
        })?;
        self.origin_delete(OriginKind::RemoteResult, key.as_bytes())
    }

    /// Whether a retained result other than `except` discloses `member`.
    pub(super) fn result_member_disclosed(
        &self,
        member: &RemoteMember,
        except: Option<&str>,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.result_member_disclosed(&identity, member, except))
    }
}
