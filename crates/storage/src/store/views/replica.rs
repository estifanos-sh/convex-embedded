use super::scoped;
use crate::store::StorageError;

scoped! { Replica }

impl Replica<'_> {
    #[doc(hidden)]
    pub fn id(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_id()
    }

    /// The root this identity's replica was first minted as, which every rotation keeps: every
    /// push carries it, and the deployment binds the id prefixes the replica inserts under to it.
    pub fn root(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_root()
    }

    /// Replace this identity's replica id with a fresh one, keeping its root. The deployment
    /// scopes counters and reclamation by replica, so a store restored from an older copy of
    /// itself takes a new id once a push of it is answered reclaimed, rather than reuse counters
    /// the deployment has already consumed: every record it holds unresolved goes again under the
    /// fresh id's writer, counted from 0 on the wire, and it holds no pin. It is refused while a
    /// record its push answered awaits its entries, which only the writer that pushed it can take
    /// as its own.
    pub fn rotate(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_rotate()
    }
}
