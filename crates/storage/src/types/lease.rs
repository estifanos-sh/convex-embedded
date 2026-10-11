/// An item the device has in flight: a scheduled job it runs, an upload it sends.
///
/// An owner is one store instance's stay in one partition (`(open_id, partition)`), minted when
/// the instance opens and again whenever it moves partition. An item a stay holds is not taken
/// by another claim while that stay lasts; once it ends, by a close, a crash or a move, the next
/// claim takes the item, since its holder can no longer settle it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lease {
    Free,
    Held { owner: [u8; 16] },
}

impl Lease {
    /// The lease as the store keeps it: its owner's bytes, or none.
    pub(crate) fn decode(owner: Option<&[u8]>) -> Option<Self> {
        match owner {
            None => Some(Self::Free),
            Some(owner) => Some(Self::Held {
                owner: <[u8; 16]>::try_from(owner).ok()?,
            }),
        }
    }

    #[must_use]
    pub fn owner(&self) -> Option<[u8; 16]> {
        match self {
            Self::Free => None,
            Self::Held { owner } => Some(*owner),
        }
    }

    /// Whether the stay `owner` names holds the item.
    #[must_use]
    pub fn held(&self, owner: [u8; 16]) -> bool {
        self.owner() == Some(owner)
    }
}
