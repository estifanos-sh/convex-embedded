//! A pending record of the held field: the inserts it placed, each by the cell its first char
//! followed, and the cells it deletes, by identity (wmint2.md C1).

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
    /// The cell its first char followed when it was authored, none at the start; its anchor is
    /// that cell's identity as it stands.
    pub after: Option<Handle>,
    /// The record's index of its first char.
    pub index: u32,
    pub len: u32,
    /// Its first char's cell in the view, which holds its text.
    pub handle: Handle,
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

/// What a row keyed against: its chunk answer's control version and the row's version that
/// answer read (build5.md §2.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pair {
    pub control: Option<Version>,
    pub row: Option<Version>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Local,
    Minted,
    Sent,
}

/// Whose record a held field holds: this device's own, or a session member's by its place
/// (docs/spec/sync/peers.yaml, Placed). Counters are each author's own, so a record is named by
/// its place and counter together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Place {
    Own,
    Member(u32),
}

/// A record's identity: its author's place and its counter there.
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
    pub const fn member(place: u32, counter: i64) -> Self {
        Self {
            place: Place::Member(place),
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

#[derive(Clone, Debug)]
pub struct Record {
    pub counter: i64,
    pub mutation: Mutation,
    /// The client whose call authored it, and the landing sequence its local commit took.
    pub client: u32,
    pub sequence: u64,
    pub inserts: Vec<Insert>,
    pub deletes: Vec<Delete>,
    pub phase: Phase,
    /// Its row once a call minted it: its deletes, then its insert's spans.
    pub row: Vec<sequence::chunk::op::Op>,
    /// The writer the call that minted it pushed under, whose status and markers settle it after a
    /// rotation (docs/spec/sync/reclaim.yaml, Rotate).
    pub writer: Option<sequence::Writer>,
    /// The pair its row keyed against, which the row goes with again, byte for byte, after a
    /// reopen (docs/spec/sync/push.yaml, Lost).
    pub pair: Pair,
}

impl Record {
    #[must_use]
    pub const fn new(counter: i64, mutation: Mutation) -> Self {
        Self {
            counter,
            mutation,
            client: 0,
            sequence: 0,
            inserts: Vec::new(),
            deletes: Vec::new(),
            phase: Phase::Local,
            row: Vec::new(),
            writer: None,
            pair: Pair {
                control: None,
                row: None,
            },
        }
    }

    /// Chars its inserts hold.
    #[must_use]
    pub fn chars(&self) -> u32 {
        self.inserts.iter().map(|insert| insert.len).sum()
    }

    /// The handle of its char `index`.
    #[must_use]
    pub fn handle(&self, index: u32) -> Option<Handle> {
        self.inserts.iter().find_map(|insert| {
            (index >= insert.index && index < insert.index + insert.len)
                .then(|| insert.handle + (index - insert.index))
        })
    }
}
