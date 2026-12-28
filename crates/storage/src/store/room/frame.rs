//! docs/spec/sync/peers.yaml, Frame, Departed, Snapshot

use std::collections::BTreeSet;

use sequence::room::{Author, FrameId, Header, Marks, Rank, Reference};

use super::key::{CellKey, Effect, UnitKey, Write};

/// docs/spec/sync/peers.yaml, Departed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    Stay,
    Depart,
}

/// docs/spec/sync/peers.yaml, Snapshot; docs/engineering/lexicon.yaml, Snapshots
pub trait Snapshots {
    /// docs/spec/fields/ids.yaml, Prefix
    fn rowed(&mut self, cell: &CellKey) -> bool;
    fn marks(&mut self, unit: &UnitKey) -> Option<Marks>;
    fn source(&mut self, cell: &CellKey) -> Option<(Reference, u32)>;
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub header: Header,
    pub signature: [u8; 64],
    pub writes: Vec<Write>,
    pub motions: Vec<(u32, Motion)>,
    pub values: Vec<Option<value::Value>>,
}

/// docs/spec/sync/peers.yaml, Headed
pub type Composed = (Vec<Write>, Vec<(u32, Motion)>, Vec<Option<value::Value>>);

pub type Sign<'a> = dyn FnMut(&Header) -> ([u8; 32], [u8; 64]) + 'a;

pub(super) type Hold<'a> = (&'a Header, &'a [u8; 64], Option<&'a [Write]>);

/// docs/spec/sync/peers.yaml, Frame
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Header,
    HeaderAhead,
    BodyAhead,
    Placed {
        settled: u32,
    },
    /// docs/spec/sync/peers.yaml, Stands
    Shadowed,
    Cut,
    Kept,
}

impl Stage {
    pub(super) const fn bodied(self) -> bool {
        matches!(
            self,
            Self::BodyAhead | Self::Placed { .. } | Self::Shadowed | Self::Cut
        )
    }

    pub(super) const fn placed(self) -> bool {
        matches!(self, Self::Placed { .. })
    }

    /// docs/spec/sync/peers.yaml, Frame
    pub(super) const fn awaiting(self) -> Option<Self> {
        match self {
            Self::Placed { .. } => Some(Self::BodyAhead),
            Self::Header => Some(Self::HeaderAhead),
            Self::HeaderAhead | Self::BodyAhead | Self::Shadowed | Self::Cut | Self::Kept => None,
        }
    }

    pub(super) const fn ahead(self) -> bool {
        matches!(self, Self::HeaderAhead | Self::BodyAhead)
    }

    pub(super) const fn settled(self) -> u32 {
        match self {
            Self::Placed { settled } => settled,
            Self::Header
            | Self::HeaderAhead
            | Self::BodyAhead
            | Self::Shadowed
            | Self::Cut
            | Self::Kept => 0,
        }
    }
}

/// docs/spec/sync/peers.yaml, Ranked, Own
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Principal {
    Unnamed,
    Named,
    Owed,
    /// docs/spec/sync/peers.yaml, Unsigned
    Unsigned(Vec<u32>),
}

impl Principal {
    pub(super) fn of(header: &Header) -> Self {
        header.record().map_or(Self::Unnamed, |_| Self::Named)
    }
}

#[derive(Default)]
pub(super) struct Cited {
    pub(super) frame: Option<FrameId>,
    pub(super) namers: BTreeSet<FrameId>,
    pub(super) sourced: u32,
}

impl Cited {
    pub(super) fn is_idle(&self) -> bool {
        self.frame.is_none() && self.namers.is_empty() && self.sourced == 0
    }
}

/// docs/spec/sync/peers.yaml, Frame
pub(super) struct Held {
    pub(super) header: Header,
    pub(super) signature: [u8; 64],
    pub(super) writes: Vec<Write>,
    /// docs/spec/sync/peers.yaml, Departed
    pub(super) motions: Vec<(u32, Motion)>,
    pub(super) values: Vec<Option<value::Value>>,
    by_cell: Box<[usize]>,
    pub(super) stage: Stage,
    /// docs/spec/sync/peers.yaml, Withdrawn
    pub(super) withdrawn: Option<BTreeSet<UnitKey>>,
    /// docs/spec/sync/peers.yaml, Ranked
    pub(super) under: u32,
    /// docs/spec/sync/peers.yaml, Superseded
    pub(super) standing: u32,
    pub(super) principal: Principal,
}

impl Held {
    pub(super) fn new(header: Header, signature: [u8; 64], stage: Stage) -> Self {
        Self {
            principal: Principal::of(&header),
            header,
            signature,
            writes: Vec::new(),
            motions: Vec::new(),
            values: Vec::new(),
            by_cell: Box::default(),
            stage,
            withdrawn: None,
            under: 0,
            standing: 0,
        }
    }

    pub(super) fn fill(&mut self, frame: &Frame) {
        self.writes.clone_from(&frame.writes);
        self.motions.clone_from(&frame.motions);
        self.values.clone_from(&frame.values);
        let mut by_cell: Vec<usize> = (0..self.writes.len()).collect();
        by_cell.sort_by(|left, right| {
            let cell = |op: &usize| self.writes.get(*op).map(|write| &write.cell);
            cell(left).cmp(&cell(right))
        });
        self.by_cell = by_cell.into_boxed_slice();
    }

    pub(super) fn empty(&mut self) {
        self.writes = Vec::new();
        self.values = Vec::new();
        self.by_cell = Box::default();
    }

    pub(super) fn position(&self, cell: &CellKey) -> Option<usize> {
        let at = |op: &usize| self.writes.get(*op).map(|write| &write.cell);
        let from = self.by_cell.partition_point(|op| at(op) < Some(cell));
        self.by_cell
            .get(from)
            .copied()
            .filter(|op| at(op) == Some(cell))
    }

    pub(super) fn positions<'a>(&'a self, unit: &'a UnitKey) -> impl Iterator<Item = usize> + 'a {
        let at = |op: &usize| self.writes.get(*op).map(Write::unit);
        let from = self.by_cell.partition_point(|op| at(op) < Some(unit));
        self.by_cell
            .iter()
            .skip(from)
            .copied()
            .take_while(move |op| at(op) == Some(unit))
    }

    pub(super) fn frame(&self) -> Frame {
        Frame {
            header: self.header.clone(),
            signature: self.signature,
            writes: self.writes.clone(),
            motions: self.motions.clone(),
            values: self.values.clone(),
        }
    }

    pub(super) fn anchor(&self) -> (u32, u32, Author, u32) {
        (
            self.header.era.successions,
            self.header.anchor,
            self.header.author,
            self.header.turn,
        )
    }

    pub(super) fn rank(&self, op: usize) -> Rank {
        self.header.rank(u32::try_from(op).unwrap_or(u32::MAX))
    }

    /// docs/spec/sync/peers.yaml, Absorbed
    pub(super) const fn absorbed(&self) -> bool {
        self.under > 0
    }

    /// docs/spec/sync/peers.yaml, Checked, Superseded
    pub(super) fn refutes(header: &Header, writes: &[Write]) -> bool {
        !header.whole
            && writes.iter().any(|write| {
                write.cell.unit.field.is_some() || matches!(write.effect, Effect::Sum(_))
            })
    }
}
