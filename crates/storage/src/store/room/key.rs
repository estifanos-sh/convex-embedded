//! docs/spec/sync/peers.yaml, Projected, Departed, Ranked, Frame

use sequence::room::Author;

/// docs/spec/sync/peers.yaml, Ranked
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Reset,
    Sum(i64),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RowKey {
    Packed { length: u8, bytes: [u8; ROW] },
    Shared(std::sync::Arc<[u8]>),
}

const ROW: usize = 30;

impl RowKey {
    #[must_use]
    pub fn new(packed: &[u8]) -> Self {
        let mut bytes = [0; ROW];
        match (bytes.get_mut(..packed.len()), u8::try_from(packed.len())) {
            (Some(at), Ok(length)) => {
                at.copy_from_slice(packed);
                Self::Packed { length, bytes }
            }
            _ => Self::Shared(std::sync::Arc::from(packed)),
        }
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Packed { length, bytes } => bytes.get(..usize::from(*length)).unwrap_or_default(),
            Self::Shared(bytes) => bytes,
        }
    }
}

impl Default for RowKey {
    fn default() -> Self {
        Self::Packed {
            length: 0,
            bytes: [0; ROW],
        }
    }
}

/// docs/spec/sync/peers.yaml, Projected, Departed
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnitKey {
    pub table: u32,
    pub row: RowKey,
    pub field: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellKey {
    pub unit: UnitKey,
    pub field: u32,
}

impl CellKey {
    #[must_use]
    pub fn low() -> Self {
        Self::first_of(0, RowKey::default())
    }

    pub(super) fn first_of(table: u32, row: RowKey) -> Self {
        Self {
            unit: UnitKey {
                table,
                row,
                field: None,
            },
            field: 0,
        }
    }
}

impl UnitKey {
    pub(super) fn of_row(&self, table: u32, row: &RowKey) -> bool {
        self.table == table && self.row == *row
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub cell: CellKey,
    pub effect: Effect,
}

impl Write {
    #[must_use]
    pub const fn unit(&self) -> &UnitKey {
        &self.cell.unit
    }
}

/// docs/spec/sync/peers.yaml, Frame
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct FrameId {
    pub(super) author: Author,
    pub(super) turn: u32,
}

impl FrameId {
    pub(super) const fn new(author: Author, turn: u32) -> Self {
        Self { author, turn }
    }

    pub(super) const fn first(author: Author) -> Self {
        Self::new(author, 0)
    }

    pub(super) const fn last(author: Author) -> Self {
        Self::new(author, u32::MAX)
    }
}

pub(super) type Op = (Author, u32, u32);
