//! docs/spec/sync/peers.yaml, Room

use super::{Author, BTreeMap, BTreeSet, Key, Member};

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Membership {
    Seated,
    Withheld,
}

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Default)]
pub(super) struct Members {
    by_key: BTreeMap<Key, Author>,
    by_author: BTreeMap<Author, Key>,
    accounts: BTreeMap<Key, u32>,
    memberships: BTreeMap<u32, Membership>,
    removed: BTreeSet<Author>,
}

impl Members {
    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn seat(&mut self, members: &[Member]) {
        self.by_key.clear();
        self.by_author.clear();
        self.removed = members
            .iter()
            .flat_map(|member| member.removed.iter().copied())
            .collect();
        let mut memberships = BTreeMap::new();
        for member in members {
            for device in &member.devices {
                self.by_key.insert(device.key, device.author);
                self.by_author.insert(device.author, device.key);
                self.accounts.insert(member.root, device.author.account);
                let held = self
                    .memberships
                    .get(&device.author.account)
                    .copied()
                    .unwrap_or(Membership::Seated);
                memberships.insert(device.author.account, held);
            }
        }
        self.memberships = memberships;
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn withhold(&mut self, withheld: &[u32]) -> Vec<u32> {
        let mut silenced = Vec::new();
        for (place, membership) in &mut self.memberships {
            let now = if withheld.contains(place) {
                Membership::Withheld
            } else {
                Membership::Seated
            };
            if now == Membership::Withheld && *membership == Membership::Seated {
                silenced.push(*place);
            }
            *membership = now;
        }
        silenced
    }

    pub(super) fn withheld(&self, account: u32) -> bool {
        self.memberships.get(&account) == Some(&Membership::Withheld)
    }

    pub(super) fn author(&self, key: &Key) -> Option<Author> {
        self.by_key.get(key).copied()
    }

    pub(super) fn key(&self, author: Author) -> Option<&Key> {
        self.by_author.get(&author)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn removed(&self) -> impl Iterator<Item = &Author> + '_ {
        self.removed.iter()
    }

    pub(super) fn authors(&self) -> impl Iterator<Item = &Author> + '_ {
        self.by_author.keys()
    }

    pub(super) fn devices(&self, account: u32) -> impl Iterator<Item = &Key> + '_ {
        let first = Author { account, device: 0 };
        let last = Author {
            account,
            device: u32::MAX,
        };
        self.by_author.range(first..=last).map(|(_, key)| key)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn seated(&self, root: &Key) -> Option<u32> {
        self.placed(root)
            .filter(|account| self.devices(*account).next().is_some())
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn placed(&self, root: &Key) -> Option<u32> {
        self.accounts.get(root).copied()
    }
}
