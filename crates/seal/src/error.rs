use value::{Digest, Refusal};

use crate::key::KEY_ID;

/// docs/spec/sync/seal.yaml, Refused; docs/spec/sync/keys.yaml, Split, Anchored, Staged; docs/spec/fields/sealed.yaml, Envelope
#[derive(Debug, thiserror::Error)]
pub enum SealError {
    #[error("{0} is past its bound")]
    Limit(&'static str),
    #[error("{0} is not its sealed layout")]
    Malformed(&'static str),
    #[error("{0} does not authenticate")]
    Forged(&'static str),
    #[error("{0} is not admitted by its keyring's log")]
    Unadmitted(&'static str),
    #[error("a keyring's answer does not extend the tip this device holds")]
    Split,
    #[error("an entry's anchor is past the account log this device holds")]
    Behind(Digest),
    #[error("a key's recipients are not yet read whole")]
    Unread([u8; KEY_ID]),
    /// docs/spec/fields/sealed.yaml, Suited
    #[error("suite {0} is not one this version reads")]
    Unsuited(u32),
}

impl SealError {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub const fn limit(what: &'static str) -> Self {
        Self::Limit(what)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub const fn malformed(what: &'static str) -> Self {
        Self::Malformed(what)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub const fn forged(what: &'static str) -> Self {
        Self::Forged(what)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub const fn unadmitted(what: &'static str) -> Self {
        Self::Unadmitted(what)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub const fn split() -> Self {
        Self::Split
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub const fn behind(account: Digest) -> Self {
        Self::Behind(account)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub const fn unread(key: [u8; KEY_ID]) -> Self {
        Self::Unread(key)
    }

    /// docs/spec/fields/sealed.yaml, Suited
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub const fn unsuited(suite: u32) -> Self {
        Self::Unsuited(suite)
    }

    /// docs/spec/sync/seal.yaml, Refused
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn layout(_: Refusal) -> Self {
        Self::Malformed("a layout")
    }
}
