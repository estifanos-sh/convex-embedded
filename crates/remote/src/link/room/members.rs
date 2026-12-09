//! docs/spec/sync/peers.yaml, Room

use super::{Author, BTreeMap, Key, Member};

/// docs/spec/sync/peers.yaml, Room
#[derive(Default)]
pub(super) struct Members {
    by_key: BTreeMap<Key, Author>,
    by_author: BTreeMap<Author, Key>,
    accounts: BTreeMap<Key, u32>,
}

impl Members {
    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn seat(&mut self, members: &[Member]) {
        self.by_key.clear();
        self.by_author.clear();
        for member in members {
            for device in &member.devices {
                self.by_key.insert(device.key, device.author);
                self.by_author.insert(device.author, device.key);
                self.accounts.insert(member.root, device.author.account);
            }
        }
    }

    pub(super) fn author(&self, key: &Key) -> Option<Author> {
        self.by_key.get(key).copied()
    }

    pub(super) fn key(&self, author: &Author) -> Option<&Key> {
        self.by_author.get(author)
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
