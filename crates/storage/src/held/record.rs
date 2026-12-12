//! A pending record of the held field: the inserts it placed, each by the cell its first char
//! followed, and the cells it deletes, by identity (wmint2.md C1).

use std::num::NonZeroU32;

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

/// A field's version: the control's fold counter and that fold's own random bits, an identity
/// compared for equality only (build5.md §2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub counter: u64,
    pub nonce: u64,
}

impl Version {
    /// docs/spec/fields/log.yaml, Reseeded
    pub const FIRST: Self = Self {
        counter: 0,
        nonce: 0,
    };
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

impl Pair {
    /// docs/spec/fields/log.yaml, Reseeded
    #[must_use]
    pub fn replaced(self, seeded: Option<Version>) -> bool {
        let keyed = self.control.or_else(|| self.seed.map(|_| Version::FIRST));
        match (keyed, seeded) {
            (Some(keyed), Some(seeded)) => {
                keyed.counter < seeded.counter
                    || (keyed.counter == seeded.counter && keyed != seeded)
            }
            _ => false,
        }
    }

    /// docs/spec/mutations/revisions.yaml, Patch
    #[must_use]
    pub fn minted(self, keyed: Self) -> Self {
        match keyed.control {
            None => keyed,
            Some(control) => Self {
                control: Some(self.control.unwrap_or(control)),
                row: keyed.row,
                seed: self.seed.or(keyed.seed),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Local,
    Minted,
    Sent,
}

/// docs/spec/fields/log.yaml, Removed, Prepared
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Answer {
    #[default]
    Unanswered,
    Answered,
    /// It stays in the view until the rows its call wrote are released, across a reopen.
    Retracted,
}

impl Answer {
    #[must_use]
    pub const fn answered(self) -> bool {
        !matches!(self, Self::Unanswered)
    }

    #[must_use]
    pub const fn retracted(self) -> bool {
        matches!(self, Self::Retracted)
    }
}

/// docs/spec/fields/log.yaml, Stage
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Local,
    Answered,
    Minted(Answer),
    Sent(Answer),
}

impl Stage {
    #[must_use]
    pub const fn phase(self) -> Phase {
        match self {
            Self::Local | Self::Answered => Phase::Local,
            Self::Minted(_) => Phase::Minted,
            Self::Sent(_) => Phase::Sent,
        }
    }

    #[must_use]
    pub const fn answer(self) -> Answer {
        match self {
            Self::Local => Answer::Unanswered,
            Self::Answered => Answer::Answered,
            Self::Minted(answer) | Self::Sent(answer) => answer,
        }
    }

    #[must_use]
    pub const fn answered(self) -> bool {
        self.answer().answered()
    }

    #[must_use]
    pub const fn retracted(self) -> bool {
        self.answer().retracted()
    }

    #[must_use]
    pub const fn landed(self) -> bool {
        matches!(self, Self::Sent(_)) || self.answered()
    }

    pub const fn mint(&mut self) {
        *self = Self::Minted(self.answer());
    }

    pub const fn send(&mut self) {
        *self = Self::Sent(self.answer());
    }

    pub const fn release(&mut self) {
        *self = Self::Local;
    }

    pub fn settle(&mut self, answer: Answer) {
        match self {
            Self::Local | Self::Answered => {
                if answer.answered() {
                    *self = Self::Answered;
                }
            }
            Self::Minted(held) | Self::Sent(held) => *held = answer.max(*held),
        }
    }

    /// docs/spec/fields/log.yaml, Prepared
    #[must_use]
    pub const fn kept(retracted: bool, row: bool) -> Option<Self> {
        match (row, retracted) {
            (false, false) => Some(Self::Local),
            (false, true) => None,
            (true, false) => Some(Self::Minted(Answer::Unanswered)),
            (true, true) => Some(Self::Minted(Answer::Retracted)),
        }
    }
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
/// apart so a record that only deletes holds no room for it.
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

/// What a record holds past its first insert and outside a keystroke's footprint: its other
/// inserts, its deletes and what a call carries, behind the one pointer a record keeps for them.
#[derive(Clone, Debug, Default)]
struct More {
    /// Every insert, the first included, once it holds more than one.
    inserts: Vec<Insert>,
    deletes: Vec<Delete>,
    pushed: Option<Box<Pushed>>,
}

/// A pending record. Its counter is its place in [`super::Records`], so it holds none; a
/// keystroke's one insert lies in its own footprint, and everything else behind one pointer, so
/// a keystroke's record takes 40 bytes.
#[derive(Clone, Debug)]
pub struct Record {
    /// The client whose call authored it, and the landing sequence its local commit took.
    pub client: u32,
    /// Its slot's path link in [`super::Records`], which nothing else reads.
    pub(super) link: std::cell::Cell<u32>,
    pub sequence: u64,
    /// Its one insert while it holds one, else of no chars.
    first: Insert,
    more: Option<Box<More>>,
    pub stage: Stage,
    /// Whether its call emptied the field, by a write of the kind's empty value or a removal
    /// (docs/spec/fields/log.yaml, Removed).
    pub emptied: Emptied,
}

const _: () = assert!(size_of::<Record>() <= 40);

const NO_INSERT: Insert = Insert {
    after: None,
    len: 0,
    handle: 0,
};

impl Record {
    #[must_use]
    pub fn new(mutation: Mutation) -> Self {
        Self {
            client: 0,
            link: std::cell::Cell::new(0),
            sequence: 0,
            first: NO_INSERT,
            more: (mutation != Mutation::default()).then(|| {
                Box::new(More {
                    pushed: Some(Box::new(Pushed {
                        mutation,
                        ..Pushed::default()
                    })),
                    ..More::default()
                })
            }),
            stage: Stage::Local,
            emptied: Emptied::No,
        }
    }

    fn more(&mut self) -> &mut More {
        self.more.get_or_insert_with(Box::default)
    }

    fn pushed(&self) -> Option<&Pushed> {
        self.more.as_ref()?.pushed.as_deref()
    }

    #[must_use]
    pub fn mutation(&self) -> &Mutation {
        self.pushed().map_or(&UNPUSHED, |pushed| &pushed.mutation)
    }

    #[must_use]
    pub fn row(&self) -> &[sequence::chunk::op::Op] {
        self.pushed().map_or(&[], |pushed| &pushed.row)
    }

    #[must_use]
    pub fn writer(&self) -> Option<sequence::Writer> {
        self.pushed().and_then(|pushed| pushed.writer)
    }

    #[must_use]
    pub fn pair(&self) -> Pair {
        self.pushed()
            .map_or_else(Pair::default, |pushed| pushed.pair)
    }

    /// What it carries, made on the first write.
    pub fn carried(&mut self) -> &mut Pushed {
        self.more().pushed.get_or_insert_with(Box::default)
    }

    /// What it carries, once a call made or minted it.
    pub fn carried_mut(&mut self) -> Option<&mut Pushed> {
        self.more.as_mut()?.pushed.as_deref_mut()
    }

    /// Its inserts in the order of their chars, each holding the record's chars after those of
    /// the ones before it.
    #[must_use]
    pub fn inserts(&self) -> &[Insert] {
        match &self.more {
            Some(more) if !more.inserts.is_empty() => &more.inserts,
            _ if self.first.len > 0 => std::slice::from_ref(&self.first),
            _ => &[],
        }
    }

    pub fn inserts_mut(&mut self) -> &mut [Insert] {
        match &mut self.more {
            Some(more) if !more.inserts.is_empty() => &mut more.inserts,
            _ if self.first.len > 0 => std::slice::from_mut(&mut self.first),
            _ => &mut [],
        }
    }

    /// Holds `insert` after its other inserts; one of no chars holds nothing.
    pub fn push_insert(&mut self, insert: Insert) {
        if insert.len == 0 {
            return;
        }
        let held = self.more.as_ref().map_or_default(|more| more.inserts.len());
        if held == 0 && self.first.len == 0 {
            self.first = insert;
            return;
        }
        let first = std::mem::replace(&mut self.first, NO_INSERT);
        let more = self.more();
        if first.len > 0 {
            more.inserts.reserve_exact(2);
            more.inserts.push(first);
        }
        more.inserts.push(insert);
    }

    /// Each insert with the record's index of its first char.
    pub fn indexed(&self) -> impl Iterator<Item = (u32, &Insert)> {
        self.inserts().iter().scan(0, |index, insert| {
            let at = *index;
            *index += insert.len;
            Some((at, insert))
        })
    }

    /// The cells it deletes, by identity.
    #[must_use]
    pub fn deletes(&self) -> &[Delete] {
        self.more.as_ref().map_or(&[], |more| &more.deletes)
    }

    pub fn deletes_mut(&mut self) -> &mut [Delete] {
        self.more.as_mut().map_or(&mut [], |more| &mut more.deletes)
    }

    pub fn push_delete(&mut self, delete: Delete) {
        self.more().deletes.push(delete);
    }

    /// Its deletes from now on.
    pub fn set_deletes(&mut self, deletes: Vec<Delete>) {
        if deletes.is_empty() && self.more.is_none() {
            return;
        }
        self.more().deletes = deletes;
    }

    /// Chars its inserts hold.
    #[must_use]
    pub fn chars(&self) -> u32 {
        self.inserts().iter().map(|insert| insert.len).sum()
    }

    /// The index of the char its insert holds at `handle`, and the cells from it to that insert's
    /// end.
    #[must_use]
    pub fn index(&self, handle: Handle) -> Option<(u32, u32)> {
        self.indexed().find_map(|(at, insert)| {
            let past = handle.checked_sub(insert.handle)?;
            (past < insert.len).then(|| (at + past, insert.len - past))
        })
    }

    /// The handle of its char `index`.
    #[must_use]
    pub fn handle(&self, index: u32) -> Option<Handle> {
        self.indexed().find_map(|(at, insert)| {
            (index >= at && index < at + insert.len).then(|| insert.handle + (index - at))
        })
    }
}
