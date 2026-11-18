//! The address book, which outlives every generation: where each peer's key was last found
//! (docs/spec/sync/peers.yaml, Book).
//!
//! - entries: `[Book][key]` → the local addresses, each its IPv6 address (an IPv4 one mapped) and
//!   its port, 18 bytes.

use std::net::{IpAddr, Ipv6Addr, SocketAddr};

use super::Keys;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;

/// Addresses as the book and its host inputs carry them: each 16 bytes of IPv6, an IPv4 address
/// mapped, and a big-endian port.
pub struct Addresses;

impl Addresses {
    const WIDTH: usize = 18;

    #[must_use]
    pub fn encode(addresses: &[SocketAddr]) -> Vec<u8> {
        let mut packed = Vec::with_capacity(addresses.len() * Self::WIDTH);
        for address in addresses {
            let ip = match address.ip() {
                IpAddr::V4(v4) => v4.to_ipv6_mapped(),
                IpAddr::V6(v6) => v6,
            };
            packed.extend_from_slice(&ip.octets());
            packed.extend_from_slice(&address.port().to_be_bytes());
        }
        packed
    }

    /// The addresses `packed` holds, `None` when it ends inside one.
    #[must_use]
    pub fn decode(packed: &[u8]) -> Option<Vec<SocketAddr>> {
        let mut addresses = Vec::with_capacity(packed.len() / Self::WIDTH);
        for address in packed.chunks(Self::WIDTH) {
            let (ip, port) = address.split_first_chunk::<16>()?;
            let port = <[u8; 2]>::try_from(port).ok()?;
            addresses.push(SocketAddr::new(
                Ipv6Addr::from(*ip).to_canonical(),
                u16::from_be_bytes(port),
            ));
        }
        Some(addresses)
    }
}

fn decode(bytes: &[u8]) -> Result<Vec<SocketAddr>, StorageError> {
    Addresses::decode(Values::new(bytes).bytes()?).ok_or_else(truncated)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn truncated() -> StorageError {
    StorageError::IncompatibleStore("an address book entry holds a partial address".to_owned())
}

impl Keys<'_> {
    fn book_key(&self, key: &[u8; 32]) -> Key {
        self.table(Table::Book).fixed(key)
    }

    /// The local addresses the book holds for `key`.
    pub(crate) fn book_read(&self, key: &[u8; 32]) -> Result<Vec<SocketAddr>, StorageError> {
        let mut found = Ok(Vec::new());
        self.read_with(self.book_key(key), &mut |bytes| found = decode(bytes))?;
        found
    }

    /// Sets `key`'s local addresses to `addresses`, deleting its entry when they are none; answers
    /// whether the book changed, writing nothing when it did not.
    pub(crate) fn book_write(
        &mut self,
        key: &[u8; 32],
        addresses: &[SocketAddr],
    ) -> Result<bool, StorageError> {
        let held = self.book_read(key)?;
        if held == addresses {
            return Ok(false);
        }
        let entry = self.book_key(key).into_bytes();
        if addresses.is_empty() {
            self.delete(entry);
        } else {
            let packed = Addresses::encode(addresses);
            let record = Record::with_capacity(packed.len() + 2).bytes(&packed);
            self.write(entry, record.into_bytes());
        }
        Ok(true)
    }

    /// Drops every local address the book holds.
    pub(crate) fn book_clear(&mut self) {
        let table = self.table(Table::Book);
        self.clear(&table);
    }
}
