//! docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Learned

use std::collections::BTreeSet;

use storage::StorageError;
use storage::room::{DELETED, Departed, Fact, Keep, Order, Room};
use value::{Digest, Writer};

use super::draft::Draft;
use super::message::Message;
use super::peer::Heads;
use super::types::Deletion;
use super::{Moved, Stream};
use crate::link::Key;

/// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Learned
enum Held {
    Refused,
    Already,
    New([u8; 32]),
}

impl Stream {
    /// docs/spec/sync/keys.yaml, Learned
    pub fn deleted(
        &mut self,
        root: &Key,
        at: u32,
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Result<Moved, StorageError> {
        Ok(self
            .lend(|draft, order| {
                let held = draft.members.seated(root).is_some_and(|account| {
                    order.room.deletes().any(|(_, held, _)| held == account)
                });
                if held {
                    return;
                }
                let me = order.room.me();
                let statement = Deletion::statement(draft.name(), root, at, me);
                let deletion = Deletion {
                    root: *root,
                    at,
                    remover: me,
                    signature: sign(&statement),
                };
                draft.deleting(order, &deletion);
            })?
            .1)
    }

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
            .lend(|_, order| {
                order.room.remove(Departed::Account(account));
                for statement in order.room.undelete(account) {
                    Draft::delete_kept(order, statement);
                }
            })?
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
    pub(super) fn deleting(&mut self, order: &mut Order<'_, '_>, deletion: &Deletion) {
        let Held::New(statement) = self.hold(order.room, deletion) else {
            return;
        };
        Self::delete_kept(order, statement);
        self.broadcast(
            order.room,
            None,
            &Message::Delete {
                deletion: deletion.clone(),
            },
        );
    }

    fn hold(&mut self, room: &mut Room, deletion: &Deletion) -> Held {
        let statement =
            Deletion::statement(self.name(), &deletion.root, deletion.at, deletion.remover);
        let Some(account) = self.members.seated(&deletion.root) else {
            return Held::Refused;
        };
        if !self
            .members
            .key(deletion.remover)
            .is_some_and(|key| seal::roomed_by(key, &statement, &deletion.signature))
        {
            return Held::Refused;
        }
        if room.deletes().any(|(_, held, _)| held == account) {
            return Held::Already;
        }
        let mut entry = Writer::new();
        Message::Delete {
            deletion: deletion.clone(),
        }
        .body(&mut entry);
        room.delete(statement, account, entry.finish());
        self.silence(account);
        Held::New(statement)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn rehold(&mut self, order: &mut Order<'_, '_>, deletion: &Deletion) {
        if matches!(
            self.hold(order.room, deletion),
            Held::Refused | Held::Already
        ) {
            let statement =
                Deletion::statement(self.name(), &deletion.root, deletion.at, deletion.remover);
            if !order.room.deletes().any(|(held, ..)| *held == statement) {
                Self::delete_kept(order, statement);
            }
        }
    }

    /// docs/spec/storage/durability.md, Marker
    fn delete_kept(order: &Order<'_, '_>, statement: [u8; 32]) {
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

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn deletions(&self, room: &Room) -> Vec<Deletion> {
        room.deletes()
            .filter_map(|(.., entry)| match Message::decode(entry, self.name()) {
                Ok(Message::Delete { deletion }) => Some(deletion),
                _ => None,
            })
            .collect()
    }
}
