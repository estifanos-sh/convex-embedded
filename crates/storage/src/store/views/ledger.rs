use super::scoped;
use crate::store::{DeleteResult, StorageError};

scoped! { Ledger }

impl Ledger<'_> {
    pub fn delete(&self, up_to_seq: i64) -> Result<DeleteResult, StorageError> {
        self.store.read(|txn| {
            let max_seq = txn.max_commit_seq()?;
            let bound = up_to_seq.min(max_seq - 1);
            if bound < 1 {
                return Ok(DeleteResult::default());
            }
            let identity = txn.identity_key.read();
            let (commits_deleted, mutations_deleted) = txn.driver.keys(&mut |keys| {
                Ok((
                    keys.commits_delete(&identity, bound)?,
                    keys.mutations_delete(&identity, bound)?,
                ))
            })?;
            Ok(DeleteResult {
                commits_deleted,
                mutations_deleted,
            })
        })
    }
}
