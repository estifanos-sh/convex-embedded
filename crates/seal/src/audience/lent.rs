//! docs/spec/sync/keys.yaml, Paged

use std::collections::BTreeMap;
use std::rc::Rc;

use value::{Reader, Refusal as Unread, Writer};

use super::{Audience, Invite, Kept, Node, ROOT, Row, Signer, Stance, Stand, Word};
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
            under: std::collections::BTreeSet::new(),
            signed: BTreeMap::new(),
            invites: BTreeMap::new(),
            count: head.count as usize,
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
                Row::Node(_) | Row::Signed(..) | Row::SignedBy(..) | Row::Under(_) => {
                    let (at, node) = decoded(bytes, decode_node)?;
                    if node.dead.is_none() {
                        self.signed
                            .insert((node.by.account, node.by.device, node.rests), at);
                        self.under.insert((node.rests, at));
                    }
                    self.nodes.insert(at, node);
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
            count: count(self.count as u64)?,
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
    pub(crate) fn written(&self, lent: &Lent) -> (Vec<Put>, Vec<u32>) {
        let mut put = Vec::new();
        let mut held: BTreeMap<Ref, &[u8]> = lent
            .fold()
            .filter_map(|(row, bytes)| match row {
                Row::Member(_) | Row::Invite(_) => Some((Ref::Fold(*row), bytes)),
                Row::Node(_) | Row::Signed(..) | Row::SignedBy(..) | Row::Under(_) => {
                    let (at, _) = decoded(bytes, decode_node).ok()?;
                    Some((Ref::Fold(Row::Node(at)), bytes))
                }
                Row::Id(_) | Row::Name(_) => None,
            })
            .collect();
        let mut moved = |row: Row, bytes: &[u8]| held.remove(&Ref::Fold(row)) != Some(bytes);
        for (account, standing) in &self.standings {
            let row = encoded(&mut |out| encode_standing(standing, out));
            if moved(Row::Member(*account), &row) {
                put.push(Put::Member {
                    account: *account,
                    row,
                });
            }
        }
        for (at, node) in &self.nodes {
            let row = encoded(&mut |out| encode_node((*at, node), out));
            if moved(Row::Node(*at), &row) {
                put.push(Put::Node {
                    at: *at,
                    account: node.by.account,
                    device: node.by.device,
                    rests: node.rests,
                    alive: node.dead.is_none(),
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
        let out = held
            .into_keys()
            .filter_map(|left| match left {
                Ref::Fold(Row::Node(at)) if at != ROOT => Some(at),
                _ => None,
            })
            .collect();
        (put, out)
    }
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
    out.u32(node.rests);
    out.option(node.dead.as_ref(), &mut |out, entry| out.u32(*entry));
    out.u32(node.members);
    out.u32(node.leaves);
    out.u32(node.children);
}

fn decode_node(input: &mut Reader<'_>) -> Result<(u32, Node), Unread> {
    let at = input.u32()?;
    let node = Node {
        by: Signer {
            account: input.array::<32>()?,
            device: input.array::<32>()?,
        },
        rests: input.u32()?,
        dead: input.option(&mut |input| input.u32())?,
        members: input.u32()?,
        leaves: input.u32()?,
        children: input.u32()?,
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
