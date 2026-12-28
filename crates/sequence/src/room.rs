//! docs/spec/sync/peers.yaml, Ranked, Headed, Eras, Marked, Checked

use value::{Digest, Domain, Hasher, Reader, Refusal, Writer};

/// docs/spec/sync/peers.yaml, Ranked
pub const BOUND: u64 = 1 << 62;

/// docs/spec/sync/peers.yaml, Headed
pub const REFERENCES: usize = 2;

/// docs/spec/sync/peers.yaml, Room, Ranked
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Author {
    pub account: u32,
    pub device: u32,
}

impl Author {
    #[must_use]
    pub const fn packed(self) -> u64 {
        ((self.account as u64) << 32) | self.device as u64
    }

    #[must_use]
    pub fn unpacked(author: u64) -> Self {
        Self {
            account: u32::try_from(author >> 32).unwrap_or(u32::MAX),
            device: u32::try_from(author & u64::from(u32::MAX)).unwrap_or(u32::MAX),
        }
    }
}

/// docs/spec/sync/peers.yaml, Eras
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Era {
    pub successions: u32,
    pub removals: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Reference {
    pub author: Author,
    pub turn: u32,
    pub digest: [u8; 32],
    pub era: Era,
    pub depth: u64,
}

impl Reference {
    pub fn encode(&self, out: &mut Writer) {
        out.raw(&self.author.account.to_le_bytes());
        out.raw(&self.author.device.to_le_bytes());
        out.raw(&self.turn.to_le_bytes());
        out.raw(&self.digest);
        out.raw(&self.era.successions.to_le_bytes());
        out.raw(&self.era.removals.to_le_bytes());
        out.raw(&self.depth.to_le_bytes());
    }

    pub fn read(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let word = |input: &mut Reader<'_>| input.array::<4>().map(u32::from_le_bytes);
        Ok(Self {
            author: Author {
                account: word(input)?,
                device: word(input)?,
            },
            turn: word(input)?,
            digest: input.array()?,
            era: Era {
                successions: word(input)?,
                removals: word(input)?,
            },
            depth: u64::from_le_bytes(input.array()?),
        })
    }

    #[must_use]
    pub const fn rank(&self, op: u32) -> Rank {
        Rank {
            era: self.era,
            depth: self.depth,
            author: self.author,
            turn: self.turn,
            op,
        }
    }
}

/// docs/spec/sync/peers.yaml, Ranked
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rank {
    pub era: Era,
    pub depth: u64,
    pub author: Author,
    pub turn: u32,
    pub op: u32,
}

/// docs/spec/sync/peers.yaml, Frame
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FrameId {
    pub author: Author,
    pub turn: u32,
}

impl FrameId {
    #[must_use]
    pub const fn new(author: Author, turn: u32) -> Self {
        Self { author, turn }
    }

    #[must_use]
    pub const fn first(author: Author) -> Self {
        Self::new(author, 0)
    }

    #[must_use]
    pub const fn last(author: Author) -> Self {
        Self::new(author, u32::MAX)
    }
}

/// docs/spec/sync/peers.yaml, Stands
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Record {
    pub writer: crate::Writer,
    pub counter: u64,
}

/// docs/spec/sync/peers.yaml, Headed
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub author: Author,
    pub turn: u32,
    pub anchor: u32,
    pub log: [u8; 32],
    pub era: Era,
    pub body: [u8; 32],
    pub writer: [u8; 17],
    /// docs/spec/fields/ids.yaml, Owner
    pub commit: [u8; 32],
    pub counter: u64,
    pub chain: [u8; 32],
    /// docs/spec/sync/peers.yaml, Headed, Superseded
    pub whole: bool,
    pub deletes: Vec<[u8; 32]>,
    pub references: Vec<Reference>,
    pub digest: [u8; 32],
}

impl Era {
    /// docs/spec/sync/peers.yaml, Ranked
    #[must_use]
    pub fn depth(self, references: &[Reference]) -> u64 {
        references
            .iter()
            .filter(|reference| reference.era == self)
            .map(|reference| reference.depth)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }
}

impl Header {
    #[must_use]
    pub fn depth(&self) -> u64 {
        self.era.depth(&self.references)
    }

    /// docs/spec/sync/peers.yaml, Forked
    #[must_use]
    pub fn chained(&self) -> [u8; 32] {
        let mut hasher = Hasher::new(Domain::ROOM_CHAIN);
        hasher.bytes(&self.chain).bytes(&self.digest);
        hasher.finish()
    }

    /// docs/spec/sync/peers.yaml, Stands
    #[must_use]
    pub fn record(&self) -> Option<Record> {
        (self.writer != [0; 17] || self.counter != 0).then_some(Record {
            writer: crate::Writer(self.writer),
            counter: self.counter,
        })
    }

    #[must_use]
    pub fn reference(&self) -> Reference {
        Reference {
            author: self.author,
            turn: self.turn,
            digest: self.digest,
            era: self.era,
            depth: self.depth(),
        }
    }

    #[must_use]
    pub fn rank(&self, op: u32) -> Rank {
        Rank {
            era: self.era,
            depth: self.depth(),
            author: self.author,
            turn: self.turn,
            op,
        }
    }

    /// docs/spec/fields/ids.yaml, Owner; docs/spec/sync/peers.yaml, Checked
    #[must_use]
    pub fn written(&self, key: &[u8; 32]) -> bool {
        (self.writer == [0; 17] && self.counter == 0)
            || crate::Writer::keyed(key, &self.commit).0 == self.writer
    }

    /// docs/spec/sync/peers.yaml, Checked
    #[must_use]
    pub fn malformed(&self) -> bool {
        BOUND < self.depth()
            || self.references.len() > REFERENCES
            || self.references.iter().any(|reference| {
                (reference.author == self.author && reference.turn >= self.turn)
                    || self.era < reference.era
            })
    }

    pub fn encode(&self, out: &mut Writer) {
        out.raw(&self.author.account.to_le_bytes());
        out.raw(&self.author.device.to_le_bytes());
        out.raw(&self.turn.to_le_bytes());
        out.raw(&self.anchor.to_le_bytes());
        out.raw(&self.log);
        out.raw(&self.era.successions.to_le_bytes());
        out.raw(&self.era.removals.to_le_bytes());
        out.raw(&self.body);
        out.raw(&self.writer);
        out.raw(&self.commit);
        out.raw(&self.counter.to_le_bytes());
        out.raw(&self.chain);
        out.bool(self.whole);
        out.count(self.deletes.len());
        for delete in &self.deletes {
            out.raw(delete);
        }
        out.count(self.references.len());
        for reference in &self.references {
            reference.encode(out);
        }
    }

    pub fn decode(bytes: &[u8], digest: [u8; 32]) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let word = |input: &mut Reader<'_>| input.array::<4>().map(u32::from_le_bytes);
        let author = Author {
            account: word(&mut input)?,
            device: word(&mut input)?,
        };
        let turn = word(&mut input)?;
        let anchor = word(&mut input)?;
        let log = input.array()?;
        let era = Era {
            successions: word(&mut input)?,
            removals: word(&mut input)?,
        };
        let body = input.array()?;
        let writer = input.array()?;
        let commit = input.array()?;
        let counter = u64::from_le_bytes(input.array()?);
        let chain = input.array()?;
        let whole = input.bool()?;
        let count = input.count()?;
        let mut deletes = input.reserve(count);
        for _ in 0..count {
            deletes.push(input.array()?);
        }
        let count = input.count()?;
        let mut references = input.reserve(count);
        for _ in 0..count {
            references.push(Reference::read(&mut input)?);
        }
        input.finish()?;
        Ok(Self {
            author,
            turn,
            anchor,
            log,
            era,
            body,
            writer,
            commit,
            counter,
            chain,
            whole,
            deletes,
            references,
            digest,
        })
    }
}

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    Account(Digest),
    Audience(String),
}

impl Scope {
    pub fn encode(&self, out: &mut Writer) {
        match self {
            Self::Account(root) => {
                out.u64(0);
                out.raw(root);
            }
            Self::Audience(audience) => {
                out.u64(1);
                out.str(audience);
            }
        }
    }

    pub fn read(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(match input.tag(2)? {
            0 => Self::Account(input.array()?),
            _ => Self::Audience(input.str()?),
        })
    }
}

/// docs/spec/sync/peers.yaml, Marked
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    scopes: Vec<(Scope, Vec<(Author, u32)>)>,
}

impl Marks {
    /// docs/spec/sync/peers.yaml, Marked
    #[must_use]
    pub fn decides(&self, scope: &Scope, author: Author, turn: u32) -> bool {
        self.scoped(scope)
            .and_then(|marks| {
                marks
                    .binary_search_by_key(&author, |(held, _)| *held)
                    .ok()
                    .and_then(|at| marks.get(at))
            })
            .is_some_and(|(_, mark)| turn < *mark)
    }

    fn scoped(&self, scope: &Scope) -> Option<&[(Author, u32)]> {
        self.scopes
            .binary_search_by(|(held, _)| held.cmp(scope))
            .ok()
            .and_then(|at| self.scopes.get(at))
            .map(|(_, marks)| marks.as_slice())
    }

    /// docs/spec/sync/peers.yaml, Marked
    pub fn take(&mut self, scope: &Scope, author: Author, turn: u32) {
        let next = turn.saturating_add(1);
        let at = match self.scopes.binary_search_by(|(held, _)| held.cmp(scope)) {
            Ok(at) => at,
            Err(at) => {
                self.scopes.insert(at, (scope.clone(), Vec::new()));
                at
            }
        };
        let Some((_, marks)) = self.scopes.get_mut(at) else {
            return;
        };
        match marks.binary_search_by_key(&author, |(held, _)| *held) {
            Ok(at) => {
                if let Some((_, mark)) = marks.get_mut(at) {
                    *mark = (*mark).max(next);
                }
            }
            Err(at) => marks.insert(at, (author, next)),
        }
    }

    pub fn iter(&self, scope: &Scope) -> impl Iterator<Item = (Author, u32)> + '_ {
        self.scoped(scope).into_iter().flatten().copied()
    }

    pub fn encode(&self, out: &mut Writer) {
        out.count(self.scopes.len());
        for (scope, marks) in &self.scopes {
            scope.encode(out);
            out.count(marks.len());
            for (author, mark) in marks {
                out.raw(&author.account.to_le_bytes());
                out.raw(&author.device.to_le_bytes());
                out.raw(&mark.to_le_bytes());
            }
        }
    }

    pub fn read(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let word = |input: &mut Reader<'_>| input.array::<4>().map(u32::from_le_bytes);
        let mut marks = Self::default();
        for _ in 0..input.count()? {
            let scope = Scope::read(input)?;
            for _ in 0..input.count()? {
                let author = Author {
                    account: word(input)?,
                    device: word(input)?,
                };
                if let Some(turn) = word(input)?.checked_sub(1) {
                    marks.take(&scope, author, turn);
                }
            }
        }
        Ok(marks)
    }
}
