use crate::store::receivers::{scoped, subviews};
use crate::store::{Ident, StorageError};

scoped! { Remote, RemoteDoc }

subviews!(Remote { doc: RemoteDoc });

impl RemoteDoc<'_> {
    /// docs/spec/runtime/dispatch.yaml, Readback; docs/spec/sync/peers.yaml, Overlaid
    pub fn rendered(&self, table: &str, local_document_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.room_rowed(table, local_document_id)
        })
    }
}
