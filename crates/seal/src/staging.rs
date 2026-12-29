//! docs/spec/sync/keys.yaml, Staged

use value::Digest;

use crate::{Audience, Moves};

/// docs/spec/sync/keys.yaml, Staged
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Live(u32),
    Keyed,
    Superseded,
    Reaped,
    Tainted,
}

impl Stage {
    /// docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub fn file(
        self,
        audience: &Audience,
        (account, recipient): (&Digest, &[u8; 32]),
        held: Option<&[u8; 32]>,
    ) -> Option<Self> {
        let Self::Live(wraps) = self else {
            return None;
        };
        if !audience.stands(account) || audience.latest_recipient(account) != Some(recipient) {
            return None;
        }
        match held {
            None => Some(Self::Live(wraps.saturating_add(1))),
            Some(held) => (held == recipient).then_some(self),
        }
    }

    /// docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub fn carry(self, moves: &Moves, held: &dyn Fn(&Digest) -> Option<[u8; 32]>) -> Self {
        let falsified = || {
            moves.killed()
                || moves.removed().is_some_and(|member| held(member).is_some())
                || moves
                    .places()
                    .any(|(account, to)| held(account).is_some_and(|wrapped| wrapped != *to))
        };
        match self {
            Self::Live(_) if falsified() => Self::Tainted,
            other => other,
        }
    }

    /// docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub fn keys(self, audience: &Audience) -> bool {
        matches!(self, Self::Live(wraps) if wraps as usize == audience.count())
    }
}
