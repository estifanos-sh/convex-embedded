//! docs/spec/sync/peers.yaml, Room

use storage::StorageError;
use storage::room::Departed;

use super::{Moved, Stream};
use crate::link::Key;

impl Stream {
    /// docs/spec/sync/peers.yaml, Room
    pub fn removed_root(&mut self, root: &Key) -> Result<Option<Moved>, StorageError> {
        let Some(&account) = self.places.get(root) else {
            return Ok(None);
        };
        let moved = self
            .lend(|_, order| order.room.remove(Departed::Account(account)))?
            .1;
        Ok(Some(moved))
    }
}
