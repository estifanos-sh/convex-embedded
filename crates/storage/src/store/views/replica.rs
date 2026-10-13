use super::scoped;
use crate::store::StorageError;

scoped! { Replica }

impl Replica<'_> {
    #[doc(hidden)]
    pub fn id(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_id()
    }

    /// The root this identity's replica was first minted as, which every rotation keeps: the
    /// deployment binds the actors and id prefixes the replica authors under to it.
    pub fn root(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_root()
    }

    /// The deployment this store replicates with, by origin: every partition's records are named
    /// by the writer its replica id and this origin derive. The partition the store stands in is
    /// bound at once, so a store that once knew its deployment keeps naming its records by it
    /// when it later opens without one; any other is bound the first time it authors.
    pub fn bind(&self, origin: &str) -> Result<(), StorageError> {
        *self.store.origin.lock() = Some(origin.to_owned());
        self.store.lock().fields_writer()
    }

    /// Replace this identity's replica id with a fresh one. The deployment scopes commit
    /// sequences and reclamation by replica, so a store restored from an older copy of itself
    /// takes a new id rather than reuse sequences the deployment has already consumed.
    pub fn rotate(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_rotate()
    }
}
