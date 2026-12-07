//! The address book: the deployment's directory members and where each was last found
//! (docs/spec/sync/peers.yaml, Book, Members).
//!
//! - addresses: `[Book][0][key]` → the local addresses, each its IPv6 address (an IPv4 one mapped)
//!   and its port, 18 bytes;
//! - members: `[Book][1][principal][key]` → the member's home relay, when it has one, and its
//!   author index, under the partition key of the principal whose directory names it;
//! - relays: `[Book][2]` → the relay URLs the deployment's directory answer named, in its order;
//! - homes: `[Book][3][root][key]` → the home relay, when it has one, of a room co-member's device,
//!   under the audience keyring root whose member asked it (docs/spec/sync/peers.yaml, Homes).

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::ops::{Bound, ControlFlow};

use super::Keys;
use super::key::{Fields, Key};
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;

const ADDRESSES: u8 = 0;
const MEMBERS: u8 = 1;
const RELAYS: u8 = 2;
const HOMES: u8 = 3;

/// A directory member as the book holds it: its home relay, when it has one, and the author index
/// the directory assigned its key (docs/spec/sync/peers.yaml, Members).
#[derive(Clone, PartialEq, Eq)]
pub struct Member {
    pub relay: Option<String>,
    pub index: u32,
}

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
        self.table(Table::Book).tag(ADDRESSES).fixed(key)
    }

    fn book_principal(&self, principal: &str) -> Key {
        self.table(Table::Book).tag(MEMBERS).text(principal)
    }

    fn book_room(&self, root: &str) -> Key {
        self.table(Table::Book).tag(HOMES).text(root)
    }

    /// The room co-members' devices the directory answered for the audience `root`, each key with
    /// its home relay, in key order.
    pub(crate) fn book_homes(
        &self,
        root: &str,
    ) -> Result<BTreeMap<[u8; 32], Option<String>>, StorageError> {
        let prefix = self.book_room(root);
        let (lower, upper) = (prefix.as_bytes().to_vec(), prefix.end());
        let skip = lower.len();
        let mut homes = BTreeMap::new();
        let mut failed = None;
        self.visit(
            Bound::Included(&lower),
            Bound::Excluded(&upper),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, bytes| {
                let decoded = Fields::new(key, skip)
                    .fixed(32)
                    .and_then(|key| <[u8; 32]>::try_from(key).map_err(|_| truncated()))
                    .and_then(|key| Ok((key, Values::new(bytes).opt_text()?)));
                match decoded {
                    Ok((key, relay)) => {
                        homes.insert(key, relay);
                        ControlFlow::Continue(())
                    }
                    Err(error) => {
                        failed = Some(error);
                        ControlFlow::Break(())
                    }
                }
            },
        )?;
        failed.map_or(Ok(homes), Err)
    }

    /// Takes `homes` as the audience `root`'s co-members' devices, whole: a key the answer no
    /// longer names goes, each named one holds its relay. Answers whether the book changed,
    /// writing nothing when it did not.
    pub(crate) fn book_homed(
        &mut self,
        root: &str,
        homes: &[([u8; 32], Option<String>)],
    ) -> Result<bool, StorageError> {
        let mut held = self.book_homes(root)?;
        let mut changed = false;
        for (key, relay) in homes {
            if held.remove(key).is_some_and(|held| held == *relay) {
                continue;
            }
            let at = self.book_room(root).fixed(key).into_bytes();
            let relay = relay.as_deref();
            let record = Record::with_capacity(relay.map_or_default(str::len) + 4).opt_text(relay);
            self.write(at, record.into_bytes());
            changed = true;
        }
        for key in held.keys() {
            let at = self.book_room(root).fixed(key).into_bytes();
            self.delete(at);
            changed = true;
        }
        Ok(changed)
    }

    /// The relay URLs the directory last answered, none before its first answer.
    pub(crate) fn book_relays(&self) -> Result<Vec<String>, StorageError> {
        let mut found = Ok(Vec::new());
        self.read_with(self.table(Table::Book).tag(RELAYS), &mut |bytes| {
            let mut values = Values::new(bytes);
            found = values
                .count()
                .and_then(|count| (0..count).map(|_| values.text()).collect());
        })?;
        found
    }

    /// The directory answered `relays`; answers whether the book changed, writing nothing when it
    /// did not.
    pub(crate) fn book_relayed(&mut self, relays: &[String]) -> Result<bool, StorageError> {
        if self.book_relays()? == relays {
            return Ok(false);
        }
        let at = self.table(Table::Book).tag(RELAYS).into_bytes();
        let mut record =
            Record::with_capacity(relays.iter().map(|relay| relay.len() + 4).sum::<usize>() + 9)
                .count(relays.len());
        for relay in relays {
            record = record.text(relay);
        }
        self.write(at, record.into_bytes());
        Ok(true)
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

    /// Drops every local address the book holds, keeping its members.
    pub(crate) fn book_clear(&mut self) {
        let addresses = self.table(Table::Book).tag(ADDRESSES);
        self.clear(&addresses);
    }

    /// The members the directory of `principal` names, each key with its home relay.
    pub(crate) fn book_wanted(
        &self,
        principal: &str,
    ) -> Result<BTreeMap<[u8; 32], Member>, StorageError> {
        let prefix = self.book_principal(principal);
        let (lower, upper) = (prefix.as_bytes().to_vec(), prefix.end());
        let skip = lower.len();
        let mut members = BTreeMap::new();
        let mut failed = None;
        self.visit(
            Bound::Included(&lower),
            Bound::Excluded(&upper),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, bytes| {
                let decoded = Fields::new(key, skip)
                    .fixed(32)
                    .and_then(|key| <[u8; 32]>::try_from(key).map_err(|_| truncated()))
                    .and_then(|key| {
                        let mut values = Values::new(bytes);
                        let relay = values.opt_text()?;
                        let index = u32::try_from(values.int()?).map_err(|_| truncated())?;
                        Ok((key, Member { relay, index }))
                    });
                match decoded {
                    Ok((key, member)) => {
                        members.insert(key, member);
                        ControlFlow::Continue(())
                    }
                    Err(error) => {
                        failed = Some(error);
                        ControlFlow::Break(())
                    }
                }
            },
        )?;
        failed.map_or(Ok(members), Err)
    }

    /// Takes `members`, each a key and its home relay, as the directory of `principal`: a member
    /// the directory no longer names goes, with the addresses found for it, and each member holds
    /// its relay. Answers whether the book changed, writing nothing when it did not.
    pub(crate) fn book_members(
        &mut self,
        principal: &str,
        members: &[([u8; 32], Member)],
    ) -> Result<bool, StorageError> {
        let mut held = self.book_wanted(principal)?;
        let mut changed = false;
        for (key, member) in members {
            if held.remove(key).is_some_and(|held| held == *member) {
                continue;
            }
            let at = self.book_principal(principal).fixed(key).into_bytes();
            let relay = member.relay.as_deref();
            let record = Record::with_capacity(relay.map_or_default(str::len) + 9)
                .opt_text(relay)
                .int(i64::from(member.index));
            self.write(at, record.into_bytes());
            changed = true;
        }
        for key in held.keys() {
            let at = self.book_principal(principal).fixed(key).into_bytes();
            self.delete(at);
            let addresses = self.book_key(key).into_bytes();
            self.delete(addresses);
            changed = true;
        }
        Ok(changed)
    }
}
