//! docs/spec/runtime/kernel.yaml, Owned, Turn, Woken

// docs/spec/runtime/kernel.yaml, Owned
#![deny(clippy::unwrap_used, clippy::expect_used)]

mod acks;
mod asks;
mod barriers;
mod broken;
mod calls;
mod client;
mod drive;
mod edits;
mod fan;
mod few;
mod files;
mod firsts;
mod handlers;
mod host;
mod hosted;
mod identity;
mod input;
mod install;
mod jobs;
mod journal;
mod land;
mod life;
mod member;
mod open;
mod order;
mod outbox;
mod pages;
mod peers;
mod probe;
mod quoted;
mod reads;
mod reconcile;
mod reopen;
mod replication;
mod report;
mod rooms;
mod runs;
mod schedule;
mod sealed;
mod sealer;
mod serve;
#[cfg(unix)]
mod served;
mod setup;
mod slot;
mod spans;
mod stamped;
mod step;
mod stop;
mod tabs;
mod turn;
mod watch;
mod watches;

use std::sync::Arc;
use std::{cell::Cell, marker::PhantomData};

use binding::{CoreAnswer, Failure};
use remote::{Cause, Wake};
use storage::StorageError;
use value::Mono;

pub use value::Time;

#[cfg(unix)]
pub use crate::handlers::{Placed, mapped, place};

use crate::broken::Budgets;
#[cfg(feature = "counters")]
pub use crate::calls::Blocker;
use crate::host::{Host, Opened};
#[cfg(feature = "counters")]
pub use crate::hosted::Kept;
use crate::life::Life;
use crate::open::Open;
pub use crate::outbox::Outbox;
pub use crate::rooms::Reach;
#[cfg(feature = "counters")]
pub use crate::sealer::Carriers;
pub use crate::sealer::Share;
#[cfg(feature = "counters")]
pub use crate::sealer::Withholder;
pub use crate::setup::{Setup, Unit};
#[cfg(feature = "counters")]
pub use crate::tabs::Rejoined;
pub use crate::turn::Effects;

/// docs/spec/runtime/kernel.yaml, Owes, Woken
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Busy,
    Idle { wake: Option<Wake> },
}

const IDLE: Step = Step::Idle { wake: None };

/// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/storage/cipher.md, Key
#[must_use]
pub fn store_slot(name: &str) -> String {
    let mut slot = value::Hasher::new(value::Domain::SEAL_SLOT);
    slot.bytes(b"store").bytes(name.as_bytes());
    value::Hex::encode(&slot.finish())
}

/// docs/spec/sync/driver.yaml, Early
#[must_use]
pub fn dial(deployment: &str, header: Option<String>) -> Option<(String, String)> {
    let mut config = remote::RemoteConfig::new(remote::DeploymentUrl::parse(deployment).ok()?);
    if let Some(header) = header {
        config.convex_client_header = remote::ConvexClientHeader::new(header).ok()?;
    }
    Some((
        config.deployment_url.sync_url(),
        config.convex_client_header.as_ref().to_owned(),
    ))
}

/// docs/spec/storage/durability.md, Asked
pub trait Syncer {
    /// docs/spec/storage/durability.md, Asked
    fn sync(&self, fence: storage::Fence);
}

/// docs/spec/runtime/addon.yaml, Synced
pub struct Inline;

impl Syncer for Inline {
    fn sync(&self, fence: storage::Fence) {
        fence.sync();
    }
}

/// docs/spec/runtime/kernel.yaml, Owned; docs/spec/storage/lifecycle.yaml, Core
pub struct Core {
    owner: PhantomData<Cell<()>>,
    host: Host,
    open: Box<Open>,
    life: Life,
    /// docs/spec/runtime/kernel.yaml, Trimmed
    pages: pages::Pages,
}

impl Core {
    /// docs/spec/runtime/kernel.yaml, Owned; docs/spec/storage/cipher.md, Key
    pub fn open(
        path: &str,
        selector_key: &str,
        default_identity_key: &str,
        entropy: [u8; 32],
        key: [u8; 32],
        now: Time,
        syncer: Arc<dyn Syncer>,
    ) -> Result<Self, StorageError> {
        let mut entropy = host::seeded(entropy)?;
        let opened = Opened {
            path: path.to_owned(),
            selector_key: selector_key.to_owned(),
            default_identity_key: default_identity_key.to_owned(),
            key,
        };
        let mut budgets = Budgets::default();
        let open = Open::open(&opened, &mut entropy, (now, false), &mut budgets.broken)?;
        Ok(Self {
            owner: PhantomData,
            host: Host {
                syncer,
                entropy,
                opened,
                out: Outbox::default(),
                budgets,
            },
            open: Box::new(open),
            life: Life::Open,
            pages: pages::Pages::default(),
        })
    }

    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Slot
    #[must_use]
    pub fn seed(&self) -> Option<&seal::Seed> {
        self.open.slot.seed(&self.open.store)
    }
}

/// docs/spec/runtime/kernel.yaml, Woken
fn scheduled(at: Mono) -> Wake {
    Wake {
        at: at.ms(),
        cause: Cause::Scheduled,
    }
}

fn signed(version: u64) -> i64 {
    i64::try_from(version).unwrap_or(i64::MAX)
}

fn done(answer: Result<(), Failure>) -> CoreAnswer {
    match answer {
        Ok(()) => CoreAnswer::Done,
        Err(failure) => failed(&failure),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(failure: &Failure) -> CoreAnswer {
    CoreAnswer::Failed {
        failure: failure.clone(),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn indeterminate() -> StorageError {
    StorageError::CommitIndeterminate(Box::new(StorageError::Ended))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn installing() -> Failure {
    Failure::coded("EMBEDDED_INVARIANT", "a pack is already being installed")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn partial() -> StorageError {
    StorageError::InvalidArgument(
        "a peer's key is not 32 bytes, or an address is partial".to_owned(),
    )
}

/// docs/spec/runtime/kernel.yaml, Gated
pub(crate) const fn provider_of(stand: &binding::Stand) -> Option<u32> {
    match stand {
        binding::Stand::Provider { provider } => Some(*provider),
        binding::Stand::Any | binding::Stand::Partition { .. } => None,
    }
}
