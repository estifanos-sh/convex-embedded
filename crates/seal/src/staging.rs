//! docs/spec/sync/keys.yaml, Staged, Succeeded

use value::Digest;

use crate::layout::Entry;
use crate::{Audience, Refusal};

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
    /// docs/spec/sync/keys.yaml, Anchored
    Node(u32),
}

impl Claim {
    /// docs/spec/sync/keys.yaml, Staged
    #[must_use]
    pub const fn account(&self) -> Option<&Digest> {
        match self {
            Self::Wrap(account, _) | Self::Mark(account) | Self::Left(account) => Some(account),
            Self::Node(_) => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    #[must_use]
    pub const fn node(&self) -> Option<u32> {
        match self {
            Self::Wrap(..) | Self::Mark(_) | Self::Left(_) => None,
            Self::Node(at) => Some(*at),
        }
    }
}

/// docs/spec/sync/keys.yaml, Succeeded
pub trait Prior {
    fn named(&self, account: &Digest) -> bool;
    /// docs/spec/sync/keys.yaml, Succeeded
    fn fell(&self, account: &Digest) -> Result<bool, Refusal>;
    fn signed(&self, account: &Digest) -> bool;
    fn admitted(&self) -> u32;

    /// docs/spec/sync/keys.yaml, Succeeded
    fn stood(&self, account: &Digest) -> Result<bool, Refusal> {
        Ok(self.named(account) && !self.fell(account)?)
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    fn ordered(
        &self,
        carried: &[Digest],
        left: &[Digest],
        fell: &[Digest],
    ) -> Result<bool, Refusal> {
        let mut claimed: Vec<&Digest> = carried.iter().chain(left).chain(fell).collect();
        let count = claimed.len();
        claimed.sort_unstable();
        claimed.dedup();
        let carried = carried.iter().try_fold(true, |all, account| {
            Ok::<_, Refusal>(self.stood(account)? && all)
        })?;
        let fell = fell.iter().try_fold(true, |all, account| {
            Ok::<_, Refusal>(self.fell(account)? && all)
        })?;
        Ok(carried
            && fell
            && left
                .iter()
                .all(|account| self.named(account) && self.signed(account))
            && claimed.len() == count
            && u32::try_from(count) == Ok(self.admitted()))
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

    fn fell(&self, account: &Digest) -> Result<bool, Refusal> {
        Ok(self.at.fallen(account))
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
    pub fn claim(
        self,
        audience: &Audience,
        prior: Option<&dyn Prior>,
        claim: &Claim,
        held: Option<&Claim>,
    ) -> Result<Option<Self>, Refusal> {
        let Some(account) = claim.account() else {
            return Ok(None);
        };
        let prior = prior.filter(|_| audience.heir());
        let unsaid = audience.kind(account).is_none();
        let true_ = match claim {
            Claim::Wrap(_, recipient) => {
                audience.stands(account)? && audience.latest_recipient(account) == Some(recipient)
            }
            Claim::Mark(_) => {
                audience.admits(account) && !audience.stood(account)?
                    || unsaid && prior.map_or(Ok(false), |prior| prior.fell(account))?
            }
            Claim::Left(_) | Claim::Node(_) => {
                unsaid && prior.is_some_and(|prior| prior.named(account) && prior.signed(account))
            }
        };
        Ok(match held {
            _ if !true_ || !self.live(audience) => None,
            None => Some(Self {
                claims: self.claims.saturating_add(1),
                ..self
            }),
            Some(held) => (held == claim).then_some(self),
        })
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
