//! docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Learned

use std::collections::BTreeSet;

use storage::StorageError;
use storage::room::{Departed, Room};

use super::draft::Draft;
use super::peer::Heads;
use super::{Moved, Stream};
use crate::link::Key;

impl Stream {
    /// docs/spec/sync/peers.yaml, Room
    pub fn withhold(&mut self, withheld: &[u32]) {
        let withheld: BTreeSet<u32> = withheld
            .iter()
            .copied()
            .filter(|place| self.members.devices(*place).next().is_some())
            .collect();
        let silenced: Vec<u32> = withheld.difference(&self.withheld).copied().collect();
        self.withheld = withheld;
        for account in silenced {
            self.silence_links(account);
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn removed_root(&mut self, root: &Key) -> Result<Option<Moved>, StorageError> {
        let Some(&account) = self.places.get(root) else {
            return Ok(None);
        };
        let moved = self
            .lend(|_, order| order.room.remove(Departed::Account(account)))?
            .1;
        self.silence_links(account);
        Ok(Some(moved))
    }

    /// docs/spec/sync/peers.yaml, Room, Fingers
    fn silence_links(&mut self, account: u32) {
        for peer in self.links.values_mut() {
            if peer.author.account == account {
                peer.heads = Heads::Idle;
            }
        }
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn withholds(&self, room: &Room, account: u32) -> bool {
        self.withheld.contains(&account) || room.withholds(account)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn reaches(&self, room: &Room, link: u32) -> bool {
        self.connected(link)
            && self
                .stream
                .links
                .get(&link)
                .is_some_and(|peer| !self.withholds(room, peer.author.account))
    }
}
