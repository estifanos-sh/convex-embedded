//! docs/spec/runtime/kernel.yaml, Owned

use std::sync::Arc;

use storage::StorageError;
use value::Entropy;

use crate::Syncer;
use crate::broken::Budgets;
use crate::outbox::Outbox;

/// docs/spec/runtime/kernel.yaml, Owned, Reopened
pub(crate) struct Host {
    /// docs/spec/storage/durability.md, Asked
    pub(crate) syncer: Arc<dyn Syncer>,
    pub(crate) entropy: Entropy,
    pub(crate) opened: Opened,
    /// docs/spec/runtime/kernel.yaml, Released; docs/spec/storage/end.md, Reopen
    pub(crate) out: Outbox,
    /// docs/spec/runtime/kernel.yaml, Broken
    pub(crate) budgets: Budgets,
}

/// docs/spec/runtime/kernel.yaml, Reopened
pub(crate) struct Opened {
    pub(crate) path: String,
    pub(crate) selector_key: String,
    pub(crate) default_identity_key: String,
    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/cipher.md, Key
    pub(crate) key: [u8; 32],
}

impl Drop for Opened {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.key);
    }
}

/// docs/spec/runtime/kernel.yaml, Owned
pub(crate) fn seeded(seed: [u8; 32]) -> Result<Entropy, StorageError> {
    if seed == [0; 32] {
        return Err(unseeded());
    }
    Ok(Entropy::new(seed))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unseeded() -> StorageError {
    StorageError::Invariant("the host's entropy seed is all zero".to_owned())
}
