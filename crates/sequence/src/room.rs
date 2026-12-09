//! A room's order (docs/spec/sync/peers.yaml, Ranked, Checked): the room author, the era, the
//! 60-byte reference, a frame's header and the rank its header alone derives, the scope an order is
//! kept in, the marks a fold unit keeps a room author of a scope, and the standing reset of one
//! cell's placed writes over its landed floor.
//! `packages/embedded/src/sequence/room.ts` is the same rule in TypeScript.

use value::{Domain, Hasher, Reader, Refusal, Writer};

/// docs/spec/sync/peers.yaml, Ranked: an honest end names no frame of its own era at or past this
/// depth, so honest depth never passes it (`honest_bounded`).
pub const BOUND: u64 = 1 << 62;

/// docs/spec/sync/peers.yaml, Ranked: the references a header may carry, `prev` and `top`.
pub const REFERENCES: usize = 2;

/// A reference's encoded bytes: author 8, turn 4, digest 32, era 8, depth 8.
pub const REFERENCE: usize = 60;

/// A room author: the account's place in the audience log and the device's in its account log,
/// both from 1; `(0, 0)` is the synthesized source's (docs/spec/sync/peers.yaml, Room, Ranked).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Author {
    pub account: u32,
    pub device: u32,
}

impl Author {
    /// The reserved author of a write no room frame made.
    pub const SYNTHESIZED: Self = Self {
        account: 0,
        device: 0,
    };
}

/// docs/spec/sync/peers.yaml, Ranked: `(successions, removals)`, compared in that order, so a frame
/// anchored past a succession stands above every frame before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Era {
    pub successions: u32,
    pub removals: u32,
}

/// A frame as another names it: the named header's own author, turn, digest, era and depth.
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

    /// The rank of this reference's write `op`, as a landed cell's source states it.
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

/// docs/spec/sync/peers.yaml, Ranked: `(era, depth, room author, room turn, op index)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rank {
    pub era: Era,
    pub depth: u64,
    pub author: Author,
    pub turn: u32,
    pub op: u32,
}

/// What a room frame's header states of its order (docs/spec/sync/peers.yaml, Ranked): its author
/// and turn, its anchor and the audience log's chain digest there, its era, its body's digest,
/// its principal record (its writer, as its replica derives it, and its counter), the chain of its
/// author's frames before it (Forked), the membership deletes it carries by digest, and its
/// references. `digest` is the signed header's own, which its namers copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub author: Author,
    pub turn: u32,
    pub anchor: u32,
    pub log: [u8; 32],
    pub era: Era,
    pub body: [u8; 32],
    pub writer: [u8; 17],
    pub counter: u64,
    pub chain: [u8; 32],
    pub deletes: Vec<[u8; 32]>,
    pub references: Vec<Reference>,
    pub digest: [u8; 32],
}

impl Header {
    /// One past the greatest depth its references carry in its own era, one of an earlier era
    /// counting 0 (`depth_frame_only`).
    #[must_use]
    pub fn depth(&self) -> u64 {
        self.references
            .iter()
            .filter(|reference| reference.era == self.era)
            .map(|reference| reference.depth)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// docs/spec/sync/peers.yaml, Forked: the chain through this frame, `sync/room-chain` over the
    /// chain before it and its digest, which its author's next frame states.
    #[must_use]
    pub fn chained(&self) -> [u8; 32] {
        let mut hasher = Hasher::new(Domain::ROOM_CHAIN);
        hasher.bytes(&self.chain).bytes(&self.digest);
        hasher.finish()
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

    /// docs/spec/sync/peers.yaml, Checked: a header that refutes itself, a depth past the bound,
    /// more than two references, a reference to its own author other than the previous turn's, or
    /// one of a later era than its own (`malformed_convicts`).
    #[must_use]
    pub fn malformed(&self) -> bool {
        BOUND < self.depth()
            || self.references.len() > REFERENCES
            || self.references.iter().any(|reference| {
                (reference.author == self.author
                    && reference.turn.checked_add(1) != Some(self.turn))
                    || self.era < reference.era
            })
    }

    /// The header's order fields and its principal record as they travel and are signed; the
    /// record id and its parts go beside them in the frame.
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
        out.raw(&self.counter.to_le_bytes());
        out.raw(&self.chain);
        out.count(self.deletes.len());
        for delete in &self.deletes {
            out.raw(delete);
        }
        out.count(self.references.len());
        for reference in &self.references {
            reference.encode(out);
        }
    }

    /// The header `encode` wrote, under the signed header's `digest`.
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
        let counter = u64::from_le_bytes(input.array()?);
        let chain = input.array()?;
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
            counter,
            chain,
            deletes,
            references,
            digest,
        })
    }
}

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    Account { root: [u8; 32] },
    Audience { audience: String },
}

impl Scope {
    pub fn encode(&self, out: &mut Writer) {
        match self {
            Self::Account { root } => {
                out.u64(0);
                out.raw(root);
            }
            Self::Audience { audience } => {
                out.u64(1);
                out.str(audience);
            }
        }
    }

    pub fn read(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(match input.tag(2)? {
            0 => Self::Account {
                root: input.array()?,
            },
            _ => Self::Audience {
                audience: input.str()?,
            },
        })
    }
}

/// docs/spec/sync/peers.yaml, Ranked
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    scopes: Vec<(Scope, Vec<(Author, u32)>)>,
}

impl Marks {
    /// docs/spec/sync/peers.yaml, Ranked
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

    /// docs/spec/sync/peers.yaml, Ranked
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

/// docs/spec/sync/peers.yaml, Ranked: a cell's standing reset, of its placed resets given from the
/// greatest rank down: the first whose record the record floor does not absorb. The record floor
/// absorbs every placed reset ranked below its cell's landed source, so no reset at or below the
/// floor stands; the sums ranked above the standing reset add over it, and where none stands every
/// sum adds over the landed content, for under Convex's order a sum commits after everything the
/// answer holds. So the sorted fold of the cell's placed writes is the standing reset and the sums
/// above it, whatever order they were placed in.
pub fn stand(
    mut resets: &mut dyn Iterator<Item = Rank>,
    absorbed: &mut dyn FnMut(&Rank) -> bool,
) -> Option<Rank> {
    Iterator::find(&mut resets, |rank| !absorbed(rank))
}
