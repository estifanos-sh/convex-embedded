//! docs/spec/storage/durability.md, Marker

/// docs/spec/storage/durability.md, Marker: one frame record a room keeps, by its author (packed
/// account and device) and turn: the frame's wire form where it holds the frame, and its author's
/// signature of the `rejected` verdict that names it where it holds one; neither drops the record.
/// `owed`: the frame is this device's own, its record owed its answer (docs/spec/sync/peers.yaml,
/// Released), which the settle of the record's push clears in its commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub author: u64,
    pub turn: u32,
    pub frame: Option<Vec<u8>>,
    pub verdict: Option<[u8; 64]>,
    pub owed: bool,
}

/// docs/spec/storage/durability.md, Marker: one signed fact a room keeps, by its kind and key,
/// with its entry, or none to drop it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fact {
    pub kind: u8,
    pub key: Vec<u8>,
    pub entry: Option<Vec<u8>>,
}

/// docs/spec/storage/durability.md, Marker: what a room changed since the store last took it, its
/// frame records and facts, each kept in place in the commit of its event or render.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keep {
    pub frames: Vec<Kept>,
    pub facts: Vec<Fact>,
}

impl Keep {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.frames.is_empty() && self.facts.is_empty()
    }
}

/// What the store keeps of a room: its frame records in author and turn order, its facts. entries
/// by kind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    pub frames: Vec<Kept>,
    pub facts: Vec<(u8, Vec<u8>)>,
}

impl Stored {
    /// How many records it holds.
    #[must_use]
    pub const fn records(&self) -> usize {
        self.frames.len() + self.facts.len()
    }

    /// The bytes its frames, verdicts and facts hold.
    #[must_use]
    pub fn bytes(&self) -> usize {
        let frames: usize = self
            .frames
            .iter()
            .map(|kept| {
                kept.frame.as_ref().map_or_default(Vec::len)
                    + kept.verdict.map_or_default(|verdict| verdict.len())
            })
            .sum();
        let facts: usize = self.facts.iter().map(|(_, entry)| entry.len()).sum();
        frames + facts
    }
}
