//! docs/spec/runtime/kernel.yaml, Owned, Turn, Woken

// docs/spec/runtime/kernel.yaml, Owned
#![deny(clippy::unwrap_used, clippy::expect_used)]

mod acks;
mod broken;
mod calls;
mod client;
mod dispatch;
mod edits;
mod fan;
mod few;
mod files;
mod handlers;
mod hosted;
mod identity;
mod journal;
mod outbox;
mod peers;
mod quoted;
mod reads;
mod receipts;
mod replication;
mod report;
mod rooms;
mod schedule;
mod scope;
mod sealer;
#[cfg(unix)]
mod served;
mod setup;
mod slot;
mod spans;
mod watches;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::{cell::Cell, marker::PhantomData};

use binding::{CoreAnswer, CoreInput, Failure};
use remote::{Cause, Operations, Wake};
use std::collections::BTreeMap;
use storage::{EmbeddedStore, StorageError};
use value::{Entropy, Mono};

pub use value::Time;

#[cfg(unix)]
pub use crate::handlers::{Placed, mapped, place};

use crate::calls::{Calls, Tenure};
use crate::client::Client;
use crate::files::Urls;
use crate::handlers::Handlers;
#[cfg(feature = "counters")]
pub use crate::hosted::Abandoned;
use crate::hosted::Hosted;
#[cfg(feature = "counters")]
pub use crate::hosted::Kept;
use crate::identity::{Identity, Stage};
use crate::journal::Journal;
pub use crate::outbox::Outbox;
use crate::peers::Peers;
use crate::reads::Tally;
use crate::replication::Replication;
#[cfg(feature = "counters")]
pub use crate::replication::UNOPENED;
#[cfg(feature = "counters")]
pub use crate::rooms::Bench as Rooms;
#[cfg(feature = "counters")]
pub use crate::rooms::REPORTS;
pub use crate::rooms::Reach;
#[cfg(feature = "counters")]
pub use crate::rooms::{LANDED, VISITED};
#[cfg(feature = "counters")]
pub use crate::schedule::OWED;
use crate::schedule::Schedule;
#[cfg(feature = "counters")]
pub use crate::scope::Rejoined;
use crate::scope::Scope;
#[cfg(feature = "counters")]
pub use crate::sealer::Bench as Sealing;
#[cfg(feature = "counters")]
pub use crate::sealer::Carriers;
#[cfg(feature = "counters")]
pub use crate::sealer::Placer;
#[cfg(feature = "counters")]
pub use crate::sealer::Resent;
pub use crate::sealer::Share;
#[cfg(feature = "counters")]
pub use crate::sealer::Withholder;
pub use crate::setup::{Setup, Unit};
use crate::slot::Slot;
#[cfg(feature = "counters")]
pub use crate::watches::Queued;
#[cfg(feature = "counters")]
pub use crate::watches::{Fields, Pinned, Pointed, Refiled, Sparse, Unpinned, Windowed};
/// docs/spec/runtime/dispatch.yaml, Readers
#[cfg(feature = "counters")]
pub static SHAPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/runtime/dispatch.yaml, Readers
#[cfg(feature = "counters")]
pub static FIELDED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/runtime/dispatch.yaml, Readers
#[cfg(feature = "counters")]
pub static HELD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/runtime/dispatch.yaml, Served
#[cfg(feature = "counters")]
pub static DECODED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/fields/sealed.yaml, Served
#[cfg(feature = "counters")]
pub struct Openings {
    pub tried: std::sync::atomic::AtomicU64,
    pub asked: std::sync::atomic::AtomicU64,
}
/// docs/spec/fields/sealed.yaml, Served
#[cfg(feature = "counters")]
pub static OPENINGS: Openings = Openings {
    tried: std::sync::atomic::AtomicU64::new(0),
    asked: std::sync::atomic::AtomicU64::new(0),
};
use crate::watches::Watches;

mod carry;
mod input;
mod install;
mod instance;
mod life;
mod member;
mod pages;
mod probe;
mod stamped;
mod step;
mod watch;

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

/// docs/spec/runtime/kernel.yaml, Diffed, Gauged
#[cfg(feature = "counters")]
#[must_use]
pub fn edits(previous: &[u8], next: &[u8]) -> Option<usize> {
    let mut shape = edits::Shape::of(previous)?;
    edits::between(previous, &mut shape, next).map(|(edits, _, _)| edits.len())
}

/// docs/spec/runtime/kernel.yaml, Diffed, Gauged
#[cfg(feature = "counters")]
#[must_use]
pub fn diff_scanned(previous: &[u8], next: &[u8]) -> Option<(usize, usize)> {
    edits::walked(previous, next)
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/limits/transactions.yaml, Predicted
#[cfg(feature = "counters")]
pub fn meter_predicted() -> Result<Predicted, String> {
    handlers::meter_predicted().map_err(|error| error.to_string())
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/limits/transactions.yaml, Predicted
#[cfg(feature = "counters")]
pub fn meter_nested(calls: usize, size: usize, context: usize) -> Result<u64, String> {
    handlers::meter_nested(calls, size, context).map_err(|error| error.to_string())
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/dispatch.yaml, Foreseen
#[cfg(feature = "counters")]
pub fn meter_rewound(seated: bool) -> Result<[usize; 2], String> {
    handlers::meter_rewound(seated).map_err(|error| error.to_string())
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/fields/lineage.yaml, Filed
#[cfg(feature = "counters")]
pub fn meter_thrown() -> Result<[u64; 2], String> {
    handlers::meter_thrown().map_err(|error| error.to_string())
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/limits/transactions.yaml, Predicted
#[cfg(feature = "counters")]
#[derive(Debug, Clone, Copy)]
pub struct Predicted {
    pub replay: [u64; 4],
    pub page: [u64; 3],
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

pub struct Core {
    owner: PhantomData<Cell<()>>,
    /// docs/spec/storage/durability.md, Asked
    syncer: Arc<dyn Syncer>,
    entropy: Entropy,
    store: Arc<EmbeddedStore>,
    client: ClientState,
    outbox: Outbox,
    calls: Calls,
    hosted: Hosted,
    schedule: Schedule,
    urls: Urls,
    /// docs/spec/runtime/kernel.yaml, Lent
    openings: HashMap<u32, sealer::Plain>,
    identity: Identity,
    watches: Watches,
    /// docs/spec/runtime/kernel.yaml, Opened
    handlers: Option<Handlers>,
    /// docs/spec/runtime/kernel.yaml, Stored
    reconcile: carry::Reconcile,
    /// docs/spec/runtime/kernel.yaml, Fenced
    scope: Scope,
    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/hosted.yaml, Logs
    authors: BTreeMap<String, u32>,
    /// docs/spec/runtime/kernel.yaml, Supervised
    authoring: BTreeMap<calls::CallId, (String, u32)>,
    /// docs/spec/runtime/kernel.yaml, Installed
    install: install::Install,
    replication: Replication,
    acks: acks::Acks,
    /// docs/spec/runtime/kernel.yaml, Awaited
    awaiting: BTreeMap<u32, (u64, u64)>,
    next_wait: u32,
    /// docs/spec/runtime/kernel.yaml, Found
    next_first: u32,
    tally: Tally,
    /// docs/spec/runtime/kernel.yaml, Admitted
    session_token: Option<String>,
    /// docs/spec/runtime/kernel.yaml, Transferred; docs/spec/runtime/calls.yaml, Reads
    answers: Vec<binding::ReadAnswer>,
    /// docs/spec/runtime/kernel.yaml, Broken
    broken: broken::Broken,
    /// docs/spec/runtime/kernel.yaml, Broken
    budgets: step::Budgets,
    /// docs/spec/runtime/kernel.yaml, Recorded
    landings: VecDeque<dispatch::Tail>,
    /// docs/spec/storage/end.md, Sync
    unread: Option<Unread>,
    /// docs/spec/storage/end.md, Watches
    recovered: Vec<Recovered>,
    /// docs/spec/sync/reset.md, Carried
    reopen: Reopen,
    /// docs/spec/runtime/kernel.yaml, Fenced
    receipts: receipts::Receipts,
    asked: Asked,
    phase: Phase,
    /// docs/spec/runtime/kernel.yaml, Reopened
    opened: Opened,
    /// docs/spec/runtime/kernel.yaml, Journaled
    journal: Journal,
    /// docs/spec/runtime/kernel.yaml, Loaded, Reopened
    carried: Vec<CoreInput<'static>>,
    /// docs/spec/runtime/kernel.yaml, Loaded, Reopened; docs/spec/storage/outbox.md, Parked
    reloaded: Vec<calls::Bound>,
    /// docs/spec/runtime/kernel.yaml, Loaded, Reopened
    deferred: Vec<calls::Bound>,
    /// docs/spec/runtime/kernel.yaml, Dispatched
    unrouted: Vec<watch::Routed>,
    /// docs/spec/sync/peers.yaml, Members
    peers: Peers,
    /// docs/spec/sync/peers.yaml, Observed
    reports: report::Reports,
    /// docs/spec/sync/keys.yaml, Slot
    slot: Slot,
    /// docs/spec/sync/keys.yaml, Entropy
    sealing: seal::Entropy,
    #[cfg(feature = "counters")]
    corrupting: Option<u32>,
    #[cfg(feature = "counters")]
    reending: Option<Reend>,
    /// docs/spec/storage/outbox.md, Crossed
    #[cfg(feature = "counters")]
    empties: u64,
    /// docs/spec/mutations/online.yaml, Crossed
    #[cfg(feature = "counters")]
    replaced: Vec<(calls::CallId, Option<String>)>,
    /// docs/spec/storage/outbox.md, Reconcile
    #[cfg(feature = "counters")]
    replays: Vec<String>,
    #[cfg(feature = "counters")]
    panics: bool,
    #[cfg(feature = "counters")]
    unstood: u64,
    /// docs/spec/storage/outbox.md, Parked
    #[cfg(feature = "counters")]
    handed: Vec<(String, String)>,
    /// docs/spec/runtime/kernel.yaml, Trimmed
    pages: pages::Pages,
}

struct Opened {
    path: String,
    selector_key: String,
    default_identity_key: String,
    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/cipher.md, Key
    key: [u8; 32],
}

impl Drop for Opened {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.key);
    }
}

/// docs/spec/storage/end.md, Sync
struct Unread {
    held: Vec<Unsettled>,
    unsure: storage::Unsure,
}

/// docs/spec/storage/end.md, Watches
#[cfg(feature = "counters")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reend {
    /// docs/spec/storage/end.md, Corrupt
    Corrupt,
    /// docs/spec/storage/end.md, Failed
    Failed,
    /// docs/spec/storage/end.md, Stopped
    Unopened,
}

/// docs/spec/storage/end.md, Watches
struct Recovered {
    call: calls::CallId,
    value: Vec<u8>,
    pushed: Option<String>,
}

/// docs/spec/storage/end.md, Sync
enum Unsettled {
    Flush(u32),
    Run(calls::CallId, Vec<u8>, Option<String>),
}

/// docs/spec/runtime/kernel.yaml, Stored
#[derive(Default)]
struct Asked {
    /// docs/spec/storage/close.md, Shared
    flushes: Vec<u32>,
    stored: VecDeque<Stored>,
    closes: Vec<u32>,
}

/// docs/spec/runtime/kernel.yaml, Stored
enum Stored {
    Fence {
        call: u32,
        floor: Option<String>,
        leader: String,
    },
    Reset {
        call: u32,
    },
}

/// docs/spec/sync/auth/switch.yaml, `PartitionedLane`; docs/spec/sync/reset.md, Carried
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reopen {
    Held,
    Judged,
}

/// docs/spec/storage/lifecycle.yaml, Core
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    Halted(Stop),
    Fenced(Stop),
    Closed(Stop),
}

#[derive(Clone, Copy)]
enum Phased {
    Ended { emptied: bool },
    Close,
    Drained,
    Stepped,
}

impl Phase {
    /// docs/spec/storage/lifecycle.yaml, Core
    const fn next(self, moved: Phased) -> Self {
        match (self, moved) {
            (Self::Open, Phased::Ended { emptied }) => Self::Halted(Stop::Reopen { emptied }),
            (Self::Open, Phased::Close) => Self::Halted(Stop::Close { ended: false }),
            (Self::Halted(stop), Phased::Close) => Self::Halted(stop.closed()),
            (Self::Fenced(stop), Phased::Close) => Self::Fenced(stop.closed()),
            (Self::Halted(stop), Phased::Drained) => Self::Fenced(stop),
            (Self::Fenced(stop), Phased::Stepped) => Self::Closed(stop),
            (phase, _) => phase,
        }
    }
}

/// docs/spec/storage/end.md, Reopen
/// docs/spec/storage/lifecycle.yaml, Stop
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Close { ended: bool },
    Reopen { emptied: bool },
}

impl Stop {
    const fn closed(self) -> Self {
        match self {
            Self::Close { ended } => Self::Close { ended },
            Self::Reopen { .. } => Self::Close { ended: true },
        }
    }

    const fn ended(self) -> bool {
        match self {
            Self::Close { ended } => ended,
            Self::Reopen { .. } => true,
        }
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "the core already held its client inline; boxing adds an allocation on every client replacement"
)]
enum ClientState {
    Idle(Operations),
    Active(Client),
}

impl Default for ClientState {
    fn default() -> Self {
        Self::Idle(Operations::default())
    }
}

impl ClientState {
    const fn active(&self) -> Option<&Client> {
        match self {
            Self::Idle(_) => None,
            Self::Active(client) => Some(client),
        }
    }
}

fn operations(client: &mut ClientState) -> &mut Operations {
    match client {
        ClientState::Idle(operations) => operations,
        ClientState::Active(client) => client.operations_mut(),
    }
}

fn stage<'a>(
    (store, broken): (&'a EmbeddedStore, &'a mut broken::Broken),
    client: &'a mut ClientState,
    calls: &'a mut Calls,
    outbox: &'a mut Outbox,
    watches: &'a mut Watches,
    tally: &'a Tally,
) -> Stage<'a> {
    Stage {
        store,
        broken,
        operations: operations(client),
        calls,
        outbox,
        watches,
        tally,
    }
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
        Self::opened(
            path,
            selector_key,
            default_identity_key,
            entropy,
            key,
            (now, false),
            syncer,
        )
    }

    #[expect(
        clippy::arc_with_non_send_sync,
        reason = "the store's held fields (`storage::held`) share their runs by `Rc`: the core's \
                  one thread opens the store and alone reaches it"
    )]
    #[expect(clippy::too_many_lines, reason = "the core's record, one field a line")]
    fn opened(
        path: &str,
        selector_key: &str,
        default_identity_key: &str,
        entropy: [u8; 32],
        key: [u8; 32],
        (now, emptied): (Time, bool),
        syncer: Arc<dyn Syncer>,
    ) -> Result<Self, StorageError> {
        if entropy == [0; 32] {
            return Err(unseeded());
        }
        let mut entropy = Entropy::new(entropy);
        let open = if emptied {
            EmbeddedStore::open_emptied
        } else {
            EmbeddedStore::open
        };
        let store = Arc::new(open(
            path,
            selector_key,
            default_identity_key,
            entropy.read(),
            key,
            now,
        )?);
        let sealing = seal::Entropy::new(entropy.read());
        // docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/lifecycle.yaml, Owed
        let mut broken = broken::Broken::default();
        let mut owed = storage::Owed::Fresh(());
        let (standing_key, identity) = loop {
            match broken::run(&store, owed.input(), &mut (), |(), (), step| {
                step.identity().read()
            }) {
                broken::Attempt::Landed(standing) => break standing,
                broken::Attempt::Failed(error) | broken::Attempt::Joined(error) => {
                    owed = owed.unread(error)?;
                    if let storage::Owed::Again { first, .. } = &owed {
                        broken.noted(&first.clone().into());
                    }
                }
                broken::Attempt::Refused(reason) => return Err(reason.error()),
            }
        };
        Ok(Self {
            owner: PhantomData,
            syncer,
            watches: Watches::new(Arc::clone(&store)),
            handlers: None,
            scope: Scope::default(),
            authors: BTreeMap::new(),
            authoring: BTreeMap::new(),
            #[cfg(feature = "counters")]
            corrupting: None,
            #[cfg(feature = "counters")]
            reending: None,
            #[cfg(feature = "counters")]
            empties: 0,
            #[cfg(feature = "counters")]
            replaced: Vec::new(),
            #[cfg(feature = "counters")]
            replays: Vec::new(),
            #[cfg(feature = "counters")]
            panics: false,
            #[cfg(feature = "counters")]
            unstood: 0,
            #[cfg(feature = "counters")]
            handed: Vec::new(),
            pages: pages::Pages::default(),
            install: install::Install::default(),
            awaiting: BTreeMap::new(),
            next_wait: 0,
            next_first: 0,
            store,
            entropy,
            client: ClientState::default(),
            replication: Replication::default(),
            acks: acks::Acks::default(),
            outbox: Outbox::default(),
            calls: Calls::new(Tenure {
                key: standing_key,
                identity,
            }),
            hosted: Hosted::default(),
            identity: Identity::new(default_identity_key.to_owned()),
            schedule: Schedule::default(),
            urls: Urls::default(),
            openings: HashMap::new(),
            tally: Tally::default(),
            session_token: None,
            answers: Vec::new(),
            reconcile: carry::Reconcile::default(),
            broken,
            budgets: step::Budgets::default(),
            landings: VecDeque::new(),
            unread: None,
            receipts: receipts::Receipts::default(),
            asked: Asked::default(),
            phase: Phase::Open,
            opened: Opened {
                path: path.to_owned(),
                selector_key: selector_key.to_owned(),
                default_identity_key: default_identity_key.to_owned(),
                key,
            },
            journal: Journal::default(),
            carried: Vec::new(),
            reloaded: Vec::new(),
            deferred: Vec::new(),
            unrouted: Vec::new(),
            recovered: Vec::new(),
            reopen: Reopen::Judged,
            peers: Peers::default(),
            reports: report::Reports::default(),
            slot: Slot::new(selector_key),
            sealing,
        })
    }

    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Slot
    #[must_use]
    pub fn seed(&self) -> Option<&seal::Seed> {
        self.slot.seed(&self.store)
    }

    pub(crate) fn is_open(&self) -> bool {
        self.phase == Phase::Open
    }

    /// docs/spec/storage/lifecycle.yaml, Core
    const fn moves(&mut self, moved: Phased) {
        self.phase = self.phase.next(moved);
    }

    /// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/end.md, Failed
    pub(crate) fn own<P>(
        &mut self,
        asked: broken::Asked,
        slot: fn(&mut step::Budgets) -> &mut storage::Owed<()>,
        read: impl FnOnce(&storage::Step<'_>) -> Result<P, StorageError>,
    ) -> Result<Result<P, broken::Refusal>, Option<StorageError>> {
        let store = Arc::clone(&self.store);
        self.broken
            .own(&store, asked, slot(&mut self.budgets), read)
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Stopped
    pub(crate) fn refuse(&mut self, call: calls::CallId) {
        let refused = failed(&self.refused().into());
        self.settle(call, refused);
    }

    /// docs/spec/runtime/kernel.yaml, Released
    pub(crate) fn settle(&mut self, call: calls::CallId, answer: CoreAnswer) {
        self.outbox
            .settle((&self.store, &mut self.broken), call, answer);
    }

    /// docs/spec/runtime/kernel.yaml, Journaled; docs/spec/storage/outbox.md, Reconcile
    pub(crate) fn answer(&mut self, asker: journal::Asker, answer: CoreAnswer) {
        match asker {
            journal::Asker::Host(call) => self.settle(calls::CallId::Made(call), answer),
            journal::Asker::Replayed => {
                self.outbox.reopened(quoted::Recorded::of(&answer, false));
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Stopped
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn refused(&self) -> StorageError {
        match self.phase {
            Phase::Halted(Stop::Close { .. })
            | Phase::Fenced(Stop::Close { .. })
            | Phase::Closed(Stop::Close { .. }) => StorageError::Closed,
            Phase::Open
            | Phase::Halted(Stop::Reopen { .. })
            | Phase::Fenced(Stop::Reopen { .. })
            | Phase::Closed(Stop::Reopen { .. }) => StorageError::Ended,
        }
    }

    pub(crate) const fn ending(&self) -> bool {
        match self.phase {
            Phase::Halted(stop) | Phase::Fenced(stop) | Phase::Closed(stop) => stop.ended(),
            Phase::Open => false,
        }
    }

    pub(crate) const fn reopening(&self) -> bool {
        matches!(
            self.phase,
            Phase::Halted(Stop::Reopen { .. }) | Phase::Fenced(Stop::Reopen { .. })
        )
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

#[cold]
#[optimize(size)]
#[inline(never)]
fn unseeded() -> StorageError {
    StorageError::Invariant("the host's entropy seed is all zero".to_owned())
}

/// docs/spec/runtime/kernel.yaml, Gated
pub(crate) const fn provider_of(stand: &binding::Stand) -> Option<u32> {
    match stand {
        binding::Stand::Provider { provider } => Some(*provider),
        binding::Stand::Any | binding::Stand::Partition { .. } => None,
    }
}
