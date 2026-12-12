//! A room's writers in a held field (docs/spec/sync/peers.yaml, Ranked, Indexed): a member's
//! writer the field's dictionary has not indexed is held under an index of its own past every
//! index the dictionary gives, `MEMBER + slot`, its slot the order the field first held it in.
//! Which index a member holds a writer under changes no order, for a place at a position breaks a
//! tie between two writers by their ties (`sequence::chunk::key::Tie`). A room frame spells them
//! as names (docs/spec/fields/ids.yaml, Named): name 0 the writer its record pushes under, and
//! each name past it a writer by its tie, which the frame's row states, so a member reads each
//! name as the writer it is whatever slot it holds that writer under.

use std::collections::BTreeMap;
use std::rc::Rc;

use sequence::chunk::codec::Names;
use sequence::chunk::fold::Edited;
use sequence::chunk::items::ItemId;
use sequence::chunk::key::{Author, Tie, Who};
use sequence::chunk::op::{Op, Row};
use sequence::chunk::text::Span;
use value::{Reader, Refusal, Writer as Bytes};

use super::owners::{Owners, exhausted};
use crate::error::StorageError;

/// docs/spec/sync/peers.yaml, Indexed
const MEMBER: u32 = sequence::chunk::fold::DICTIONARY;

pub(super) const fn index(slot: u32) -> u32 {
    MEMBER.saturating_add(slot)
}

const fn slot(who: Who) -> Option<u32> {
    match who {
        Who::Index(index) if index >= MEMBER && index <= super::owners::RETIRED => {
            Some(index - MEMBER)
        }
        Who::Index(_) | Who::Named(_) => None,
    }
}

pub type Member = (u32, Tie);

/// The place a room's writer is held under (docs/spec/sync/peers.yaml, Ranked): a room writer is
/// its tie alone, the same at every member whatever room author or room names it, so each
/// member's frames spell it, and read it back, alike, its own writers among them.
pub const ROOMED: u32 = u32::MAX;

/// docs/spec/sync/peers.yaml, Indexed
pub(super) const TOP: u32 = super::owners::RETIRED - MEMBER;

/// docs/spec/sync/peers.yaml, Indexed
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Members {
    slots: BTreeMap<u32, Member>,
    held: BTreeMap<Member, u32>,
}

impl Members {
    /// docs/spec/sync/peers.yaml, Indexed
    pub fn slot(&mut self, member: Member, owners: &mut Owners) -> Result<u32, StorageError> {
        if let Some(at) = self.find(member) {
            return Ok(at);
        }
        let taken = &mut owners.taken;
        let slot = taken
            .highest(super::owners::RETIRED, MEMBER)
            .map(|free| free - MEMBER)
            .ok_or_else(exhausted)?;
        taken.hold(index(slot));
        self.slots.insert(slot, member);
        self.held.insert(member, slot);
        Ok(slot)
    }

    #[must_use]
    pub fn find(&self, member: Member) -> Option<u32> {
        self.held.get(&member).copied()
    }

    #[must_use]
    pub(super) fn of(&self, slot: u32) -> Option<Member> {
        self.slots.get(&slot).copied()
    }

    pub(super) fn indexes(&self) -> impl Iterator<Item = u32> + '_ {
        self.slots.keys().map(|slot| index(*slot))
    }

    pub(super) fn ties(&self, held: u32, tie: Tie) -> bool {
        held.checked_sub(MEMBER)
            .and_then(|slot| self.slots.get(&slot))
            .is_some_and(|(_, each)| *each == tie)
    }

    pub fn encode(&self, out: &mut Bytes) {
        out.count(self.slots.len());
        for (slot, (place, tie)) in &self.slots {
            out.u32(*slot);
            out.u32(*place);
            out.u64(*tie);
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let n = reader.count()?;
        let mut members = Self::default();
        for _ in 0..n {
            let (slot, member) = (reader.u32()?, (reader.u32()?, reader.u64()?));
            members.slots.insert(slot, member);
            members.held.insert(member, slot);
        }
        Ok(members)
    }
}

/// docs/spec/sync/peers.yaml, Indexed
pub(super) enum Dialect<'a> {
    Stored,
    Framed {
        own: u32,
        members: &'a Members,
        writers: &'a [(u32, Tie)],
    },
}

fn spelled(ops: &[Op], spelling: &Dialect<'_>) -> (Vec<Op>, u32, Vec<Member>) {
    let mut out = ops.to_vec();
    let mut places = 1;
    let mut table: Vec<Member> = Vec::new();
    for op in &mut out {
        rename(op, &mut |who| {
            let who = match spelling {
                Dialect::Stored => who,
                Dialect::Framed {
                    own,
                    members,
                    writers,
                } => {
                    let Who::Index(index) = who else {
                        return who;
                    };
                    if index == *own {
                        return Who::OWN;
                    }
                    let named = match slot(who).and_then(|at| members.of(at)) {
                        Some((_, tie)) => Some((ROOMED, tie)),
                        None => writers
                            .iter()
                            .find(|(held, _)| *held == index)
                            .map(|(_, tie)| (ROOMED, *tie)),
                    };
                    let Some(member) = named else {
                        return who;
                    };
                    let at = table
                        .iter()
                        .position(|held| *held == member)
                        .unwrap_or_else(|| {
                            table.push(member);
                            table.len() - 1
                        });
                    Who::Named(u32::try_from(at).unwrap_or(u32::MAX).saturating_add(1))
                }
            };
            if let Who::Named(at) = who {
                places = places.max(at.saturating_add(1));
            }
            who
        });
    }
    (out, places, table)
}

pub(super) fn unspell(ops: &mut [Op]) {
    for op in ops {
        rename(op, &mut |who| match who {
            Who::Named(_) => Who::OWN,
            Who::Index(_) => who,
        });
    }
}

fn unframe(ops: &mut [Op], author: u32, indexes: &[u32]) -> Result<(), StorageError> {
    let mut bad = false;
    for op in ops {
        rename(op, &mut |who| match who {
            Who::Named(0) => Who::Index(author),
            Who::Named(at) => indexes
                .get(usize::try_from(at - 1).unwrap_or(usize::MAX))
                .map_or_else(
                    || {
                        bad = true;
                        who
                    },
                    |index| Who::Index(*index),
                ),
            Who::Index(_) if slot(who).is_some() => {
                bad = true;
                who
            }
            Who::Index(_) => who,
        });
    }
    if bad {
        return Err(misspelled());
    }
    Ok(())
}

pub(super) fn written(
    edits: &[Edited],
    spelling: &Dialect<'_>,
    own: Option<Tie>,
) -> Result<Vec<u8>, StorageError> {
    let mut out = Bytes::new();
    out.count(edits.len());
    for edited in edits {
        out.count(edited.address.len());
        for key in &edited.address {
            out.str(key);
        }
        let (ops, places, table) = spelled(&edited.ops, spelling);
        out.u32(places);
        if matches!(spelling, Dialect::Framed { .. }) {
            for (place, tie) in &table {
                out.u32(*place);
                out.u64(*tie);
            }
        }
        let row = Row { ops };
        let row = match own {
            Some(own) => row.frame(places, own),
            None => row.encode(places, None),
        };
        out.bytes(&row.map_err(crate::fields::engine)?);
    }
    Ok(out.finish())
}

pub(super) fn read(bytes: &[u8], names: &mut Names) -> Result<Vec<Edited>, Refusal> {
    let mut reader = Reader::new(bytes);
    let edits = read_from(&mut reader, names)?;
    reader.finish()?;
    Ok(edits)
}

pub(super) struct Rows {
    names: Names,
    tables: Vec<Vec<Member>>,
    held: Vec<u32>,
}

impl Default for Rows {
    fn default() -> Self {
        Self {
            names: Names::named(0, None),
            tables: Vec::new(),
            held: Vec::new(),
        }
    }
}

impl Rows {
    pub(super) fn framed(&mut self, bytes: &[u8], own: Tie) -> Result<Vec<Edited>, Refusal> {
        let mut reader = Reader::new(bytes);
        let n = reader.count()?;
        let mut edits = Vec::with_capacity(n.min(reader.rest().len()));
        self.tables.truncate(n);
        for at in 0..n {
            let address = read_address(&mut reader)?;
            let places = reader.u32()?;
            let stated = usize::try_from(places.saturating_sub(1)).unwrap_or(usize::MAX);
            if self.tables.len() == at {
                self.tables.push(Vec::new());
            }
            let table = self
                .tables
                .get_mut(at)
                .ok_or_else(|| reader.refusal_at(0, "a row"))?;
            table.clear();
            table.reserve(stated.min(reader.rest().len()));
            for _ in 0..stated {
                table.push((reader.u32()?, reader.u64()?));
            }
            self.names.reset(places, Some(own));
            let ops = Row::read(reader.slice()?, &mut self.names)?.ops;
            edits.push(Edited { address, ops });
        }
        reader.finish()?;
        Ok(edits)
    }

    pub(super) fn unframe(
        &mut self,
        edits: &mut [Edited],
        author: u32,
        held: &mut dyn FnMut(Member) -> Result<u32, StorageError>,
    ) -> Result<(), StorageError> {
        for (edited, table) in edits.iter_mut().zip(&self.tables) {
            self.held.clear();
            for member in table {
                self.held.push(held(*member)?);
            }
            unframe(&mut edited.ops, author, &self.held)?;
        }
        Ok(())
    }
}

fn read_address(reader: &mut Reader<'_>) -> Result<Vec<String>, Refusal> {
    let keys = reader.count()?;
    let mut address = Vec::with_capacity(keys.min(reader.rest().len()));
    for _ in 0..keys {
        address.push(reader.str()?);
    }
    Ok(address)
}

pub(super) fn read_from(
    reader: &mut Reader<'_>,
    names: &mut Names,
) -> Result<Vec<Edited>, Refusal> {
    let n = reader.count()?;
    #[cfg(feature = "counters")]
    let vec = crate::Phase::enter("rows: edits");
    let mut edits = Vec::with_capacity(n.min(reader.rest().len()));
    #[cfg(feature = "counters")]
    drop(vec);
    for _ in 0..n {
        #[cfg(feature = "counters")]
        let addressing = crate::Phase::enter("rows: address");
        let address = read_address(reader)?;
        #[cfg(feature = "counters")]
        drop(addressing);
        #[cfg(feature = "counters")]
        let resetting = crate::Phase::enter("rows: names");
        names.reset(reader.u32()?, None);
        #[cfg(feature = "counters")]
        drop(resetting);
        let ops = Row::read(reader.slice()?, names)?.ops;
        edits.push(Edited { address, ops });
    }
    Ok(edits)
}

/// docs/spec/sync/peers.yaml, Indexed
pub(super) fn indexed(ops: &mut [Op], slot: u32, to: u32) -> bool {
    moved(ops, index(slot), to)
}

pub(super) fn moved(ops: &mut [Op], from: u32, index: u32) -> bool {
    let from = Who::Index(from);
    let mut renamed = false;
    for op in ops {
        rename(op, &mut |who| {
            if who == from {
                renamed = true;
                Who::Index(index)
            } else {
                who
            }
        });
    }
    renamed
}

/// `edits` with slot `slot`'s index put as the dictionary's `index`, as its author pushes them
/// once a status named it (docs/spec/sync/peers.yaml, Indexed).
pub fn reindexed(edits: &mut [Edited], slot: u32, index: u32) {
    for edited in edits {
        indexed(&mut edited.ops, slot, index);
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn misspelled() -> StorageError {
    StorageError::Invariant("a frame's row names a member by index".to_owned())
}

pub(super) fn rename(op: &mut Op, who: &mut dyn FnMut(Who) -> Who) {
    let mut id =
        |id: &mut ItemId| id.author = Author::new(who(id.author.who()), id.author.minter());
    match op {
        Op::Insert { spans, .. } | Op::Delete { spans } | Op::Mark { spans, .. } => {
            for span in spans {
                run(span, &mut id);
            }
        }
        Op::Put { spans, items } => {
            for span in spans {
                run(span, &mut id);
            }
            for item in items.iter_mut() {
                id(&mut item.id);
            }
        }
        Op::Nest {
            parent,
            spans,
            items,
        } => {
            parent.iter_mut().for_each(&mut id);
            for span in spans {
                run(span, &mut id);
            }
            for item in items.iter_mut() {
                id(&mut item.id);
            }
        }
        Op::Drop { id: item } | Op::Set { id: item, .. } => id(item),
        Op::Move { id: item, span } => {
            id(item);
            run(span, &mut id);
        }
        Op::Hang {
            id: item,
            parent,
            span,
        } => {
            id(item);
            parent.iter_mut().for_each(&mut id);
            run(span, &mut id);
        }
        Op::Keyed { item, .. } => item.iter_mut().for_each(&mut id),
        Op::Ahead(inner) => rename(inner, who),
    }
}

fn run(span: &mut Span, who: &mut dyn FnMut(&mut ItemId)) {
    let mut renamed = |author: &Author| {
        let mut id = ItemId {
            author: *author,
            counter: 0,
        };
        who(&mut id);
        id.author
    };
    let mut changed = false;
    for element in span.run.iter() {
        if let Some(author) = element.author() {
            changed |= renamed(&author) != author;
        }
    }
    if !changed {
        return;
    }
    for element in Rc::make_mut(&mut span.run) {
        if let Some(author) = element.author() {
            *element = element.named(renamed(&author).who());
        }
    }
}
