use crate::{Hosted, Minted};

/// docs/spec/storage/ids.md, Minted, Spelled
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowId<'a> {
    #[non_exhaustive]
    Minted { text: &'a str, table: &'a str },
    #[non_exhaustive]
    Hosted { text: &'a str, number: u32 },
}

impl<'a> RowId<'a> {
    /// docs/spec/storage/ids.md, Minted, Spelled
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

    /// docs/spec/storage/ids.md, Minted, Spelled
    #[must_use]
    pub const fn text(self) -> &'a str {
        match self {
            Self::Minted { text, .. } | Self::Hosted { text, .. } => text,
        }
    }

    /// docs/spec/storage/ids.md, Minted, Spelled
    #[must_use]
    pub const fn table(self) -> Option<&'a str> {
        match self {
            Self::Minted { table, .. } => Some(table),
            Self::Hosted { .. } => None,
        }
    }
}
