use value::Refusal;

/// What sealing refuses: a length past the Convex bound it is held to (`EMBEDDED_INADMISSIBLE`
/// `limitExceeded`), bytes that are not their frozen layout, a value, wrap or signature that does
/// not authenticate, an entry or sender its log does not admit, and an answer that does not extend
/// a kept tip (docs/spec/sync/keys.yaml, Split). Each but the first is `EMBEDDED_SEALED` once a
/// call reaches it (docs/spec/fields/sealed.yaml, Envelope).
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

    /// A layout the generated decoder refuses.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn layout(_: Refusal) -> Self {
        Self::Malformed("a layout")
    }
}
