//! The core: the store, its replication client and the handlers that run an application's
//! functions.
//!
//! The core is owned by the one thread its host gives it and advanced only by that host's calls.
//! A call of the table answers at once ([`Core::call`]); everything else crosses as
//! one exchange a turn ([`Core::exchange`]): the host's queued inputs in, the effects the core
//! released out, and whether more is owed, which the host continues on an event of its own, or else
//! the one instant its single timer wakes the core at: the earliest of Convex's three clocks, whose
//! arithmetic is all the core's.
//!
//! Architecture: `docs/content/architecture/crates/kernel.md`.

// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

mod acks;
mod calls;
mod client;
mod dispatch;
mod edits;
mod fan;
mod few;
mod files;
mod handlers;
mod hold;
mod hosted;
mod identity;
mod journal;
mod outbox;
mod peers;
mod reads;
mod replication;
mod report;
mod rooms;
mod schedule;
mod scope;
mod sealer;
#[cfg(unix)]
mod served;
mod session;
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
use value::Entropy;

pub use value::Time;

#[cfg(unix)]
pub use crate::handlers::{Placed, mapped, place};

use crate::calls::{Calls, Tenure};
use crate::client::Client;
#[cfg(feature = "counters")]
pub use crate::fan::Bench as Fan;
use crate::files::Urls;
use crate::handlers::Handlers;
use crate::hosted::Hosted;
use crate::identity::{Identity, Stage};
use crate::journal::Journal;
pub use crate::outbox::Outbox;
use crate::peers::Peers;
use crate::reads::Tally;
use crate::replication::Replication;
#[cfg(feature = "counters")]
pub use crate::rooms::Bench as Rooms;
#[cfg(feature = "counters")]
pub use crate::rooms::REPORTS;
pub use crate::rooms::Reach;
use crate::schedule::Schedule;
use crate::scope::Scope;
#[cfg(feature = "counters")]
pub use crate::sealer::Bench as Sealing;
#[cfg(feature = "counters")]
pub use crate::sealer::Resent;
pub use crate::sealer::Share;
pub use crate::setup::{Setup, Unit};
use crate::slot::Slot;
#[cfg(feature = "counters")]
pub use crate::watches::Queued;
use crate::watches::Watches;

/// docs/spec/sync/pages.yaml, Projected
#[cfg(feature = "counters")]
pub static MERGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

mod carry;
mod input;
mod install;
mod instance;
mod life;
mod member;
mod pages;
mod probe;
mod step;
mod watch;

/// Whether the core owes more work: the host continues a `Busy` core on an event it posts itself.
/// `Idle` owes none until an input arrives, or until `wake`, the monotonic instant of the earliest
/// of the core's clocks (`remote::Cause`), which the host's one timer wakes it at, replacing any
/// it armed before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Busy,
    Idle { wake: Option<Wake> },
}

const IDLE: Step = Step::Idle { wake: None };

/// The name of the secret slot the store at `path` keeps its key in (docs/spec/storage/cipher.md,
/// Key): a digest of its kind and the store's file name, so no device's slot shares it and a store
/// moved to another directory keeps its key.
#[must_use]
pub fn store_slot(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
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

/// How many edits turn the answer `previous` into `next`, as a publish computes them from the
/// shape it kept of `previous`, for the gate that counts what computing them costs; `None` when
/// `next` replaces it whole.
#[cfg(feature = "counters")]
#[must_use]
pub fn edits(previous: &[u8], next: &[u8]) -> Option<usize> {
    let mut shape = edits::Shape::of(previous)?;
    edits::between(previous, &mut shape, next).map(|(edits, _, _)| edits.len())
}

/// The edits from `previous` to `next` and the bytes of `next` computing them walked, past the
/// compares of the bytes around what changed: what the publish diff scans.
#[cfg(feature = "counters")]
#[must_use]
pub fn diff_scanned(previous: &[u8], next: &[u8]) -> Option<(usize, usize)> {
    edits::walked(previous, next)
}

/// What the device's meter predicts a record's replay and a page's run spend, for the scale
/// gates.
///
/// # Errors
/// What the meter refused.
#[cfg(feature = "counters")]
pub fn meter_predicted() -> Result<Predicted, String> {
    handlers::meter_predicted().map_err(|error| error.to_string())
}

/// What the device's meter predicts the replay of a record spends that writes one collaborative
/// field of each of `rows` rows it did not insert, each `size` bytes long, held as chunks when
/// `held`, as `[index ranges, documents read, bytes read, documents written]`, for the scale gates.
///
/// # Errors
/// The meter's refusal, in Convex's words, where the prediction crosses a limit.
#[cfg(feature = "counters")]
pub fn meter_fielded(rows: usize, size: usize, held: bool) -> Result<[u64; 4], String> {
    handlers::meter_fielded(rows, size, held).map_err(|error| error.to_string())
}

/// The index ranges the device's meter holds, read and predicted, for a record whose run makes
/// `calls` nested calls of one application mutation, each patching the held text of a row of its
/// own `size` bytes long, each call's module's reused context adding `context` index ranges, for
/// the scale gates.
///
/// # Errors
/// The meter's refusal, in Convex's words, where the prediction crosses a limit.
#[cfg(feature = "counters")]
pub fn meter_nested(calls: usize, size: usize, context: usize) -> Result<u64, String> {
    handlers::meter_nested(calls, size, context).map_err(|error| error.to_string())
}

/// What the device's meter predicts the replay of a record spends that inserts `rows` rows of a
/// table no collaborative value names, each `size` bytes long, under one minted prefix, as
/// `[index ranges, documents read, bytes read, documents written]`, for the scale gates.
///
/// # Errors
/// The meter's refusal, in Convex's words, where the prediction crosses a limit.
#[cfg(feature = "counters")]
pub fn meter_inserted(rows: usize, size: usize) -> Result<[u64; 4], String> {
    handlers::meter_inserted(rows, size).map_err(|error| error.to_string())
}

/// What the device's meter predicts the binding of a record reads whose arguments name `ids` ids
/// minted under one prefix, the `at`th with counter `at * step`, its lookup's load among it, as
/// `[index ranges, documents read, bytes read]`, for the scale gates.
///
/// # Errors
/// The meter's refusal, in Convex's words, where the prediction crosses a limit.
#[cfg(feature = "counters")]
pub fn meter_bound(ids: usize, step: u64) -> Result<[u64; 3], String> {
    handlers::meter_bound(ids, step).map_err(|error| error.to_string())
}

/// What a record's replay is predicted to spend, and what a page's run reserves beside its
/// handler, each as `[index ranges, documents read, bytes read, documents written]`.
#[cfg(feature = "counters")]
#[derive(Debug, Clone, Copy)]
pub struct Predicted {
    pub replay: [u64; 4],
    pub page: [u64; 3],
}

pub struct Core {
    owner: PhantomData<Cell<()>>,
    entropy: Entropy,
    store: Arc<EmbeddedStore>,
    client: ClientState,
    /// The answers to POSTs an ended client left in flight, taken while no client runs, waiting
    /// for the store's gate as a client's store work does.
    posted: VecDeque<CoreInput<'static>>,
    outbox: Outbox,
    calls: Calls,
    hosted: Hosted,
    schedule: Schedule,
    urls: Urls,
    /// The sealed files lent to the host to read opened, by their transfer.
    openings: HashMap<u32, sealer::Plain>,
    identity: Identity,
    watches: Watches,
    /// The application's functions, once the host installed its pack.
    handlers: Option<Handlers>,
    /// The workers of the scope this core leads.
    scope: Scope,
    /// The provider that made each replicated mutation the deployment has not settled, by the
    /// mutation, when its call names no worker (docs/spec/sync/hosted.yaml, Logs).
    authors: BTreeMap<String, u32>,
    /// The mutation and provider of each replicated call the engine is running, by call, which
    /// `authors` takes once the run recorded a write.
    authoring: BTreeMap<u32, (String, u32)>,
    /// The store's setup for the schema of the pack being installed, then the deletion of the
    /// generations it replaced.
    setup: Option<Setup>,
    /// The pack a development server serves, while the core places it.
    #[cfg(unix)]
    served: Option<served::Served>,
    replication: Replication,
    acks: acks::Acks,
    /// The effects the host performs for an action, by the id its answer names.
    awaiting: BTreeMap<u32, (u64, u64)>,
    next_wait: u32,
    /// The last of the core's own watches that answer a query call.
    next_first: u32,
    tally: Tally,
    /// The token the session's provider last handed it, which a run's request metadata names.
    session_token: Option<String>,
    /// The answers of the read call in hand, kept empty between calls so each call reuses their
    /// room.
    answers: Vec<binding::ReadAnswer>,
    /// A maintenance failure that came beside effects the turn owed, reported by the first turn
    /// that releases none.
    failure: Option<Failure>,
    asked: Asked,
    phase: Phase,
    /// Where the store lives and the keys it was opened with, which a reopen opens again.
    opened: Opened,
    /// What the host asked that a reopened instance is asked again.
    journal: Journal,
    /// The application's calls such a reopen carries to the reopened instance, in order: those not
    /// yet run when the instance began to end, and those made since.
    carried: Vec<CoreInput<'static>>,
    /// The replicated mutations the deployment answers that such a reopen carries unsent, oldest
    /// first: they keep their place among the device's pushes rather than run again.
    deferred: Vec<(u32, binding::CallRequest)>,
    /// The watches taken while the pack an install names is placed or set up, routed once it is
    /// installed: only its functions tell the deployment's queries from the device's.
    unrouted: Vec<CoreInput<'static>>,
    /// docs/spec/sync/peers.yaml, Members
    peers: Peers,
    /// docs/spec/sync/peers.yaml, Observed
    reports: report::Reports,
    /// The device's key for the partition the store stands in (docs/spec/sync/keys.yaml, Slot).
    slot: Slot,
    /// The sealing stream, one draw of `entropy` at open (docs/spec/sync/keys.yaml, Entropy).
    sealing: seal::Entropy,
    #[cfg(feature = "counters")]
    corrupting: Option<u32>,
    /// Last: fields drop in order, so this one's drop follows every other's.
    pages: pages::Pages,
}

struct Opened {
    path: String,
    selector_key: String,
    default_identity_key: String,
    /// The store's key, which a reopen opens it under again (docs/spec/storage/cipher.md, Key).
    key: [u8; 32],
}

impl Drop for Opened {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.key);
    }
}

/// The host's calls on the store itself, held until the unit that answers them.
#[derive(Default)]
struct Asked {
    flushes: Vec<u32>,
    stored: VecDeque<Stored>,
    closes: Vec<u32>,
}

/// A call that writes the store, answered in the order the host gave it.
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

/// Where the store stands in its life: open, waiting for the client and the run in flight to end
/// before it closes (`Halted`), closing one bounded unit at a time, or closed.
/// docs/spec/storage/lifecycle.yaml, Core
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    Halted(Stop),
    Fenced(Stop),
    Closed(Stop),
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
    store: &'a EmbeddedStore,
    client: &'a mut ClientState,
    calls: &'a mut Calls,
    outbox: &'a mut Outbox,
    watches: &'a mut Watches,
    tally: &'a Tally,
) -> Stage<'a> {
    Stage {
        store,
        operations: operations(client),
        calls,
        outbox,
        watches,
        tally,
    }
}

impl Core {
    /// Opens the store at `path` on the calling thread, the one that will own the core, under
    /// `key`, the store's key, which its host read from its secret slot before the open
    /// (docs/spec/storage/cipher.md, Key).
    pub fn open(
        path: &str,
        selector_key: &str,
        default_identity_key: &str,
        entropy: [u8; 32],
        key: [u8; 32],
        now: Time,
    ) -> Result<Self, StorageError> {
        Self::opened(
            path,
            selector_key,
            default_identity_key,
            entropy,
            key,
            now,
            false,
        )
    }

    #[expect(
        clippy::arc_with_non_send_sync,
        reason = "the store's held fields (`storage::held`) share their runs by `Rc`: the core's \
                  one thread opens the store and alone reaches it"
    )]
    fn opened(
        path: &str,
        selector_key: &str,
        default_identity_key: &str,
        entropy: [u8; 32],
        key: [u8; 32],
        now: Time,
        emptied: bool,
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
        let mut standing = Err(StorageError::Ended);
        store.job(&mut |store| standing = store.identity().read())?;
        let (standing_key, identity) = standing?;
        Ok(Self {
            owner: PhantomData,
            watches: Watches::new(Arc::clone(&store)),
            handlers: None,
            scope: Scope::default(),
            authors: BTreeMap::new(),
            authoring: BTreeMap::new(),
            #[cfg(feature = "counters")]
            corrupting: None,
            pages: pages::Pages::default(),
            setup: None,
            #[cfg(unix)]
            served: None,
            awaiting: BTreeMap::new(),
            next_wait: 0,
            next_first: 0,
            store,
            entropy,
            client: ClientState::default(),
            replication: Replication::default(),
            acks: acks::Acks::default(),
            posted: VecDeque::new(),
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
            failure: None,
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
            deferred: Vec::new(),
            unrouted: Vec::new(),
            peers: Peers::default(),
            reports: report::Reports::default(),
            slot: Slot::new(path),
            sealing,
        })
    }

    /// The device's Ed25519 seed for the deployment and partition the store stands in, once its
    /// host's secret slot answered it (docs/spec/sync/keys.yaml, Slot): what the endpoint is
    /// opened under.
    #[must_use]
    pub fn seed(&self) -> Option<&seal::Seed> {
        self.slot.seed(&self.store)
    }

    pub(crate) fn is_open(&self) -> bool {
        self.phase == Phase::Open
    }

    /// What a call the store no longer takes is refused with: closed by its host, or ended.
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
            Phase::Halted(stop) | Phase::Fenced(stop) => stop.ended(),
            Phase::Open | Phase::Closed(_) => false,
        }
    }

    pub(crate) const fn reopening(&self) -> bool {
        matches!(
            self.phase,
            Phase::Halted(Stop::Reopen { .. }) | Phase::Fenced(Stop::Reopen { .. })
        )
    }
}

/// The wake at the wall instant `at`, read against `now`'s monotonic one.
fn scheduled(now: Time, at: f64) -> Wake {
    Wake {
        at: now.mono_ms() + (at - now.wall_ms()).max(0.0),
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

/// The token provider a call or watch is made as, if it names one.
pub(crate) const fn provider_of(stand: &binding::Stand) -> Option<u32> {
    match stand {
        binding::Stand::Provider { provider } => Some(*provider),
        binding::Stand::Any | binding::Stand::Partition { .. } => None,
    }
}
