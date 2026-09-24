use super::scoped;
use crate::store::StorageError;

scoped! { Replica }

impl Replica<'_> {
    #[doc(hidden)]
    pub fn id(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_id()
    }

    /// Replace this identity's replica id with a fresh one. The deployment scopes commit
    /// sequences and reclamation by replica, so a store restored from an older copy of itself
    /// takes a new id rather than reuse sequences the deployment has already consumed.
    pub fn rotate(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_rotate()
    }
}
