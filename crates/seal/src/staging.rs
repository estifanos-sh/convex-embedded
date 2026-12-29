//! docs/spec/sync/keys.yaml, Staged, Succeeded

use value::Digest;

use crate::Audience;
use crate::layout::Entry;

/// docs/spec/sync/keys.yaml, Staged
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stage {
    pub base: u32,
    pub claims: u32,
}

/// docs/spec/sync/keys.yaml, Staged, Succeeded
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Claim {
    Wrap(Digest, [u8; 32]),
    Mark(Digest),
    Left(Digest),
}

impl Claim {
    #[must_use]
    pub const fn account(&self) -> &Digest {
        match self {
            Self::Wrap(account, _) | Self::Mark(account) | Self::Left(account) => account,
        }
    }
}

/// docs/spec/sync/keys.yaml, Succeeded
pub trait Prior {
    fn named(&self, account: &Digest) -> bool;
    fn fell(&self, account: &Digest) -> bool;
    fn signed(&self, account: &Digest) -> bool;
    fn admitted(&self) -> u32;

    fn stood(&self, account: &Digest) -> bool {
        self.named(account) && !self.fell(account)
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn ordered(&self, carried: &[Digest], left: &[Digest], fell: &[Digest]) -> bool {
        let mut claimed: Vec<&Digest> = carried.iter().chain(left).chain(fell).collect();
        let count = claimed.len();
        claimed.sort_unstable();
        claimed.dedup();
        carried.iter().all(|account| self.stood(account))
            && left
                .iter()
                .all(|account| self.named(account) && self.signed(account))
            && fell.iter().all(|account| self.fell(account))
            && claimed.len() == count
            && u32::try_from(count) == Ok(self.admitted())
    }
}

/// docs/spec/sync/keys.yaml, Succeeded
pub struct Replayed<'a> {
    pub at: &'a Audience,
    pub past: &'a [Entry],
}

impl Prior for Replayed<'_> {
    fn named(&self, account: &Digest) -> bool {
        self.at.admits(account)
    }

    fn fell(&self, account: &Digest) -> bool {
        self.at.fallen(account)
    }

    fn signed(&self, account: &Digest) -> bool {
        self.past.iter().any(|entry| {
            entry
                .body
                .anchor
                .as_ref()
                .is_some_and(|anchor| anchor.account == *account)
        })
    }

    fn admitted(&self) -> u32 {
        self.at.count()
    }
}

impl Stage {
    #[must_use]
    pub const fn opened(base: u32) -> Self {
        Self { base, claims: 0 }
    }

    /// docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub fn live(self, audience: &Audience) -> bool {
        audience.shaken() <= self.base
    }

    /// docs/spec/sync/keys.yaml, Staged, Succeeded
    #[must_use]
    pub fn claim(
        self,
        audience: &Audience,
        prior: Option<&dyn Prior>,
        claim: &Claim,
        held: Option<&Claim>,
    ) -> Option<Self> {
        let account = claim.account();
        let prior = prior.filter(|_| audience.heir());
        let unsaid = audience.kind(account).is_none();
        let true_ = match claim {
            Claim::Wrap(_, recipient) => {
                audience.stands(account) && audience.latest_recipient(account) == Some(recipient)
            }
            Claim::Mark(_) => {
                audience.fallen(account) || unsaid && prior.is_some_and(|prior| prior.fell(account))
            }
            Claim::Left(_) => {
                unsaid && prior.is_some_and(|prior| prior.named(account) && prior.signed(account))
            }
        };
        match held {
            _ if !true_ || !self.live(audience) => None,
            None => Some(Self {
                claims: self.claims.saturating_add(1),
                ..self
            }),
            Some(held) => (held == claim).then_some(self),
        }
    }

    /// docs/spec/sync/keys.yaml, Staged, Succeeded
    #[must_use]
    pub fn keys(self, audience: &Audience, prior: Option<&dyn Prior>) -> bool {
        let admitted = prior
            .filter(|_| audience.heir())
            .map_or_else(|| audience.count(), Prior::admitted);
        self.live(audience) && self.claims == admitted
    }
}
