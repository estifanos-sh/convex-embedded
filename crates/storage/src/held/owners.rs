//! The writers a held field's own records stand under (docs/spec/sync/reclaim.yaml, Owners): the
//! one the device writes under now, and each one a fresh writer succeeded while the field still
//! holds records of it. A record is its writer's by its counter: a writer retires at a store's
//! open, before anything is written under the fresh one, so each retired writer's records are the
//! counters through its `through`, past the writer before it's, and every later one is the
//! current writer's.

use std::collections::BTreeMap;

use sequence::Writer;
use sequence::chunk::key::Tie;
use value::{Reader, Refusal, Writer as Bytes};

use super::runs::Runs;
use crate::error::StorageError;

/// A writer a fresh one succeeded: its records run through `through`; `index` is the one the
/// field's dictionary gives it once an answer named it, and `held` the index the view holds its
/// items under until then, past every index the dictionary or a session gives
/// (docs/spec/sync/peers.yaml, Indexed); `minted` the item counter its successor minted from,
/// below which, and at or past the writer's before it, it minted each own item id a landing's
/// re-key left, `i64::MIN` in a text field, which mints no item ids; `framed` whether a frame of the field was built while the field held it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retired {
    pub writer: Writer,
    pub index: Option<u32>,
    pub held: u32,
    pub through: i64,
    pub minted: i64,
    pub framed: bool,
}

impl Retired {
    /// The index the view holds its items under.
    #[must_use]
    pub fn holds(&self) -> u32 {
        self.index.unwrap_or(self.held)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Owners {
    /// The writer the device writes under now, none before the field first wrote under one.
    pub writer: Option<Writer>,
    /// The writers it succeeded whose records the field still holds, oldest first.
    pub retired: Vec<Retired>,
    /// The current writer, once a frame of the field was built while it wrote under it.
    pub framed: Option<Writer>,
    /// Each writer it succeeded that left `retired` once the field held none of its records,
    /// where the dictionary had named it and a frame of the field named it, by its tie and that
    /// index: another member's frame can still name its items by this member's place and its tie,
    /// which only that index holds here, and only a frame of this field naming it so can have
    /// given that name (docs/spec/sync/peers.yaml, Indexed; `lean/Embedded/Cut.lean`,
    /// `framed_found`).
    pub spent: BTreeMap<Tie, u32>,
    /// Every index of the space past the dictionary's a writer is held under: each retired
    /// writer's held index and, in a field a session holds writers of, each session writer's
    /// (`session::Members`), one set, so the highest none holds is one walk.
    pub(super) taken: Runs,
}

/// The highest held index a retired writer takes, below the current writer's unindexed
/// `u32::MAX`. Retired writers take held indexes from it down and a session member's later
/// writers take them from the top of the member indexes (`session::index`) down, one space with no
/// bound between the two: each takes the highest index neither holds, so no two writers are ever
/// held under one index (docs/spec/sync/peers.yaml, Indexed), however many retire.
pub(super) const RETIRED: u32 = u32::MAX - 1;

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn exhausted() -> StorageError {
    StorageError::Inadmissible(
        crate::types::Refusal::LimitExceeded,
        "a field holds a writer under every index past its dictionary's".to_owned(),
    )
}

impl Owners {
    /// The retired writer whose record `counter` is, none for the current writer's.
    #[must_use]
    pub fn of(&self, counter: i64) -> Option<&Retired> {
        self.retired
            .iter()
            .find(|retired| counter <= retired.through)
    }

    /// The retired writer that minted own item id counter `counter` before it retired, none for
    /// the current writer's.
    #[must_use]
    pub fn minter(&self, counter: i64) -> Option<&Retired> {
        self.retired.iter().find(|retired| counter < retired.minted)
    }

    /// The writer record `counter` was written under.
    #[must_use]
    pub fn writer_of(&self, counter: i64) -> Option<Writer> {
        self.of(counter)
            .map(|retired| retired.writer)
            .or(self.writer)
    }

    /// The retired writer `writer`, if it is one.
    pub fn named(&mut self, writer: Writer) -> Option<&mut Retired> {
        self.retired
            .iter_mut()
            .find(|retired| retired.writer == writer)
    }

    /// The current writer retires with its records through `through` and its item ids below
    /// `minted`, under the dictionary's `index` where it gave one: the held index it takes, the
    /// highest no retired writer holds and no session member's writer is held under (`taken`).
    /// None where there is no current writer
    /// to retire.
    ///
    /// # Errors
    ///
    /// `EMBEDDED_INADMISSIBLE` `limitExceeded` where every index of the space is held, writing
    /// nothing (docs/spec/sync/peers.yaml, Indexed).
    pub fn retire(
        &mut self,
        index: Option<u32>,
        through: i64,
        minted: i64,
    ) -> Result<Option<Retired>, StorageError> {
        let Some(writer) = self.writer else {
            return Ok(None);
        };
        let held = self.taken.highest(RETIRED, 0).ok_or_else(exhausted)?;
        self.taken.hold(held);
        let retired = Retired {
            writer,
            index,
            held,
            through,
            minted,
            framed: self.framed == Some(writer),
        };
        self.retired.push(retired);
        Ok(Some(retired))
    }

    /// Whether the current writer can retire: an index is left to hold it under.
    ///
    /// # Errors
    ///
    /// `EMBEDDED_INADMISSIBLE` `limitExceeded` where every index of the space is held.
    pub fn retirable(&self) -> Result<(), StorageError> {
        if self.writer.is_none() {
            return Ok(());
        }
        self.taken
            .highest(RETIRED, 0)
            .map(drop)
            .ok_or_else(exhausted)
    }

    /// The held indexes taken, retired writers' and session writers' alike.
    #[must_use]
    pub const fn taken(&self) -> &Runs {
        &self.taken
    }

    /// The index this device's own writer of tie `tie` is held under, a retired or a spent one's;
    /// none for any other.
    #[must_use]
    pub fn index_of(&self, tie: Tie) -> Option<u32> {
        self.retired
            .iter()
            .find(|retired| retired.writer.tie() == tie)
            .map(Retired::holds)
            .or_else(|| self.spent.get(&tie).copied())
    }

    /// A frame of the field was built, naming each writer it holds by this member's place and its
    /// tie; whether that marked one not marked before.
    pub fn frame(&mut self) -> bool {
        let mut marked = self.writer.is_some() && self.framed != self.writer;
        self.framed = self.writer;
        for retired in &mut self.retired {
            marked |= !retired.framed;
            retired.framed = true;
        }
        marked
    }

    /// The retired writers `kept` keeps stay, and each other one leaves; one named by the
    /// dictionary and by a frame stays spent.
    pub fn spend(&mut self, kept: &dyn Fn(usize, &Retired) -> bool) -> bool {
        let before = self.retired.len();
        let mut at = 0;
        let (spent, taken) = (&mut self.spent, &mut self.taken);
        self.retired.retain(|retired| {
            let keeps = kept(at, retired);
            at += 1;
            if !keeps {
                taken.free(retired.held);
                if let Some(index) = retired.index
                    && retired.framed
                {
                    spent.insert(retired.writer.tie(), index);
                }
            }
            keeps
        });
        self.retired.len() != before
    }

    /// The retired writers none of whose records the field holds leave it: a retired writer's
    /// counters lie past the one retired before it, through its own `through`, and `holds` tells
    /// whether the field holds a record in an inclusive range of them. One a dictionary named
    /// stays spent ([`Self::spend`]); whether any left.
    pub fn retire_unheld(&mut self, holds: &dyn Fn(i64, i64) -> bool) -> bool {
        let mut floors = Vec::with_capacity(self.retired.len());
        let mut floor = i64::MIN;
        for retired in &self.retired {
            floors.push(floor);
            floor = retired.through;
        }
        self.spend(&|at, retired| {
            let from = floors.get(at).copied().unwrap_or(i64::MIN);
            retired.index.is_none() || holds(from.saturating_add(1), retired.through)
        })
    }

    /// Whether a writer `writer` succeeded holds its items in the view under no index the
    /// dictionary gave: a record of `writer` can name them, so it cannot go until a status or a
    /// chunk answer names that writer, while the oldest unnamed one's go
    /// (docs/spec/sync/reclaim.yaml, Owners).
    #[must_use]
    pub fn unnamed(&self, writer: Writer) -> bool {
        self.retired
            .iter()
            .take_while(|retired| retired.writer != writer)
            .any(|retired| retired.index.is_none())
    }

    /// The retired writers no dictionary named yet.
    pub fn unnamed_writers(&self) -> impl Iterator<Item = Writer> + '_ {
        self.retired
            .iter()
            .filter(|retired| retired.index.is_none())
            .map(|retired| retired.writer)
    }

    /// `opt(raw 16) opt(raw 16) uv(retired) (raw 16 opt(u32) u32 zig zig bool)* uv(spent) (u64 u32)*`
    pub fn encode(&self, out: &mut Bytes) {
        out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.option(self.framed.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.count(self.retired.len());
        for retired in &self.retired {
            out.raw(&retired.writer.0);
            out.option(retired.index.as_ref(), &mut |out, index| out.u32(*index));
            out.u32(retired.held);
            out.i64(retired.through);
            out.i64(retired.minted);
            out.bool(retired.framed);
        }
        out.count(self.spent.len());
        for (tie, index) in &self.spent {
            out.u64(*tie);
            out.u32(*index);
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let writer = reader.option(&mut |reader| reader.array().map(Writer))?;
        let framed = reader.option(&mut |reader| reader.array().map(Writer))?;
        let n = reader.count()?;
        let mut retired = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            retired.push(Retired {
                writer: Writer(reader.array()?),
                index: reader.option(&mut |reader| reader.u32())?,
                held: reader.u32()?,
                through: reader.i64()?,
                minted: reader.i64()?,
                framed: reader.bool()?,
            });
        }
        let n = reader.count()?;
        let mut spent = BTreeMap::new();
        for _ in 0..n {
            spent.insert(reader.u64()?, reader.u32()?);
        }
        let mut taken = Runs::default();
        for each in &retired {
            taken.hold(each.held);
        }
        Ok(Self {
            writer,
            retired,
            framed,
            spent,
            taken,
        })
    }
}
