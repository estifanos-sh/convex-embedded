use super::scoped;
use crate::store::StorageError;

scoped! { Replica }

impl Replica<'_> {
    #[doc(hidden)]
    pub fn id(&self) -> Result<[u8; 16], StorageError> {
        self.store.lock().replica_id()
    }
}
