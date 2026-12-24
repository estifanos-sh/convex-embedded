//! docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Learned

use storage::room::{DELETED, Departed, Fact, Keep, Order, Room};

use super::reading::{Draft, Effect as Change};
use super::types::{Deletion, Message};
use super::wired::Wired;
use super::{Deleted, Digest, Key, Moved, Out, Stream, Writer};

impl Stream {
    /// docs/spec/sync/keys.yaml, Learned
    pub fn deleted(
        &mut self,
        root: &Key,
        at: u32,
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Result<Moved, storage::StorageError> {
        Ok(self
            .lend(|stream, order| {
                let held = stream.members.seated(root).is_some_and(|account| {
                    order.room.deletes().any(|(_, held, _)| held == account)
                });
                if held {
                    return;
                }
                let me = order.room.me();
                let statement = Deletion::statement(&stream.name, root, at, me);
                let deletion = Deletion {
                    root: *root,
                    at,
                    remover: me,
                    signature: sign(&statement),
                };
                stream.deleting(order, &deletion);
            })?
            .1)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn delete(&mut self, deletion: &Deletion) -> Result<bool, storage::StorageError> {
        Ok(self
            .lend(|stream, order| stream.deleting(order, deletion))?
            .0)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn deleting(&mut self, order: &mut Order<'_, '_>, deletion: &Deletion) -> bool {
        let statement = match self.held(order.room, deletion) {
            Deleted::Refused => return false,
            Deleted::Held => return true,
            Deleted::New(statement) => statement,
        };
        Self::delete_kept(order, statement);
        let links: Vec<u32> = self
            .links
            .iter()
            .filter(|(_, far)| !self.withholds(order.room, far.author.account))
            .map(|(link, _)| *link)
            .collect();
        for link in links {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Delete {
                    deletion: deletion.clone(),
                }),
            });
        }
        true
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn held(&mut self, room: &mut Room, deletion: &Deletion) -> Deleted {
        let statement =
            Deletion::statement(&self.name, &deletion.root, deletion.at, deletion.remover);
        let Some(account) = self.members.seated(&deletion.root) else {
            return Deleted::Refused;
        };
        let signed = self
            .members
            .key(deletion.remover)
            .is_some_and(|key| seal::roomed_by(key, &statement, &deletion.signature));
        if !signed {
            self.counts.forged += 1;
            return Deleted::Refused;
        }
        if room.deletes().any(|(_, held, _)| held == account) {
            return Deleted::Held;
        }
        let mut out = Writer::new();
        Wired::Message(Message::Delete {
            deletion: deletion.clone(),
        })
        .body(&mut out);
        room.delete(statement, account, out.finish());
        self.out.edit(Change::Silence(account));
        Deleted::New(statement)
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Room, Fingers
    pub(super) fn silence(&mut self, account: u32) {
        for (link, far) in &self.links {
            if far.author.account == account {
                self.heads.closed(*link);
            }
        }
    }
}

impl Draft<'_> {
    /// docs/spec/storage/durability.md, Marker
    pub(super) fn delete_kept(order: &Order<'_, '_>, statement: [u8; 32]) {
        let entry = order
            .room
            .deletes()
            .find(|(held, ..)| **held == statement)
            .map(|(.., entry)| entry.to_vec());
        order.facts.keep(
            &Keep {
                frames: Vec::new(),
                facts: vec![Fact {
                    kind: DELETED,
                    key: statement.to_vec(),
                    entry,
                }],
            },
            order.room.me(),
        );
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn withholds(&self, room: &Room, account: u32) -> bool {
        self.members.withheld(account) || room.withholds(account)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn deletions(&self, room: &Room) -> Vec<Deletion> {
        room.deletes()
            .filter_map(|(.., entry)| match Wired::decode(entry, &self.name) {
                Ok(Wired::Message(Message::Delete { deletion })) => Some(deletion),
                _ => None,
            })
            .collect()
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Room
    pub fn withhold(&mut self, withheld: &[u32]) {
        for account in self.members.withhold(withheld) {
            self.silence(account);
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn removed(&mut self, account: u32) -> Result<Moved, storage::StorageError> {
        let moved = self
            .lend(|_, order| {
                order.room.remove(Departed::Account(account));
                for statement in order.room.undelete(account) {
                    Draft::delete_kept(order, statement);
                }
            })?
            .1;
        self.silence(account);
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn removed_root(&mut self, root: &Key) -> Result<Option<Moved>, storage::StorageError> {
        self.members
            .placed(root)
            .map(|account| self.removed(account))
            .transpose()
    }
}
