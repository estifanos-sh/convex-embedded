use std::net::SocketAddr;

use super::scoped;
use crate::store::StorageError;

scoped! { Book }

/// docs/spec/sync/peers.yaml, Book
impl Book<'_> {
    /// Where the book last found `key`: its local addresses, none when it holds none.
    pub fn read(&self, key: &[u8; 32]) -> Result<Vec<SocketAddr>, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_read(key)))
    }

    /// A resolve reported `addresses`, sorted, for `key`; none is its removal. Answers whether the
    /// book changed.
    pub fn found(&self, key: &[u8; 32], addresses: &[SocketAddr]) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_write(key, addresses)))
    }

    /// A browse started: every local address the book holds is from before it.
    pub fn browsed(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.driver.keys(&mut |keys| {
                keys.book_clear();
                Ok(())
            })
        })
    }

    /// The directory answered `members`, each a key and its home relay, as the devices of
    /// `principal` (docs/spec/sync/peers.yaml, Members). Answers whether the book changed.
    pub fn members(
        &self,
        principal: &str,
        members: &[([u8; 32], Option<String>)],
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.book_members(principal, members))
        })
    }

    /// The keys the directory of `principal` names, in key order.
    pub fn wanted(&self, principal: &str) -> Result<Vec<[u8; 32]>, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| Ok(keys.book_wanted(principal)?.into_keys().collect()))
        })
    }
}
