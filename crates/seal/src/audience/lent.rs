//! docs/spec/sync/keys.yaml, Paged

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use value::{Reader, Refusal as Unread, Writer};

use super::{Audience, Invite, Kept, Moves, Node, Row, Signer, Stance, Stand, Word};
use crate::SealError;
use crate::component::{Head, Lent, Put, Ref, encoded, row as decoded};
use crate::layout::{Entry, Kind, Seen};
use crate::log::Chain;

impl Audience {
    /// docs/spec/sync/keys.yaml, Paged
    pub(crate) fn lend(head: &Head, lent: &Rc<Lent>) -> Result<Self, SealError> {
        let mut chain = Chain::new(head.root, head.name.clone());
        chain.resume(
            head.tip,
            head.length,
            (head.generations as usize, head.suite),
        );
        let mut audience = Self {
            chain,
            creator: head.creator,
            standings: BTreeMap::new(),
            nodes: BTreeMap::new(),
            signed: BTreeMap::new(),
            had: BTreeSet::new(),
            invites: BTreeMap::new(),
            count: head.admitted,
            shaken: head.shaken,
            removes: head.removed.into_iter().collect(),
            succeeds: head.succeeds,
            reappended: head.reappended,
            kept: Kept::Lent(Rc::clone(lent)),
        };
        audience.load(lent)?;
        Ok(audience)
    }

    /// docs/spec/sync/keys.yaml, Rooted
    pub(crate) fn lend_root(first: &Entry, lent: &Rc<Lent>) -> Result<Self, SealError> {
        let mut audience = Self::start(first, Kept::Lent(Rc::clone(lent)))?;
        audience.load(lent)?;
        Ok(audience)
    }

    fn load(&mut self, lent: &Lent) -> Result<(), SealError> {
        for (row, bytes) in lent.fold() {
            match *row {
                Row::Member(account) => {
                    let standing = decoded(bytes, decode_standing)?;
                    self.standings.insert(account, standing);
                }
                Row::Node(_) | Row::Signed(..) => {
                    let (at, node) = decoded(bytes, decode_node)?;
                    let key = (node.by.account, node.by.device, node.rests);
                    let newest = self.signed.entry(key).or_insert(at);
                    *newest = (*newest).max(at);
                    self.had.insert(node.by.account);
                    self.nodes.insert(at, node);
                }
                Row::SignedBy(account) => {
                    self.had.insert(account);
                }
                Row::Invite(entry) => {
                    self.invites.insert(entry, decoded(bytes, decode_invite)?);
                }
                Row::Id(id) => self.chain.spend(Some(id), None),
                Row::Name(name) => self.chain.spend(None, Some(name)),
            }
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Paged
    pub(crate) fn head(&self) -> Result<Head, SealError> {
        let count = |of: u64| u32::try_from(of).map_err(|_| SealError::limit("a log's length"));
        Ok(Head {
            name: self.chain.named_as().clone(),
            creator: self.creator,
            root: *self.chain.root(),
            tip: *self.chain.tip(),
            length: count(self.chain.length())?,
            generations: count(self.chain.generations() as u64)?,
            suite: self.chain.suite(),
            admitted: self.count,
            shaken: self.shaken,
            removed: self.removes.last().copied(),
            succeeds: self.succeeds,
            reappended: self.reappended,
        })
    }

    /// docs/spec/sync/keys.yaml, Staged
    pub(crate) fn spent(&self, id: &[u8; crate::KEY_ID]) -> bool {
        self.reach(Row::Id(*id));
        self.chain.ordinal(id).is_some()
    }

    /// docs/spec/sync/keys.yaml, Paged
    pub(crate) fn written(&self, lent: &Lent) -> Vec<Put> {
        let held: BTreeMap<Ref, &[u8]> = lent
            .fold()
            .map(|(row, bytes)| (Ref::Fold(*row), bytes))
            .collect();
        let moved = |row: Row, bytes: &[u8]| held.get(&Ref::Fold(row)).copied() != Some(bytes);
        let mut put = Vec::new();
        for (account, standing) in &self.standings {
            let row = encoded(&mut |out| encode_standing(standing, out));
            if moved(Row::Member(*account), &row) {
                put.push(Put::Member {
                    account: *account,
                    row,
                });
            }
        }
        for (entry, invite) in &self.invites {
            let row = encoded(&mut |out| encode_invite(invite, out));
            if moved(Row::Invite(*entry), &row) {
                put.push(Put::Invite { entry: *entry, row });
            }
        }
        put
    }
}

impl Moves {
    /// docs/spec/sync/keys.yaml, Anchored
    pub(crate) fn written(&self, at: u32) -> Option<Put> {
        self.node.as_ref().map(|node| Put::Node {
            at,
            account: node.by.account,
            device: node.by.device,
            rests: node.rests,
            row: encoded(&mut |out| encode_node((at, node), out)),
        })
    }
}

/// docs/spec/sync/contracts.yaml, Stored
pub(crate) fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let stances = [
        Stance::Added { by: [1; 32] },
        Stance::Joined { invite: [2; 32] },
        Stance::Removed,
    ];
    let mut samples: Vec<(&'static str, Vec<u8>)> = stances
        .into_iter()
        .map(|stance| {
            let standing = Stand {
                kind: Kind::Account,
                word: Some(Word {
                    stance,
                    at: 5,
                    rests: 6,
                }),
                at: Some((
                    Seen {
                        length: 3,
                        tip: [4; 32],
                    },
                    [7; 32],
                )),
            };
            (
                "standings.fold",
                encoded(&mut |out| encode_standing(&standing, out)),
            )
        })
        .collect();
    let node = Node {
        by: Signer {
            account: [8; 32],
            device: [9; 32],
        },
        anchor: 10,
        rests: 11,
        depth: 12,
    };
    let invite = Invite {
        key: [13; 32],
        at: 14,
        rests: 15,
        spent: Some(16),
    };
    samples.push((
        "nodes.fold",
        encoded(&mut |out| encode_node((17, &node), out)),
    ));
    samples.push((
        "invites.fold",
        encoded(&mut |out| encode_invite(&invite, out)),
    ));
    samples
}

fn encode_standing(standing: &Stand, out: &mut Writer) {
    standing.kind.encode(out);
    out.option(standing.word.as_ref(), &mut |out, word| {
        match word.stance {
            Stance::Added { by } => {
                out.byte(0);
                out.raw(&by);
            }
            Stance::Joined { invite } => {
                out.byte(1);
                out.raw(&invite);
            }
            Stance::Removed => out.byte(2),
        }
        out.u32(word.at);
        out.u32(word.rests);
    });
    out.option(standing.at.as_ref(), &mut |out, (seen, recipient)| {
        seen.encode(out);
        out.raw(recipient);
    });
}

fn decode_standing(input: &mut Reader<'_>) -> Result<Stand, Unread> {
    Ok(Stand {
        kind: Kind::decode(input)?,
        word: input.option(&mut |input| {
            let stance = match input.tag(3)? {
                0 => Stance::Added {
                    by: input.array::<32>()?,
                },
                1 => Stance::Joined {
                    invite: input.array::<32>()?,
                },
                _ => Stance::Removed,
            };
            Ok(Word {
                stance,
                at: input.u32()?,
                rests: input.u32()?,
            })
        })?,
        at: input.option(&mut |input| Ok((Seen::decode(input)?, input.array::<32>()?)))?,
    })
}

fn encode_node((at, node): (u32, &Node), out: &mut Writer) {
    out.u32(at);
    out.raw(&node.by.account);
    out.raw(&node.by.device);
    out.u32(node.anchor);
    out.u32(node.rests);
    out.u32(node.depth);
}

pub(crate) fn decode_node(input: &mut Reader<'_>) -> Result<(u32, Node), Unread> {
    let at = input.u32()?;
    let node = Node {
        by: Signer {
            account: input.array::<32>()?,
            device: input.array::<32>()?,
        },
        anchor: input.u32()?,
        rests: input.u32()?,
        depth: input.u32()?,
    };
    Ok((at, node))
}

fn encode_invite(invite: &Invite, out: &mut Writer) {
    out.raw(&invite.key);
    out.u32(invite.at);
    out.u32(invite.rests);
    out.option(invite.spent.as_ref(), &mut |out, entry| out.u32(*entry));
}

fn decode_invite(input: &mut Reader<'_>) -> Result<Invite, Unread> {
    Ok(Invite {
        key: input.array::<32>()?,
        at: input.u32()?,
        rests: input.u32()?,
        spent: input.option(&mut |input| input.u32())?,
    })
}
