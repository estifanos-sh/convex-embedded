use std::net::SocketAddr;

use super::scoped;
use crate::keyspace::book::Member;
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

    /// The directory answered `members`, each a key, its home relay and its index, as the devices of
    /// `principal` (docs/spec/sync/peers.yaml, Members). Answers whether the book changed.
    pub fn members(
        &self,
        principal: &str,
        members: &[([u8; 32], Member)],
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.book_members(principal, members))
        })
    }

    /// The relay URLs the deployment's directory last named, in its order.
    pub fn relays(&self) -> Result<Vec<String>, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_relays()))
    }

    /// The directory answered `relays`. Answers whether the book changed.
    pub fn relayed(&self, relays: &[String]) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_relayed(relays)))
    }

    /// The room co-members' devices the directory answered for the audience `root`, each key with
    /// its home relay (docs/spec/sync/peers.yaml, Homes).
    pub fn homes(
        &self,
        root: &str,
    ) -> Result<std::collections::BTreeMap<[u8; 32], Option<String>>, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_homes(root)))
    }

    /// The directory answered `homes` for the audience `root`. Answers whether the book changed.
    pub fn homed(
        &self,
        root: &str,
        homes: &[([u8; 32], Option<String>)],
    ) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_homed(root, homes)))
    }

    /// The keys the directory of `principal` names, each with its home relay and index, in key
    /// order.
    pub fn wanted(
        &self,
        principal: &str,
    ) -> Result<std::collections::BTreeMap<[u8; 32], Member>, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_wanted(principal)))
    }
}
