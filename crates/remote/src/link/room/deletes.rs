//! Membership deletes: held, signed, streamed and applied.

use storage::room::{DELETED, Fact, Keep, Order};

use super::types::{Deletion, Message};
use super::wired::Wired;
use super::{Deleted, Digest, Key, Out, Stream, Writer};

impl Stream {
    /// docs/spec/sync/keys.yaml, Added: this end's own run deleted the membership row of the
    /// account `root` at the audience log's length `at`: the delete, signed by `sign` (the device
    /// key's signature of a digest), withholds every frame from that account at once and rides
    /// every frame this end writes until the log orders the `Remove`.
    pub fn deleted(&mut self, root: &Key, at: u32, sign: &mut dyn FnMut(&Digest) -> [u8; 64]) {
        let held = self.members.seated(root).is_some_and(|account| {
            self.deletes
                .values()
                .any(|(removed, _)| *removed == account)
        });
        if held {
            return;
        }
        let statement = Deletion::statement(&self.name, root, at, self.me);
        let deletion = Deletion {
            root: *root,
            at,
            remover: self.me,
            signature: sign(&statement),
        };
        self.delete(&deletion);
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
    pub(super) fn deleting(&mut self, order: &Order<'_, '_>, deletion: &Deletion) -> bool {
        let statement = match self.held(deletion) {
            Deleted::Refused => return false,
            Deleted::Held => return true,
            Deleted::New(statement) => statement,
        };
        self.delete_kept(order, statement);
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            if self
                .links
                .get(&link)
                .is_some_and(|far| self.withheld.contains(&far.author.account))
            {
                continue;
            }
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Delete {
                    deletion: deletion.clone(),
                }),
            });
        }
        true
    }

    /// docs/spec/sync/peers.yaml, Room: `deletion` checked as [`Self::delete`] checks it and held,
    /// withholding its account at once.
    pub(super) fn held(&mut self, deletion: &Deletion) -> Deleted {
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
        if self.deletes.values().any(|(held, _)| *held == account) {
            return Deleted::Held;
        }
        self.deletes.insert(statement, (account, deletion.clone()));
        self.withheld.insert(account);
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
    pub(super) fn delete_kept(&self, order: &Order<'_, '_>, statement: [u8; 32]) {
        let entry = self.deletes.get(&statement).map(|(_, deletion)| {
            let mut out = Writer::new();
            Wired::Message(Message::Delete {
                deletion: deletion.clone(),
            })
            .body(&mut out);
            out.finish()
        });
        order.facts.keep(&Keep {
            frames: Vec::new(),
            facts: vec![Fact {
                kind: DELETED,
                key: statement.to_vec(),
                entry,
            }],
        });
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
        self.lend(|stream, order| {
            order.room.remove(account);
            let ordered: Vec<[u8; 32]> = stream
                .deletes
                .iter()
                .filter(|(_, (removed, _))| *removed == account)
                .map(|(digest, _)| *digest)
                .collect();
            for digest in ordered {
                stream.deletes.remove(&digest);
                stream.delete_kept(order, digest);
            }
        });
        self.withheld.insert(account);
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
