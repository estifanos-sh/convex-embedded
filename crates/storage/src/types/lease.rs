#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lease {
    Free,
    Held { owner: [u8; 16] },
}

impl Lease {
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

    #[must_use]
    pub fn held(&self, owner: [u8; 16]) -> bool {
        self.owner() == Some(owner)
    }
}
