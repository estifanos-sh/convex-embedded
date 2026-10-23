use crate::{Hosted, Minted};

/// A document id as a call names it, decoded once where it enters the store: one this device
/// minted ([`Minted`]), which names its table, or one the deployment minted ([`Hosted`]), which
/// names its table by number. Only [`Self::decode`] builds one outside this crate, so a lookup
/// handed a `RowId` holds text of one of the two shapes and never reads it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowId<'a> {
    #[non_exhaustive]
    Minted { text: &'a str, table: &'a str },
    #[non_exhaustive]
    Hosted { text: &'a str, number: u32 },
}

impl<'a> RowId<'a> {
    /// The id `text` spells, or `None` for text of neither shape.
    #[must_use]
    pub fn decode(text: &'a str) -> Option<Self> {
        if let Some(minted) = Minted::decode(text) {
            return Some(Self::Minted {
                text,
                table: minted.table,
            });
        }
        Hosted::decode(text).map(|hosted| Self::Hosted {
            text,
            number: hosted.table,
        })
    }

    /// The text the id spells.
    #[must_use]
    pub const fn text(self) -> &'a str {
        match self {
            Self::Minted { text, .. } | Self::Hosted { text, .. } => text,
        }
    }

    /// The table a minted id names; a hosted id names its table only by number.
    #[must_use]
    pub const fn table(self) -> Option<&'a str> {
        match self {
            Self::Minted { table, .. } => Some(table),
            Self::Hosted { .. } => None,
        }
    }
}
