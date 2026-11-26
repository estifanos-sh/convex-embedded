use value::{Digest, Refusal};

use crate::key::KEY_ID;

/// What sealing refuses: a length past the Convex bound it is held to (`EMBEDDED_INADMISSIBLE`
/// `limitExceeded`), bytes that are not their frozen layout, a value, wrap or signature that does
/// not authenticate, an entry or sender its log does not admit, and an answer that does not extend
/// a kept tip (docs/spec/sync/keys.yaml, Split), an entry whose anchor names more of an account
/// log than the verifier holds, which waits for that log (docs/spec/sync/keys.yaml, Anchored), and
/// a `Key` whose recipients are not yet read whole, which waits for them
/// (docs/spec/sync/keys.yaml, Staged). Each but the first and the two waits is `EMBEDDED_SEALED`
/// once a call reaches it (docs/spec/fields/sealed.yaml, Envelope).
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

    /// A layout the generated decoder refuses.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn layout(_: Refusal) -> Self {
        Self::Malformed("a layout")
    }
}
