use std::net::SocketAddr;

use crate::keyspace::book::Member;
use crate::store::StorageError;
use crate::store::receivers::{Rooms, Stepped};

/// docs/spec/sync/peers.yaml, Book
impl Rooms<'_, Stepped> {
    pub fn addresses(&self, key: &[u8; 32]) -> Result<Vec<SocketAddr>, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_read(key)))
    }

    pub fn found(&self, key: &[u8; 32], addresses: &[SocketAddr]) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_write(key, addresses)))
    }

    pub fn browsed(&self) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_clear()))
    }

    /// docs/spec/sync/peers.yaml, Members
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

    /// docs/spec/sync/peers.yaml, Book
    pub fn moved(
        &self,
        principal: &str,
        members: &[([u8; 32], Member)],
        gone: &[[u8; 32]],
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.book_moved(principal, members, gone))
        })
    }

    /// docs/spec/sync/peers.yaml, Members
    pub fn member(&self, principal: &str, key: &[u8; 32]) -> Result<Option<Member>, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.book_member(principal, key))
        })
    }

    pub fn relays(&self) -> Result<Vec<String>, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_relays()))
    }

    pub fn relayed(&self, relays: &[String]) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_relayed(relays)))
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub fn homes(
        &self,
        root: &str,
    ) -> Result<std::collections::BTreeMap<[u8; 32], Option<String>>, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_homes(root)))
    }

    pub fn homed(
        &self,
        root: &str,
        homes: &[([u8; 32], Option<String>)],
    ) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_homed(root, homes)))
    }

    pub fn wanted(
        &self,
        principal: &str,
    ) -> Result<std::collections::BTreeMap<[u8; 32], Member>, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.book_wanted(principal)))
    }
}
