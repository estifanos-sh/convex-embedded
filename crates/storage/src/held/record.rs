//! A pending record of the held field: the inserts it placed, each by the cell its first char
//! followed, and the cells it deletes, by identity (wmint2.md C1).

use std::num::NonZeroU32;
use std::ops::{Deref, DerefMut};

use sequence::chunk::key::Run;

use super::view::Handle;

/// The cell an insert followed when it was authored, as it stands: none, a key, or a local char of
/// an earlier unsent record. An insert is placed right after it, so replaying the unsent records
/// in counter order over the head and the minted rows rebuilds the order the edits made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Anchor {
    Start,
    Key(Run, i64),
    Local(i64, u32),
}

#[derive(Clone, Debug)]
pub struct Insert {
    /// One past the cell its first char followed when it was authored, none at the start; its
    /// anchor is that cell's identity as it stands. Held one past so an insert takes 12 bytes.
    after: Option<NonZeroU32>,
    pub len: u32,
    /// Its first char's cell in the view, which holds its text.
    pub handle: Handle,
}

impl Insert {
    #[must_use]
    pub fn new(after: Option<Handle>, len: u32, handle: Handle) -> Self {
        Self {
            after: Self::past(after),
            len,
            handle,
        }
    }

    fn past(after: Option<Handle>) -> Option<NonZeroU32> {
        after
            .and_then(|handle| handle.checked_add(1))
            .and_then(NonZeroU32::new)
    }

    /// The cell its first char followed, none at the start.
    #[must_use]
    pub fn after(&self) -> Option<Handle> {
        self.after.map(|past| past.get() - 1)
    }

    /// Its first char follows `after` from now on.
    pub fn follow(&mut self, after: Option<Handle>) {
        self.after = Self::past(after);
    }
}

/// A record's inserts in the order of their chars, each holding the record's chars after those of
/// the ones before it: a keystroke's one held in the record itself, as a short slice of text is
/// (`Slice::Inline`), more than one in a vector of their own behind one pointer.
#[derive(Clone, Debug)]
#[expect(
    clippy::box_collection,
    reason = "the vector behind a pointer leaves a keystroke's one insert 16 bytes, not 32"
)]
pub enum Inserts {
    Few(Option<Insert>),
    Many(Box<Vec<Insert>>),
}

impl Inserts {
    pub fn push(&mut self, insert: Insert) {
        match self {
            Self::Few(few @ None) => *few = Some(insert),
            Self::Few(Some(first)) => *self = Self::Many(Box::new(vec![first.clone(), insert])),
            Self::Many(many) => many.push(insert),
        }
    }

    #[must_use]
    pub fn as_slice(&self) -> &[Insert] {
        match self {
            Self::Few(few) => few.as_slice(),
            Self::Many(many) => many,
        }
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Insert> {
        self.as_slice().iter()
    }

    /// Each insert with the record's index of its first char.
    pub fn indexed(&self) -> impl Iterator<Item = (u32, &Insert)> {
        self.iter().scan(0, |index, insert| {
            let at = *index;
            *index += insert.len;
            Some((at, insert))
        })
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, Insert> {
        match self {
            Self::Few(few) => few.as_mut_slice().iter_mut(),
            Self::Many(many) => many.iter_mut(),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.as_slice().len()
    }
}

impl<'a> IntoIterator for &'a Inserts {
    type Item = &'a Insert;
    type IntoIter = std::slice::Iter<'a, Insert>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Consecutive cells a delete names: keys of one run, or local chars of one record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Key(Run, i64, u64),
    Local(i64, u32, u64),
}

/// A delete's cells: the first one's handle in the view and their identity when it was authored.
#[derive(Clone, Debug)]
pub struct Delete {
    pub handle: Handle,
    pub len: u32,
    pub target: Target,
}

/// A record's deletes: none in the record's own footprint, as a keystroke that types has, else a
/// vector of their own behind one pointer.
#[derive(Clone, Debug, Default)]
#[expect(
    clippy::box_collection,
    reason = "a record without deletes holds one null pointer, not an empty vector's 24 bytes"
)]
pub struct Deletes(Option<Box<Vec<Delete>>>);

impl Deletes {
    pub fn push(&mut self, delete: Delete) {
        self.0.get_or_insert_with(Box::default).push(delete);
    }
}

impl From<Vec<Delete>> for Deletes {
    fn from(deletes: Vec<Delete>) -> Self {
        Self((!deletes.is_empty()).then(|| Box::new(deletes)))
    }
}

impl Deref for Deletes {
    type Target = [Delete];

    fn deref(&self) -> &[Delete] {
        self.0.as_deref().map_or(&[], Vec::as_slice)
    }
}

impl DerefMut for Deletes {
    fn deref_mut(&mut self) -> &mut [Delete] {
        self.0.as_deref_mut().map_or(&mut [], Vec::as_mut_slice)
    }
}

impl<'a> IntoIterator for &'a Deletes {
    type Item = &'a Delete;
    type IntoIter = std::slice::Iter<'a, Delete>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Deletes {
    type Item = &'a mut Delete;
    type IntoIter = std::slice::IterMut<'a, Delete>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

/// A field's version: the control's fold counter and that fold's own random bits, an identity
/// compared for equality only (build5.md §2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub counter: u64,
    pub nonce: u64,
}

/// What a row keyed against: its chunk answer's control version and the row's version that
/// answer read (build5.md §2.5), and, where that answer named the field unstarted, the page
/// digest of the row's value the device's seed of it stands on: a record keyed on a seed the
/// deployment's first state is not runs at head, its ops dropped (docs/spec/fields/log.yaml,
/// Unlanded).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pair {
    pub control: Option<Version>,
    pub row: Option<Version>,
    pub seed: Option<u128>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Local,
    Minted,
    Sent,
}

/// Whose record a held field holds: this device's own, or a session member's writer's by the slot
/// the field holds that writer under (docs/spec/sync/peers.yaml, Placed, Indexed). Counters are
/// each writer's own, and a fresh writer at its author's open counts again from where the cut left
/// its store, so a record is named by its author, its writer and its counter together: the slot
/// is the first two (`lean/Embedded/Cut.lean`, `Peers.Frame.key`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Place {
    Own,
    Member(u32),
}

/// A record's identity: its writer's slot and its counter there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Dot {
    pub place: Place,
    pub counter: i64,
}

impl Dot {
    #[must_use]
    pub const fn own(counter: i64) -> Self {
        Self {
            place: Place::Own,
            counter,
        }
    }

    #[must_use]
    pub const fn member(slot: u32, counter: i64) -> Self {
        Self {
            place: Place::Member(slot),
            counter,
        }
    }

    /// Its counter, when it is this device's own record.
    #[must_use]
    pub const fn owned(self) -> Option<i64> {
        match self.place {
            Place::Own => Some(self.counter),
            Place::Member(_) => None,
        }
    }
}

/// The pushed mutation whose commit made a record: its id and time, which a `rejected` revision of
/// its write names (docs/spec/mutations/revisions.yaml, Origin).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mutation {
    pub id: String,
    pub time: f64,
}

/// What a record carries once a call made or minted it, which a local keystroke never does: boxed
/// apart so a keystroke's record holds only its edits.
#[derive(Clone, Debug, Default)]
pub struct Pushed {
    pub mutation: Mutation,
    /// Its row once a call minted it: its deletes, then its insert's spans.
    pub row: Vec<sequence::chunk::op::Op>,
    /// The writer the call that minted it pushed under, whose status and markers settle it after a
    /// rotation (docs/spec/sync/reclaim.yaml, Rotate).
    pub writer: Option<sequence::Writer>,
    /// The pair its row keyed against, which the row goes with again, byte for byte, after a
    /// reopen (docs/spec/sync/push.yaml, Lost).
    pub pair: Pair,
}

static UNPUSHED: Mutation = Mutation {
    id: String::new(),
    time: 0.0,
};

/// How a record's call emptied its field (docs/spec/fields/log.yaml, Removed): not at all, by a
/// write of the kind's empty value, or by a removal, which writes that value and takes the row's
/// key. Its replay's run authors the same write by removing the field or writing that value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Emptied {
    #[default]
    No,
    Written,
    Removed,
}

impl Emptied {
    /// Its byte in its record's store.
    #[must_use]
    pub const fn byte(self) -> u8 {
        match self {
            Self::No => 0,
            Self::Written => 1,
            Self::Removed => 2,
        }
    }

    #[must_use]
    pub const fn decode(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::No),
            1 => Some(Self::Written),
            2 => Some(Self::Removed),
            _ => None,
        }
    }

    /// Its byte with whether its record was answered retracted in the bit above it, the one byte
    /// its record's store holds for both (docs/spec/fields/log.yaml, Prepared).
    #[must_use]
    pub const fn flags(self, retracted: bool) -> u8 {
        self.byte() | if retracted { RETRACTED } else { 0 }
    }

    /// The removal and the retraction a record's [`Self::flags`] byte holds.
    #[must_use]
    pub const fn unflag(flags: u8) -> Option<(Self, bool)> {
        match Self::decode(flags & !RETRACTED) {
            Some(emptied) => Some((emptied, flags & RETRACTED != 0)),
            None => None,
        }
    }
}

const RETRACTED: u8 = 4;

#[derive(Clone, Debug)]
pub struct Record {
    pub counter: i64,
    /// The client whose call authored it, and the landing sequence its local commit took.
    pub client: u32,
    pub sequence: u64,
    pub inserts: Inserts,
    pub deletes: Deletes,
    pub phase: Phase,
    /// Whether its call emptied the field, by a write of the kind's empty value or a removal
    /// (docs/spec/fields/log.yaml, Removed).
    pub emptied: Emptied,
    /// The deployment ran it, whose run wrote the row's key in its own transaction, so the row's
    /// key decides from then (docs/spec/fields/log.yaml, Removed).
    pub answered: bool,
    /// The deployment answered it retracted: it stays in the view until the rows its call wrote
    /// are released, across a reopen (docs/spec/fields/log.yaml, Prepared).
    pub retracted: bool,
    pub pushed: Option<Box<Pushed>>,
}

impl Record {
    #[must_use]
    pub fn new(counter: i64, mutation: Mutation) -> Self {
        Self {
            counter,
            client: 0,
            sequence: 0,
            inserts: Inserts::Few(None),
            deletes: Deletes::default(),
            phase: Phase::Local,
            emptied: Emptied::No,
            answered: false,
            retracted: false,
            pushed: (mutation != Mutation::default()).then(|| {
                Box::new(Pushed {
                    mutation,
                    ..Pushed::default()
                })
            }),
        }
    }

    #[must_use]
    pub fn mutation(&self) -> &Mutation {
        self.pushed
            .as_ref()
            .map_or(&UNPUSHED, |pushed| &pushed.mutation)
    }

    #[must_use]
    pub fn row(&self) -> &[sequence::chunk::op::Op] {
        self.pushed.as_ref().map_or(&[], |pushed| &pushed.row)
    }

    #[must_use]
    pub fn writer(&self) -> Option<sequence::Writer> {
        self.pushed.as_ref().and_then(|pushed| pushed.writer)
    }

    #[must_use]
    pub fn pair(&self) -> Pair {
        self.pushed
            .as_ref()
            .map_or_else(Pair::default, |pushed| pushed.pair)
    }

    /// What it carries, made on the first write.
    pub fn carried(&mut self) -> &mut Pushed {
        self.pushed.get_or_insert_with(Box::default)
    }

    /// Chars its inserts hold.
    #[must_use]
    pub fn chars(&self) -> u32 {
        self.inserts.iter().map(|insert| insert.len).sum()
    }

    /// The index of the char its insert holds at `handle`, and the cells from it to that insert's
    /// end.
    #[must_use]
    pub fn index(&self, handle: Handle) -> Option<(u32, u32)> {
        self.inserts.indexed().find_map(|(at, insert)| {
            let past = handle.checked_sub(insert.handle)?;
            (past < insert.len).then(|| (at + past, insert.len - past))
        })
    }

    /// The handle of its char `index`.
    #[must_use]
    pub fn handle(&self, index: u32) -> Option<Handle> {
        self.inserts.indexed().find_map(|(at, insert)| {
            (index >= at && index < at + insert.len).then(|| insert.handle + (index - at))
        })
    }
}
