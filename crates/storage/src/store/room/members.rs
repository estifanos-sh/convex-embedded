//! docs/spec/sync/peers.yaml, Room

use sequence::room::Author;

use super::key::FrameId;
use super::state::Room;

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Departed {
    Account(u32),
    Device(Author),
}

impl Departed {
    fn first(self) -> Author {
        match self {
            Self::Account(account) => Author { account, device: 0 },
            Self::Device(author) => author,
        }
    }

    fn holds(self, author: Author) -> bool {
        match self {
            Self::Account(account) => author.account == account,
            Self::Device(device) => author == device,
        }
    }
}

impl Room {
    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn gone(&self, author: Author) -> bool {
        self.removed.contains(&Departed::Account(author.account))
            || self.removed.contains(&Departed::Device(author))
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn remove(&mut self, departed: Departed) {
        if !self.removed.insert(departed) {
            return;
        }
        let keys: Vec<FrameId> = self
            .frames
            .range(FrameId::first(departed.first())..)
            .map(|(id, _)| *id)
            .take_while(|id| departed.holds(id.author))
            .collect();
        for id in keys {
            self.unplace(id);
            self.unsettled.insert(id);
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn delete(&mut self, statement: [u8; 32], account: u32, entry: Vec<u8>) {
        self.deletes.insert(statement, (account, entry));
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn undelete(&mut self, account: u32) -> Vec<[u8; 32]> {
        let dropped: Vec<[u8; 32]> = self
            .deletes
            .iter()
            .filter(|(_, (held, _))| *held == account)
            .map(|(statement, _)| *statement)
            .collect();
        for statement in &dropped {
            self.deletes.remove(statement);
        }
        dropped
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn deletes(&self) -> impl Iterator<Item = (&[u8; 32], u32, &[u8])> + '_ {
        self.deletes
            .iter()
            .map(|(statement, (account, entry))| (statement, *account, entry.as_slice()))
    }

    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn withholds(&self, account: u32) -> bool {
        self.removed.contains(&Departed::Account(account))
            || self.deletes.values().any(|(held, _)| *held == account)
    }
}
