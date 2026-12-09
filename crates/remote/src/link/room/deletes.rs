//! Membership deletes: held, signed, streamed and applied.

use storage::room::{DELETED, Fact, Keep, Order, Room};

use super::types::{Deletion, Message};
use super::wired::Wired;
use super::{Deleted, Digest, Key, Out, Stream, Writer};

impl Stream {
    /// docs/spec/sync/keys.yaml, Added: this end's own run deleted the membership row of the
    /// account `root` at the audience log's length `at`: the delete, signed by `sign` (the device
    /// key's signature of a digest), withholds every frame from that account at once and rides
    /// every frame this end writes until the log orders the `Remove`.
    pub fn deleted(&mut self, root: &Key, at: u32, sign: &mut dyn FnMut(&Digest) -> [u8; 64]) {
        self.lend(|stream, order| {
            let held = stream
                .members
                .seated(root)
                .is_some_and(|account| order.room.deletes().any(|(_, held, _)| held == account));
            if held {
                return;
            }
            let statement = Deletion::statement(&stream.name, root, at, stream.me);
            let deletion = Deletion {
                root: *root,
                at,
                remover: stream.me,
                signature: sign(&statement),
            };
            stream.deleting(order, &deletion);
        });
    }

    /// docs/spec/sync/peers.yaml, Room: a membership delete in its signed form, this end's own or
    /// a link's, held where its remover is a device the room's logs seat, its signature that
    /// device key's, and its account one the logs seat that no delete held here removes yet; it
    /// withholds every frame from that account at once and streams on to every link. Answers
    /// whether it was held: a delete that fails a check is never held, so no member makes an end
    /// withhold an account by its word alone. One event, which keeps the delete.
    pub fn delete(&mut self, deletion: &Deletion) -> bool {
        self.lend(|stream, order| stream.deleting(order, deletion))
            .unwrap_or_default()
    }

    /// [`Self::delete`] in the event under way.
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

    /// docs/spec/sync/peers.yaml, Room: `deletion` checked as [`Self::delete`] checks it and held
    /// in the room's order, withholding its account at once.
    pub(super) fn held(&mut self, room: &mut Room, deletion: &Deletion) -> Deleted {
        let statement =
            Deletion::statement(&self.name, &deletion.root, deletion.at, deletion.remover);
        let Some(account) = self.members.seated(&deletion.root) else {
            return Deleted::Refused;
        };
        let signed = self
            .members
            .key(&deletion.remover)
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
        self.silence(account);
        Deleted::New(statement)
    }

    /// The heads queued for `account`'s links are dropped: the next acknowledgement would send them
    /// to an account every frame is withheld from.
    pub(super) fn silence(&mut self, account: u32) {
        for (link, far) in &self.links {
            if far.author.account == account {
                self.heads.closed(*link);
            }
        }
    }

    /// docs/spec/storage/durability.md, Marker
    pub(super) fn delete_kept(order: &Order<'_, '_>, statement: [u8; 32]) {
        let entry = order
            .room
            .deletes()
            .find(|(held, ..)| **held == statement)
            .map(|(.., entry)| entry.to_vec());
        order.facts.keep(&Keep {
            frames: Vec::new(),
            facts: vec![Fact {
                kind: DELETED,
                key: statement.to_vec(),
                entry,
            }],
        });
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn withholds(&self, room: &Room, account: u32) -> bool {
        self.withheld.contains(&account) || room.withholds(account)
    }

    /// docs/spec/sync/peers.yaml, Room: each delete the room's order holds, in its signed form.
    pub(super) fn deletions(&self, room: &Room) -> Vec<Deletion> {
        room.deletes()
            .filter_map(|(.., entry)| match Wired::decode(entry, &self.name) {
                Ok(Wired::Message(Message::Delete { deletion })) => Some(deletion),
                _ => None,
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Room: this end holds a membership delete of `account` whose
    /// digest no frame brought it: every frame is withheld from that account at once.
    pub fn withhold(&mut self, account: u32) {
        if self.withheld.insert(account) {
            self.silence(account);
        }
    }

    /// docs/spec/sync/peers.yaml, Room: the audience log ordered the `Remove` of `account`.
    pub fn removed(&mut self, account: u32) {
        self.lend(|_, order| {
            order.room.remove(account);
            for statement in order.room.undelete(account) {
                Self::delete_kept(order, statement);
            }
        });
        self.silence(account);
    }

    /// docs/spec/sync/peers.yaml, Room: the audience log ordered the `Remove` of the account
    /// `root`, which decides its devices' undecided frames at the place the logs seated it.
    /// Answers whether the logs ever seated it here.
    pub fn removed_root(&mut self, root: &Key) -> bool {
        match self.members.placed(root) {
            Some(account) => {
                self.removed(account);
                true
            }
            None => false,
        }
    }
}
