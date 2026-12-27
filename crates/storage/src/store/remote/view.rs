use crate::store::receivers::{scoped, subviews};
use crate::store::{Ident, StorageError};

scoped! { Remote, Session, RemoteDoc }

subviews!(Remote { doc: RemoteDoc });

impl RemoteDoc<'_> {
    /// docs/spec/runtime/dispatch.yaml, Readback; docs/spec/sync/peers.yaml, Overlaid
    pub fn rendered(&self, table: &str, local_document_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.room_rowed(table, local_document_id)
        })
    }

    /// docs/spec/queries/watches.yaml, Named; docs/spec/fields/disclosure.yaml, Withheld
    pub fn unstored(&self, table: &str, local_document_id: &str) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.room_withheld(table, local_document_id))
    }
}

/// docs/spec/sync/hosted.yaml, Unwritten
impl Session<'_> {
    #[must_use]
    pub fn open(&self) -> ([u8; 16], u32) {
        self.store.session.read()
    }

    pub fn advance(&self, next: u32) {
        let mut session = self.store.session.lock();
        session.1 = session.1.max(next);
    }

    pub fn follow(&self, session: ([u8; 16], u32)) {
        self.store.session.write(session);
    }
}
