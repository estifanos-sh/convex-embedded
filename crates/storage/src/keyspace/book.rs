//! docs/spec/sync/peers.yaml, Book, Members, Homes
//! docs/spec/storage/layout.md, Book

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

/// docs/spec/sync/peers.yaml, Members
#[derive(Clone, PartialEq, Eq)]
pub struct Member {
    pub relay: Option<String>,
    pub index: u32,
}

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
    StorageError::corrupt(
        "an address book entry",
        "an address book entry holds a partial address".to_owned(),
    )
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

    pub(crate) fn book_read(&self, key: &[u8; 32]) -> Result<Vec<SocketAddr>, StorageError> {
        let mut found = Ok(Vec::new());
        self.read_with(self.book_key(key), &mut |bytes| found = decode(bytes))?;
        found
    }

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

    pub(crate) fn book_clear(&mut self) -> Result<(), StorageError> {
        let addresses = self.table(Table::Book).tag(ADDRESSES);
        self.clear_held(&addresses)
    }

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
            self.book_put(principal, key, member);
            changed = true;
        }
        for key in held.keys() {
            self.book_drop(principal, key);
            changed = true;
        }
        Ok(changed)
    }

    /// docs/spec/sync/peers.yaml, Book
    pub(crate) fn book_moved(
        &mut self,
        principal: &str,
        members: &[([u8; 32], Member)],
        gone: &[[u8; 32]],
    ) -> Result<bool, StorageError> {
        let mut changed = false;
        for (key, member) in members {
            if self.book_member(principal, key)?.as_ref() != Some(member) {
                self.book_put(principal, key, member);
                changed = true;
            }
        }
        for key in gone {
            if self.book_member(principal, key)?.is_some() {
                self.book_drop(principal, key);
                changed = true;
            }
        }
        Ok(changed)
    }

    pub(crate) fn book_member(
        &self,
        principal: &str,
        key: &[u8; 32],
    ) -> Result<Option<Member>, StorageError> {
        self.decoded(self.book_principal(principal).fixed(key), |bytes| {
            let mut values = Values::new(bytes);
            let relay = values.opt_text()?;
            let index = u32::try_from(values.int()?).map_err(|_| truncated())?;
            Ok(Member { relay, index })
        })
    }

    fn book_put(&mut self, principal: &str, key: &[u8; 32], member: &Member) {
        let at = self.book_principal(principal).fixed(key).into_bytes();
        let relay = member.relay.as_deref();
        let record = Record::with_capacity(relay.map_or_default(str::len) + 9)
            .opt_text(relay)
            .int(i64::from(member.index));
        self.write(at, record.into_bytes());
    }

    fn book_drop(&mut self, principal: &str, key: &[u8; 32]) {
        let at = self.book_principal(principal).fixed(key).into_bytes();
        self.delete(at);
        let addresses = self.book_key(key).into_bytes();
        self.delete(addresses);
    }
}
