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

pub mod acks;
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
mod reads;
mod replication;
pub mod rerun;
mod schedule;
mod scope;
mod sealer;
#[cfg(unix)]
mod served;
mod session;
mod setup;
mod slot;
mod watches;

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::{cell::Cell, marker::PhantomData};

use binding::{CoreAnswer, CoreCall, CoreInput, Failure, Message, Mode, Reader, Reply};
use remote::{Cause, Operations, Wake};
use std::collections::BTreeMap;
use storage::{EmbeddedStore, StorageError};
use value::Entropy;

pub use value::Time;

#[cfg(unix)]
pub use crate::handlers::{Placed, mapped, place};

use crate::calls::{Calls, Standing};
use crate::client::{Arrived, Client};
use crate::fan::{FIRST, Joined, Left};
use crate::files::Urls;
use crate::handlers::{Handlers, Root};
use crate::hosted::Hosted;
use crate::identity::{Identity, Stage};
use crate::journal::{Journal, Refused};
use crate::outbox::On;
pub use crate::outbox::Outbox;
use crate::peers::Peers;
use crate::reads::{Reads, Tally};
use crate::replication::Replication;
use crate::schedule::Schedule;
use crate::scope::{Attaching, Claim, Scope};
#[cfg(feature = "bench")]
pub use crate::sealer::Bench as Sealing;
pub use crate::setup::{Setup, Unit};
use crate::slot::Slot;
#[cfg(feature = "bench")]
pub use crate::watches::Queued;
use crate::watches::Watches;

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

/// How many edits turn the answer `previous` into `next`, as a publish computes them, for the
/// gate that counts what computing them costs; `None` when `next` replaces it whole.
#[cfg(feature = "bench")]
#[must_use]
pub fn edits(previous: &[u8], next: &[u8]) -> Option<usize> {
    edits::between(previous, next).map(|(edits, _)| edits.len())
}

/// The meter's frames and lookups driven alone: each check's name, what it measured and what it
/// should, for the `meter` probe.
///
/// # Errors
/// What the meter refused.
#[cfg(feature = "bench")]
pub fn meter_probe() -> Result<Vec<(&'static str, u64, u64)>, String> {
    handlers::meter_probe().map_err(|error| error.to_string())
}

#[cfg(feature = "bench")]
#[derive(Debug, Clone, Copy)]
pub enum Part {
    Answers,
    Fan,
    Retained,
    Edits,
    Reads,
    Readers,
    Described,
    Scope,
    Hosts,
    Watched,
    Handlers,
    Remote(remote::driver::Part),
    Client,
    Rest,
}

#[cfg(feature = "bench")]
pub const PARTS: [(&str, Part); 17] = [
    ("answers", Part::Answers),
    ("fan", Part::Fan),
    ("retained", Part::Retained),
    ("edits", Part::Edits),
    ("reads", Part::Reads),
    ("readers", Part::Readers),
    ("described", Part::Described),
    ("scope", Part::Scope),
    ("hosts", Part::Hosts),
    ("watched", Part::Watched),
    ("handlers", Part::Handlers),
    ("remote rows", Part::Remote(remote::driver::Part::Rows)),
    ("remote feeds", Part::Remote(remote::driver::Part::Feeds)),
    ("remote sync", Part::Remote(remote::driver::Part::Client)),
    ("remote scope", Part::Remote(remote::driver::Part::Scope)),
    ("client", Part::Client),
    ("kernel rest", Part::Rest),
];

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
    openings: HashMap<u32, sealer::Opening>,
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
    /// The scheduled job the core runs, and its kind.
    running_job: Option<(String, storage::ScheduledFunctionKind)>,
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
    /// The store instance ended under the core, which closes it and reopens the same path.
    reopening: bool,
    /// The reopen empties the path first, leaving its outbox: the deployment's state was reset
    /// under the store (docs/spec/sync/reset.md, Epoch).
    emptying: bool,
    /// The application's calls such a reopen carries to the reopened instance, in order: those not
    /// yet run when the instance began to end, and those made since.
    carried: Vec<CoreInput<'static>>,
    /// The replicated mutations the deployment answers that such a reopen carries unsent, oldest
    /// first: they keep their place among the device's pushes rather than run again.
    deferred: Vec<(u32, binding::CallRequest)>,
    /// The host asked the store to close: what it refuses from then on is `EMBEDDED_CLOSED`, where
    /// a store that ended under it refuses `EMBEDDED_STORE_ENDED`.
    closed: bool,
    /// The watches taken while the pack an install names is placed or set up, routed once it is
    /// installed: only its functions tell the deployment's queries from the device's.
    unrouted: Vec<CoreInput<'static>>,
    /// docs/spec/sync/peers.yaml, Members
    peers: Peers,
    /// The device's key for the partition the store stands in (docs/spec/sync/keys.yaml, Slot).
    slot: Slot,
    /// The sealing stream, one draw of `entropy` at open (docs/spec/sync/keys.yaml, Entropy).
    sealing: seal::Entropy,
    #[cfg(feature = "bench")]
    corrupting: Option<u32>,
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
/// before it closes (`Stopping`), closing one bounded unit at a time, or closed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    Stopping,
    Closing,
    Closed,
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
            #[cfg(feature = "bench")]
            corrupting: None,
            setup: None,
            #[cfg(unix)]
            served: None,
            awaiting: BTreeMap::new(),
            running_job: None,
            next_wait: 0,
            next_first: 0,
            store,
            entropy,
            client: ClientState::default(),
            replication: Replication::default(),
            acks: acks::Acks::default(),
            posted: VecDeque::new(),
            outbox: Outbox::default(),
            calls: Calls::new(Standing {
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
            reopening: false,
            emptying: false,
            carried: Vec::new(),
            deferred: Vec::new(),
            closed: false,
            unrouted: Vec::new(),
            peers: Peers::default(),
            slot: Slot::default(),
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
        if self.closed {
            StorageError::Closed
        } else {
            StorageError::Ended
        }
    }

    /// The reply the store gives one call of the table, answered now. A transfer's call is the
    /// core's own: it reads and writes only through the operation it names while that operation
    /// is outstanding.
    #[must_use]
    pub fn call(&mut self, now: Time, request: &[u8]) -> Message {
        if matches!(self.phase, Phase::Closing | Phase::Closed) {
            return Reply::failed(&Failure::from(self.refused())).into();
        }
        self.store.clock().write(now);
        match binding::route(request) {
            Some(Mode::Core) => {}
            Some(Mode::Read) => return self.read(request),
            _ => return binding::run(&self.store, request),
        }
        match CoreCall::decode(request) {
            Ok(CoreCall::TransferChunk { op, index }) => {
                let mut reply = Vec::new();
                match self.post(op, index, &mut reply, &mut Reply::head) {
                    Ok(true) => reply.into(),
                    Ok(false) => Reply::none().into(),
                    Err(error) => Reply::failed(&error.into()).into(),
                }
            }
            Ok(CoreCall::BookRead { key }) => self.book(key),
            Ok(CoreCall::TransferAppend { op, piece }) => {
                Reply::done(self.append(now, op, piece).map_err(Failure::from)).into()
            }
            Err(refusal) => Reply::refused(refusal).into(),
        }
    }

    /// Where the book last found the peer `key`, for a dial by key: none for a key it never
    /// found, or one that is not 32 bytes (docs/spec/sync/peers.yaml, Dialed).
    fn book(&self, key: &[u8]) -> Message {
        let found = match <&[u8; 32]>::try_from(key) {
            Ok(key) => self.store.book().read(key),
            Err(_) => Ok(Vec::new()),
        };
        match found {
            Ok(addresses) => {
                let packed = storage::Addresses::encode(&addresses);
                let mut reply = Reply::ok(packed.len() + 10);
                reply.bytes(&packed);
                reply.finish().into()
            }
            Err(error) => Reply::failed(&error.into()).into(),
        }
    }

    /// The host's slot answered a read or a write (docs/spec/sync/keys.yaml, Slot).
    fn slotted(&mut self, input: CoreInput<'_>) {
        match input {
            CoreInput::Slotted {
                op,
                secret,
                failure,
            } => self
                .slot
                .slotted(op, secret, failure, &mut self.sealing, &mut self.outbox),
            CoreInput::Filled { op, failure } => self.slot.filled(op, failure, &mut self.outbox),
            CoreInput::Emptied { op, failure } => {
                match self
                    .slot
                    .emptied(op, failure, &mut self.sealing, &mut self.outbox)
                {
                    slot::Emptied::Forgot(failure) => self.outbox.sealer.forgot(failure),
                    slot::Emptied::Left(left) => self.outbox.sealer.left(left),
                    slot::Emptied::Nothing => {}
                }
            }
            _ => {}
        }
    }

    /// One input of a turn, before the turn's work: a socket's frame joins `frames`.
    fn input<'a>(&mut self, now: Time, input: CoreInput<'a>, frames: &mut Vec<Arrived<'a>>) {
        match input {
            CoreInput::Frame { socket, text } => self.frame(socket, text, frames),
            input @ (CoreInput::Found { .. } | CoreInput::Browsed | CoreInput::Endpoint { .. }) => {
                self.found(&input);
            }
            input @ (CoreInput::Session { .. }
            | CoreInput::Dialed { .. }
            | CoreInput::Linked { .. }
            | CoreInput::Received { .. }
            | CoreInput::Writable { .. }
            | CoreInput::Unlinked { .. }) => self.peer(input),
            input @ (CoreInput::Slotted { .. }
            | CoreInput::Filled { .. }
            | CoreInput::Emptied { .. }) => {
                self.slotted(input);
            }
            input => self.take(now, input),
        }
    }

    /// A session handle's open or close, or one of the endpoint's link events.
    fn peer(&mut self, input: CoreInput<'_>) {
        if let CoreInput::Session { call, open } = input {
            self.peers.share(call, open);
        } else if let Err(error) = self.peers.link(&self.store, input, &mut self.outbox) {
            self.failure.get_or_insert_with(|| error.into());
        }
    }

    /// A DNS-SD resolve or browse the host reported, written to the book, or the wanted set
    /// (docs/spec/sync/peers.yaml, Book). A resolve of a key not wanted is ignored. A key that is
    /// not 32 bytes, or addresses that end inside one, is not the host's to send: it fails the
    /// store as any input that does not decode.
    fn found(&mut self, input: &CoreInput<'_>) {
        let written = match input {
            CoreInput::Found { key, addresses } => {
                match (
                    <&[u8; 32]>::try_from(key.as_slice()),
                    storage::Addresses::decode(addresses),
                ) {
                    (Ok(key), Some(_)) if !self.peers.wants(key) => Ok(()),
                    (Ok(key), Some(mut addresses)) => {
                        addresses.sort_unstable();
                        addresses.dedup();
                        self.peers.found(key);
                        self.store.book().found(key, &addresses).map(|_| ())
                    }
                    _ => Err(partial()),
                }
            }
            CoreInput::Browsed => self.store.book().browsed(),
            CoreInput::Endpoint { open, relay } => {
                self.peers.endpoint(*open, relay.clone());
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(error) = written {
            self.failure.get_or_insert_with(|| error.into());
        }
    }

    /// The reads a call encodes, answered in order as one store job.
    fn read(&mut self, request: &[u8]) -> Message {
        let reads = Reads {
            handlers: self.handlers.as_ref(),
            store: &self.store,
            tally: &self.tally,
            calls: &self.calls,
        };
        let answers = &mut self.answers;
        let mut reply = Message::default();
        match self
            .store
            .job(&mut |_| reply = binding::answer_reads(&reads, answers, request))
        {
            Ok(()) => reply,
            Err(error) => Reply::failed(&error.into()).into(),
        }
    }

    /// Reads chunk `index` of what the unanswered POST `op` sends into the host's reusable
    /// buffer, after `storage::CHUNK_ROOM` bytes of nonce space. A chunk past the end, or of a
    /// POST no longer outstanding, answers `false`.
    pub fn transfer(
        &mut self,
        now: Time,
        op: u32,
        index: u32,
        out: &mut Vec<u8>,
    ) -> Result<bool, StorageError> {
        self.store.clock().write(now);
        self.post(op, index, out, &mut |out, _| {
            out.clear();
            out.resize(storage::CHUNK_ROOM, 0);
        })
    }

    /// Appends `piece` to the stage the unanswered read `op` fills; a read no longer
    /// outstanding has no stage, and its bytes are refused as an ended stage's are.
    pub fn append(&mut self, now: Time, op: u32, piece: &[u8]) -> Result<(), StorageError> {
        self.store.clock().write(now);
        #[cfg(unix)]
        if self.pack_piece(op, piece) {
            return Ok(());
        }
        let stage = self.operations().stage(op).ok_or(StorageError::Ended)?;
        let mut appended = Ok(());
        self.store
            .job(&mut |store| appended = store.stage().append(stage, piece))?;
        appended
    }

    fn post(
        &mut self,
        op: u32,
        index: u32,
        out: &mut Vec<u8>,
        head: &mut dyn FnMut(&mut Vec<u8>, usize),
    ) -> Result<bool, StorageError> {
        let Some(content) = self.operations().content(op) else {
            return Ok(false);
        };
        let mut read = Ok(false);
        if let Some(opening) = self.openings.get_mut(&op) {
            // docs/spec/fields/sealed.yaml, Served
            let Some(length) = opening.length(index) else {
                return Ok(false);
            };
            self.store.job(&mut |store| {
                head(out, length);
                read = opening.read(store, index, out);
            })?;
            return read;
        }
        self.store
            .job(&mut |store| read = store.file().read_chunk(content, index, out, head))?;
        read
    }

    fn operations(&self) -> &Operations {
        match &self.client {
            ClientState::Idle(operations) => operations,
            ClientState::Active(client) => client.operations(),
        }
    }

    fn operations_mut(&mut self) -> &mut Operations {
        match &mut self.client {
            ClientState::Idle(operations) => operations,
            ClientState::Active(client) => client.operations_mut(),
        }
    }

    /// Takes the host's `inputs` (each a `CoreInput`, encoded in turn) in order, does at most one
    /// bounded unit of maintenance, and answers the reply holding the step and then the effects
    /// the outbox released. Inputs that refuse to decode take none of them.
    pub fn exchange(&mut self, now: Time, inputs: &[u8]) -> Vec<u8> {
        self.slot.sealed = false;
        let mut reader = Reader::new(inputs);
        let mut decoded = Vec::new();
        while !reader.rest().is_empty() {
            match CoreInput::decode(&mut reader) {
                Ok(input) => decoded.push(input),
                Err(refusal) => return Reply::refused(refusal),
            }
        }
        self.run(now, decoded)
    }

    /// `exchange` for inputs the host already holds decoded.
    #[expect(
        clippy::too_many_lines,
        reason = "one turn in its order: each step reads what the one before it wrote"
    )]
    pub fn run(&mut self, now: Time, decoded: Vec<CoreInput<'_>>) -> Vec<u8> {
        self.slot.sealed = false;
        self.store.clock().write(now);
        let mut frames = Vec::new();
        for input in decoded {
            self.input(now, input, &mut frames);
        }
        let placed = self.peers.placed(&mut self.outbox);
        self.watches.placed(&placed, &mut self.outbox);
        if let Err(error) = self.admit() {
            self.failure.get_or_insert_with(|| error.into());
        }
        self.stand_keys();
        self.hold();
        self.serve_calls(now);
        self.run_watches(now);
        self.wake_actions(now);
        self.stand_keys();
        if let Err(error) = self.outbox.sealer.keep() {
            self.failure.get_or_insert_with(|| error.into());
        }
        let step = if self.store.gate().held() || self.phase == Phase::Closed {
            self.keep(frames);
            IDLE
        } else {
            self.supervise(now);
            self.send_hosted(now);
            match &mut self.client {
                ClientState::Idle(operations) => {
                    if let Err(error) = self.peers.lane(&self.store, false, &mut self.outbox) {
                        self.failure.get_or_insert_with(|| error.into());
                    }
                    self.peers.dropped(&mut self.outbox);
                    if let Err(error) = Self::settle(&self.store, now, operations, &mut self.posted)
                    {
                        self.failure.get_or_insert_with(|| error.into());
                    }
                    self.keep(frames);
                }
                ClientState::Active(client) => {
                    let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, None);
                    self.watches.write(&lens, client);
                    client.list(now, self.peers.listing());
                    if let Err(error) = self.peers.offer(&self.store, &mut self.outbox) {
                        self.failure.get_or_insert_with(|| error.into());
                    }
                    client.share(now, self.peers.below(), self.peers.asked());
                    client.resolve(now, self.peers.resolving(&mut self.outbox));
                    client.placed(now, self.peers.pending(&mut self.outbox));
                    let (reads, appends) = self.outbox.sealer.wanted();
                    client.keyrings(now, reads, appends);
                    client.run(now, &mut self.outbox, &mut self.watches, frames);
                    self.peers.moved(client.listed());
                    if let Err(error) =
                        self.peers
                            .lane(&self.store, client.connected(), &mut self.outbox)
                    {
                        self.failure.get_or_insert_with(|| error.into());
                    }
                    let placed = self.peers.placed(&mut self.outbox);
                    self.watches.placed(&placed, &mut self.outbox);
                    // docs/spec/sync/keys.yaml, Held: what the driver answered, taken in the turn it
                    // landed; what that lets this device sign leaves in the turn this one owes.
                    let answers = client.keyring_answers();
                    match self.outbox.sealer.turn(&mut self.sealing, answers) {
                        Ok(true) => {
                            self.outbox.unsealed();
                            self.calls.landed();
                            // docs/spec/fields/sealed.yaml, Served: a sealed file's URL waited on
                            // a key, which no commit lands, so the answer runs the watches again.
                            if self.outbox.sealer.file_waited() {
                                let rereads = self.watches.reread(None, &mut self.outbox);
                                self.tally.reread(rereads);
                            }
                        }
                        Ok(false) => {}
                        Err(error) => {
                            self.failure.get_or_insert_with(|| error.into());
                        }
                    }
                    let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, Some(&*client));
                    self.watches.took(&lens, &mut self.outbox);
                    self.watches.report(&mut self.outbox);
                    if let Err(error) = self.peers.carry(
                        now,
                        &self.store,
                        client,
                        &mut self.outbox,
                        &mut self.watches,
                    ) {
                        self.failure.get_or_insert_with(|| error.into());
                    }
                    let report = client.report();
                    self.reported(report);
                }
            }
            if let Err(error) = self.admit() {
                self.failure.get_or_insert_with(|| error.into());
            }
            self.settled_turn();
            self.serve();
            if self.phase == Phase::Open {
                self.expire_jobs(now);
                self.run_job(now);
                self.run_watches(now);
            }
            // The store closes only once every POST the client left has kept its receipt: the
            // answer is the event that ends the wait (docs/spec/files/upload.yaml, Answer).
            if self.phase == Phase::Stopping
                && self.calls.quiet()
                && (self.hosted.quiet() || self.carrying())
                && !self.handlers.as_ref().is_some_and(Handlers::running)
                && matches!(&self.client, ClientState::Idle(operations) if !operations.posting())
            {
                self.phase = Phase::Closing;
                if self.closed {
                    self.outbox.end_replays(&failed(&indeterminate().into()));
                }
            }
            self.step(now)
        };
        // The turn that notices the end owes the next, which stops the instance.
        let step = if self.notice() { Step::Busy } else { step };
        self.reply(step)
    }

    /// The sealed keys of the partition the store stands in, loaded once the device key's slot
    /// answered, and the deliveries held back for them delivered (docs/spec/fields/sealed.yaml,
    /// Pending).
    fn stand_keys(&mut self) {
        let seed = self.slot.seed(&self.store);
        let loaded = self.outbox.sealer.stand(&self.store, seed);
        let keying = self.slot.answering(&self.store);
        let online = matches!(self.client, ClientState::Active(_));
        // A slot that answered, a load that failed or a session that ended is the event that
        // refuses what waited on a key instead of loading it.
        let ended =
            (self.outbox.sealer.keying && !keying) || (self.outbox.sealer.online && !online);
        self.outbox.sealer.reached(online, keying);
        if loaded || ended {
            self.outbox.unsealed();
            self.calls.landed();
        }
    }

    /// What the recovery slot is asked this turn, asked, and what it holds handed to the keys; a
    /// move of what `_embedded/keys` reads runs its watches and its waiting calls again, and owes
    /// the next turn (docs/spec/sync/keys.yaml, Recovery, Unlocked).
    fn recovery(&mut self) -> bool {
        match self.outbox.sealer.recovery_wanted() {
            Some(wanted @ (sealer::Wanted::Mint(root) | sealer::Wanted::Show(root))) => {
                let mint = matches!(wanted, sealer::Wanted::Mint(_));
                let code = self.slot.recover(
                    &root,
                    mint,
                    &self.store,
                    &mut self.sealing,
                    &mut self.outbox,
                );
                self.outbox.sealer.slotted(&root, code);
            }
            Some(sealer::Wanted::Renew(root)) => self.slot.renew(&root, &mut self.outbox),
            Some(sealer::Wanted::Forget(root)) => self.slot.forget(&root, &mut self.outbox),
            Some(sealer::Wanted::Leave) => self.slot.leave(&mut self.outbox),
            None => {}
        }
        if !self.outbox.sealer.restated() {
            return false;
        }
        let change = binding::WatchChange {
            tables: vec![sealer::KEYS.to_owned()],
            rows: Vec::new(),
        };
        self.watches.commit(&change, &mut self.outbox);
        self.calls.landed();
        true
    }

    /// The reply that ends a turn whose step is `step`: the effects the outbox released, the
    /// device key's slot asked or told last, and its owed `fill` after them.
    fn reply(&mut self, mut step: Step) -> Vec<u8> {
        if self.reopening {
            // The instance's end is what every failure it raised says; the reopen answers it.
            self.failure = None;
        }
        self.outbox.flush(&self.store);
        self.release_firsts();
        self.coordinate();
        if self.phase == Phase::Open {
            self.slot.stand(&self.store, &mut self.outbox);
            if self.recovery() {
                step = Step::Busy;
            }
            let turned = self.peers.turn(
                &self.store,
                &self.slot,
                self.replication.runtime(),
                &mut self.outbox,
            );
            // docs/spec/sync/peers.yaml, Closed: the close dropped every foreign cell, which the
            // watches read again in the turn this one owes.
            if std::mem::take(&mut self.peers.closed) {
                let rereads = self.watches.reread(None, &mut self.outbox);
                self.tally.reread(rereads);
                step = Step::Busy;
            }
            match turned {
                // The driver takes a moved listing in the turn this one owes.
                Ok(true) if matches!(self.client, ClientState::Active(_)) => step = Step::Busy,
                Ok(_) if self.outbox.sealer.keyed() => step = Step::Busy,
                Ok(_) => {}
                Err(error) => {
                    self.failure.get_or_insert_with(|| error.into());
                }
            }
        }
        self.outbox.flush(&self.store);
        let effects = self.outbox.release();
        if effects.is_empty()
            && let Some(error) = self.failure.take()
        {
            return Reply::failed(&error);
        }
        let mut out = Reply::ok(10 + effects.len() + self.slot.owed());
        match step {
            Step::Busy => {
                out.bool(true);
                out.bool(false);
            }
            Step::Idle { wake } => {
                out.bool(false);
                out.bool(wake.is_some());
                if let Some(wake) = wake {
                    out.f64(wake.at);
                }
            }
        }
        out.raw(&effects);
        self.slot.release(&mut out);
        out.finish()
    }

    /// Whether the reply of the last exchange holds a seed (a `fill`), which its host wipes once it
    /// read it (docs/spec/sync/keys.yaml, Slot).
    #[must_use]
    pub const fn sealed(&self) -> bool {
        self.slot.sealed
    }

    /// What the core owes after its turn: the watches' runs and scope writes, a unit of the
    /// store's maintenance or close, or the wake of its earliest scheduled job.
    fn step(&mut self, now: Time) -> Step {
        // An ending instance runs no watch: its queue is the reopened instance's to run.
        let unwritten = self.watches.owing() && !self.reopening
            || self.calls.owed()
            || self.hosted.owes(self.calls.changes()) && (self.is_open() || !self.carrying())
            || matches!(&self.client, ClientState::Active(client) if client.owed() || !client.ended()
                && self.watches.unwritten())
            || self.startable(now)
            || self.pulling();
        match self.advance(now) {
            Ok(Step::Idle { .. }) if unwritten => Step::Busy,
            Ok(Step::Idle { .. }) if self.phase == Phase::Open => match self.wake(now) {
                Ok(wake) => Step::Idle { wake },
                Err(error) => {
                    self.failure.get_or_insert_with(|| error.into());
                    IDLE
                }
            },
            // A stop waits for the run in flight, so a sleeping action's wake is all it waits on.
            Ok(Step::Idle { .. }) if self.phase == Phase::Stopping => Step::Idle {
                wake: self
                    .handlers
                    .as_ref()
                    .and_then(Handlers::wake)
                    .map(|at| scheduled(now, at)),
            },
            Ok(step) => step,
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
                Step::Busy
            }
        }
    }

    /// Why a frame the core no longer reads was not taken: every host closes the socket with it.
    pub const UNREAD: &'static str = "the replication driver ended";

    #[must_use]
    pub fn reading(&self) -> bool {
        matches!(&self.client, ClientState::Active(client) if !client.ended())
    }

    /// The sleeping-action entries the core has examined, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn sleeping_visits(&self) -> u64 {
        self.handlers.as_ref().map_or_default(Handlers::visits)
    }

    /// The lookups and scans the store was asked so far, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn store_operations(&self) -> u64 {
        self.store.maintenance().counters().operations
    }

    /// The entries the store's scans stepped onto so far, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn store_steps(&self) -> u64 {
        self.store.maintenance().steps()
    }

    /// How many times the store's folds rendered a field's value, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn field_renders(&self) -> u64 {
        self.store.fields().rendered()
    }

    /// The key buffers the store keeps between operations, and the bytes they hold, which the
    /// scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn store_spared(&self) -> (u64, u64) {
        self.store.maintenance().spared()
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn scope_written(&self) -> (u64, u64) {
        self.watches.written()
    }

    /// The runs a page's next page moving its end owed the page.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn watch_bounded(&self) -> u64 {
        self.watches.owed_bounds()
    }

    /// The pinned ends the watch runs so far were handed to stand their starts and ends before.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn watch_closed(&self) -> u64 {
        self.watches.closed_ends()
    }

    /// Whether the core's store instance is open, neither stopping nor closed, which the release
    /// gates step a reopen by.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn serving(&self) -> bool {
        self.phase == Phase::Open
    }

    /// The watch runs the core took so far, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn watch_runs(&self) -> u64 {
        self.watches.runs()
    }

    /// The rows the watches' hosted views keep asking the store of, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn watch_held(&self) -> u64 {
        self.watches.held()
    }

    /// Each watch run the core took so far, with what queued it.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn watch_causes(&self) -> &[(u32, Queued)] {
        self.watches.causes()
    }

    /// The watch `subscriber` shares, whose runs [`Self::watch_causes`] names.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn watch_of(&self, subscriber: u32) -> Option<u32> {
        self.outbox.fan.watch_of(subscriber)
    }

    /// The copied rows' entries the readers re-filed so far, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn watch_shown_refiled(&self) -> u64 {
        self.watches.shown_refiled()
    }

    /// The providers the core's identity admission and its session holder have examined, which
    /// the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn claimant_visits(&self) -> u64 {
        self.identity.visits()
    }

    /// The calls judged against a gate or the partition so far, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn call_visits(&self) -> u64 {
        self.calls.visits()
    }

    /// The deferred calls the recalls examined, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn recall_visits(&self) -> u64 {
        self.calls.recalls()
    }

    /// The hosted calls `send_hosted` has examined, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn hosted_visits(&self) -> u64 {
        self.hosted.visits()
    }

    /// The in-flight lookups the session's client has made, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn client_looks(&self) -> u64 {
        match &self.client {
            ClientState::Active(client) => client.looks(),
            ClientState::Idle(_) => 0,
        }
    }

    /// The watches the release tick's own-write pass has examined, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn watch_kept_visits(&self) -> u64 {
        self.watches.kept_visits()
    }

    /// The sessions the supervisor has started, which the scale gates count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn sessions(&self) -> u64 {
        self.replication.sessions()
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn store_held(&self) -> u64 {
        self.store.maintenance().held().unwrap_or(0)
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn store_parts(&self) -> [u64; 5] {
        self.store.maintenance().held_parts().unwrap_or_default()
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn stall(&self) -> Option<String> {
        match &self.client {
            ClientState::Active(client) => Some(client.stall()),
            ClientState::Idle(_) => None,
        }
    }

    #[cfg(feature = "bench")]
    pub fn shed(&mut self, part: Part) {
        match part {
            Part::Answers => self.outbox.fan.shed_answers(),
            Part::Fan => self.outbox.fan = fan::Fan::default(),
            Part::Retained
            | Part::Edits
            | Part::Reads
            | Part::Readers
            | Part::Described
            | Part::Scope
            | Part::Hosts
            | Part::Watched => {
                self.watches.shed(part);
            }
            Part::Handlers => self.handlers = None,
            Part::Remote(part) => {
                if let ClientState::Active(client) = &mut self.client {
                    client.shed(part);
                }
            }
            Part::Client => self.client = ClientState::default(),
            Part::Rest => {
                self.outbox = Outbox::default();
                self.hosted = Hosted::default();
                self.replication = Replication::default();
                self.watches = Watches::new(Arc::clone(&self.store));
                self.scope = Scope::default();
                self.journal = Journal::default();
                self.posted = VecDeque::new();
                self.awaiting = BTreeMap::new();
                self.answers = Vec::new();
            }
        }
    }

    /// Fences the store, then lets its lease go at its process's suspension, the core handed
    /// nothing until [`Self::resume`] (docs/spec/storage/owner.yaml, Suspended).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn suspend(&self) -> Result<(), StorageError> {
        self.fence()?;
        self.store.suspend()
    }

    /// Takes the store's lease again, waiting for any holder. When another open took it
    /// meanwhile, the instance ends here and the core reopens the path, carrying what it was asked
    /// (docs/spec/storage/end.md, Reopen).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resume(&mut self) -> Result<(), StorageError> {
        self.store.resume()?;
        self.notice();
        Ok(())
    }

    /// Ends the store instance under the core as a panicking store job does, which the reopen
    /// gates drive the core's reopen with.
    #[cfg(feature = "bench")]
    pub fn crash(&self) {
        drop(self.store.panicked(&"the reopen gate ended the instance"));
    }

    /// Ends the store instance under the core as the engine's finding its bytes corrupt does.
    #[cfg(feature = "bench")]
    pub fn corrupted(&self) {
        self.store.corrupted();
    }

    /// Ends the store instance under the core as a failed durable sync does.
    #[cfg(feature = "bench")]
    pub fn unsynced(&self) {
        self.store.unsynced();
    }

    /// Ends the store instance as `corrupted` does once `commits` more mutations have committed.
    #[cfg(feature = "bench")]
    pub const fn corrupt_after(&mut self, commits: u32) {
        self.corrupting = Some(commits);
    }

    #[cfg(feature = "bench")]
    fn committed(&mut self) {
        if let Some(left) = &mut self.corrupting {
            *left = left.saturating_sub(1);
            if *left == 0 {
                self.corrupting = None;
                self.store.corrupted();
            }
        }
    }

    /// Frees a core whose host asked no `Close`, or never saw it answered: the client ends with
    /// it, its effects never performed, and the store closes here to its end, in the units a
    /// `Close` takes. A core whose `Close` was answered is already closed.
    pub fn close(&mut self, now: Time) -> Result<(), StorageError> {
        self.store.clock().write(now);
        self.client = ClientState::default();
        self.calls.clear();
        if self.phase == Phase::Closed {
            return Ok(());
        }
        self.phase = Phase::Closed;
        self.urls.sweep();
        self.store.close()
    }

    /// The earliest instant the core must be woken at: a scheduled job's run time, a finished job's
    /// expiry, an action's own time,
    /// the replication client's clocks, or the reconnect backoff a wanted start waits for. A wall
    /// instant is read against `now`'s monotonic one, and the host re-arms at every idle turn, so
    /// a wall-clock step is corrected at the next.
    fn wake(&mut self, now: Time) -> Result<Option<Wake>, StorageError> {
        let scheduled = [
            self.schedule.wake(now, &self.store)?,
            self.handlers.as_ref().and_then(Handlers::wake),
        ]
        .into_iter()
        .flatten()
        .min_by(f64::total_cmp)
        .map(|at| scheduled(now, at));
        let replication = match &self.client {
            ClientState::Active(client) => client.wake(),
            ClientState::Idle(_) => self.resumes().map(|at| Wake {
                at,
                cause: Cause::Reconnect,
            }),
        };
        Ok(Wake::min(scheduled, replication))
    }

    /// A client of the store arrived: the core numbers its provider, which its calls and watches
    /// are made as.
    fn arrive(&mut self, call: u32, hosted: bool) {
        let provider = self.number(hosted);
        self.outbox.settle(call, CoreAnswer::Provider { provider });
    }

    fn number(&mut self, hosted: bool) -> u32 {
        let mut stage = stage(
            &self.store,
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        let provider = self.identity.arrive(hosted, &mut stage);
        self.journal.arrived(provider, hosted);
        provider
    }

    /// An input of the scope's workers (docs/spec/runtime/tabs.yaml, Judge): a worker attached to this
    /// term, so its client arrives and each request it carried is judged; a client acknowledged
    /// answers or ended; a worker ended; a term was heard.
    fn coordinated(&mut self, input: CoreInput) {
        match input {
            CoreInput::Attach {
                call,
                worker,
                client,
                hosted,
                carries,
                held,
                reset,
                carried,
            } => {
                if self.phase == Phase::Closed {
                    self.outbox
                        .settle(call, failed(&Failure::from(self.refused())));
                    return;
                }
                if let Some(failure) = scope::foreign(&client, &carried) {
                    return self.outbox.settle(call, failed(&failure));
                }
                let provider = self.number(hosted);
                let judged = self.scope.attach(&Attaching {
                    worker: &worker,
                    client: &client,
                    provider,
                    carries,
                    held,
                    reset,
                    carried: &carried,
                });
                if judged.attend {
                    self.outbox.effect(&binding::CoreEffect::Attend { client });
                }
                self.outbox.settle(
                    call,
                    CoreAnswer::Attached {
                        provider,
                        fates: judged.fates,
                    },
                );
            }
            CoreInput::Ack {
                client,
                mutation_ids,
            } => {
                self.receipts(&mut |store| store.mutation().receipt().ack(&client, &mutation_ids));
            }
            CoreInput::Keep {
                client,
                mutation_ids,
            } => {
                self.receipts(&mut |store| store.mutation().receipt().keep(&client, &mutation_ids));
            }
            CoreInput::Gone { worker } => {
                if let Some(provider) = self.scope.gone(&worker) {
                    self.depart(provider);
                    self.leave(provider);
                }
            }
            CoreInput::Ended { client } => {
                if self.scope.ended(&client) {
                    self.receipts(&mut |store| store.mutation().receipt().clear(&client));
                }
            }
            CoreInput::Heard { fence, leader } => {
                if let Some(failure) = self.scope.heard(&fence, &leader) {
                    self.outbox
                        .effect(&binding::CoreEffect::Deposed { failure });
                }
            }
            _ => {}
        }
    }

    /// Writes the receipts as `work` does; a failure is the turn's.
    fn receipts(&mut self, work: &mut dyn FnMut(&EmbeddedStore) -> Result<(), StorageError>) {
        if let Err(error) = self.stored(work) {
            self.failure.get_or_insert_with(|| error.into());
        }
    }

    fn coordinate(&mut self) {
        for call in self.outbox.ended() {
            self.unbar(&[call]);
            if let Some(client) = self.scope.settled(call) {
                self.receipts(&mut |store| store.mutation().receipt().clear(&client));
            }
        }
        for (call, request) in self.outbox.unjoined() {
            self.called(call, request);
        }
    }

    /// `client` acknowledged the landing `landed`, or left with none: the held fields' floor
    /// follows the least live acknowledgement (build5.md §9.2).
    fn acked(&mut self, client: u32, landed: Option<u64>) {
        let floor = self.acks.floor();
        match landed {
            Some(landed) => {
                self.acks.ack(client, landed);
            }
            None => self.acks.leave(client),
        }
        let moved = self.acks.floor();
        if moved != floor {
            self.receipts(&mut |store| store.fields().floor(moved));
        }
    }

    /// The client of `provider` left: what waited on it is left, and with no client that
    /// replicates left, replication stops.
    fn leave(&mut self, provider: u32) {
        self.journal.retired(provider);
        self.acked(provider, None);
        if self
            .identity
            .retire(provider, &mut self.calls, &mut self.outbox)
        {
            self.idle();
        }
        self.outbox.depart(provider);
    }

    /// The application set the token source of `provider`, the `generation`th when a reopen sets
    /// it again.
    fn set_source(&mut self, provider: u32, source: bool, fresh: bool, generation: Option<u32>) {
        let first = self.identity.made_as(provider) == 0;
        let mut stage = stage(
            &self.store,
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        if let Some(generation) = self
            .identity
            .set(provider, source, fresh, generation, &mut stage)
        {
            self.journal.set(provider, source, fresh, generation);
            // The subscribers made as the store's own identity before this first source are
            // made again as the provider, reading loading until its identity is admitted.
            if first {
                for (subscriber, input) in self.outbox.fan.sourced(provider) {
                    self.watch(CoreInput::Unwatch { watch: subscriber });
                    self.watch(input);
                }
            }
        }
    }

    fn called(&mut self, call: u32, mut request: binding::CallRequest) {
        self.coordinate();
        if let (Some(client), Some(landed)) = (provider_of(&request.stand), request.landed) {
            self.acked(client, Some(u64::try_from(landed).unwrap_or(0)));
        }
        self.outbox.call(call, &request.stand);
        let replay = request.replay.take();
        match self.scope.receipt(call, replay.clone()) {
            Claim::Bare => {}
            Claim::Keeps(kept) => {
                request.replay = Some(kept);
                self.outbox.track(call);
            }
            Claim::Joins(original) => {
                request.replay = replay.map(|replay| binding::Replay {
                    carried: true,
                    ..replay
                });
                return self.outbox.join(original, call, request);
            }
        }
        self.order(CoreInput::Call { call, request });
    }

    fn take(&mut self, now: Time, input: CoreInput) {
        self.journal.note(&input);
        match input {
            CoreInput::Start { call, options } => self.start(call, options),
            CoreInput::Stop { call } => self.stop(call),
            CoreInput::Flush { call }
            | CoreInput::Reset { call }
            | CoreInput::Fence { call, .. }
                if self.phase == Phase::Closed =>
            {
                self.outbox
                    .settle(call, failed(&Failure::from(self.refused())));
            }
            CoreInput::Close { call } if self.phase == Phase::Closed => {
                let answer = self.store.close_step().map(|_| ()).map_err(Failure::from);
                self.outbox.settle(call, done(answer));
            }
            CoreInput::Arrive { call, hosted } => self.arrive(call, hosted),
            input @ (CoreInput::Attach { .. }
            | CoreInput::Ack { .. }
            | CoreInput::Keep { .. }
            | CoreInput::Gone { .. }
            | CoreInput::Ended { .. }
            | CoreInput::Heard { .. }) => self.coordinated(input),
            CoreInput::Auth {
                call,
                provider,
                source,
                fresh,
            } => {
                self.set_source(provider, source, fresh, None);
                self.outbox.settle(call, CoreAnswer::Done);
            }
            CoreInput::Retire { provider } => self.leave(provider),
            input @ CoreInput::Token { .. } => self.token(input),
            CoreInput::Call { call, request } => self.called(call, request),
            input @ CoreInput::Abandon { .. } => self.order(input),
            input @ CoreInput::Install { .. } => self.install_input(now, input),
            #[cfg(unix)]
            CoreInput::Downloaded {
                op,
                status,
                failure,
            } if self.served.as_ref().and_then(served::Served::op) == Some(op) => {
                self.pack_fetched(now, op, status, failure.as_ref());
            }
            input @ CoreInput::Jobs { local } => {
                let reached = self.reaches();
                self.watches.replicates(local);
                if reached != self.reaches() {
                    self.calls.landed();
                    self.hosted.settled();
                }
                self.schedule.take(&input);
            }
            CoreInput::Fetched { op, reply, failure } => self.fetched(now, op, reply, failure),
            input @ (CoreInput::Stage { .. }
            | CoreInput::Write { .. }
            | CoreInput::Open { .. }
            | CoreInput::Release { .. }) => self.files(now, input),
            input @ (CoreInput::Watch { .. } | CoreInput::Unwatch { .. }) => self.watch(input),
            CoreInput::Unheld { watch } => self.outbox.joined(watch),
            CoreInput::Commit { call, change } => {
                self.replication.owe();
                let at = self.watches.commit(&change, &mut self.outbox);
                self.outbox.settle_at(
                    call,
                    CoreAnswer::Committed { at: signed(at) },
                    at,
                    On::Device(None),
                );
            }
            CoreInput::Flush { call } => self.asked.flushes.push(call),
            CoreInput::Fence {
                call,
                floor,
                leader,
            } => {
                self.asked.stored.push_back(Stored::Fence {
                    call,
                    floor,
                    leader,
                });
            }
            CoreInput::Reset { call } => self.asked.stored.push_back(Stored::Reset { call }),
            CoreInput::Close { call } => {
                #[cfg(unix)]
                self.pack_close();
                self.setup_close();
                self.closed = true;
                self.asked.closes.push(call);
                self.receipts(&mut |store| store.mutation().receipt().flush());
                self.hosted.stir();
                if self.phase == Phase::Open {
                    self.phase = Phase::Stopping;
                    self.end_firsts();
                    self.close_client();
                }
            }
            input => self.give(input),
        }
    }

    /// Refuses every query call a watch of the core's own still answers: the store stops. One the
    /// reopen carries is asked again of the reopened instance.
    fn end_firsts(&mut self) {
        if !self.carrying() {
            for watch in self.outbox.end_firsts(&failed(&self.refused().into())) {
                self.watch(CoreInput::Unwatch { watch });
            }
            return;
        }
        for (watch, call) in self.outbox.carry_firsts() {
            match self
                .watches
                .request(watch)
                .or_else(|| self.hosted.request(watch))
            {
                Some(request) => self.carried.push(CoreInput::Call { call, request }),
                None => self.outbox.settle(call, failed(&self.refused().into())),
            }
            self.watch(CoreInput::Unwatch { watch });
        }
    }

    /// A host's subscriber, or one of the core's own watches, opens or closes. A subscriber opens
    /// the watch of its provider and request only when it is the first, and closes it only when
    /// it is the last (`fan.rs`).
    fn watch(&mut self, input: CoreInput) {
        let input = match input {
            CoreInput::Watch {
                watch: subscriber,
                provider,
                mut request,
                hosted,
            } if subscriber & FIRST == 0 => {
                let asked = provider;
                let provider = self.identity.made_as(provider);
                if provider == 0 {
                    if asked != 0 {
                        self.outbox
                            .fan
                            .early(subscriber, asked, request.clone(), hosted);
                    }
                    request.stand = binding::Stand::Any;
                }
                match self
                    .outbox
                    .fan
                    .join((subscriber, asked), provider, &request, hosted)
                {
                    Joined::Opened(watch) => CoreInput::Watch {
                        watch,
                        provider,
                        request,
                        hosted,
                    },
                    Joined::Shared { watch, scoped } => {
                        self.outbox.reach(watch, asked);
                        if scoped.is_some_and(|hosted| self.scoped(watch, hosted, false)) {
                            self.outbox.rescoped(subscriber);
                        } else {
                            self.outbox.joined(subscriber);
                        }
                        return;
                    }
                    Joined::Held => return,
                }
            }
            CoreInput::Unwatch { watch: subscriber } if subscriber & FIRST == 0 => {
                match self.outbox.fan.leave(subscriber) {
                    Left::Closed(watch) => CoreInput::Unwatch { watch },
                    Left::Stays { watch, scoped } => {
                        if let Some(hosted) = scoped {
                            self.scoped(watch, hosted, false);
                        }
                        return;
                    }
                    Left::Unknown => return,
                }
            }
            input => input,
        };
        self.open_watch(input);
    }

    /// A watch's subscribers moved whether it reads the deployment's copy: whether it reads that
    /// copy from now on where it did not. A watch waiting to be routed takes its subscribers'
    /// scope as it opens (`route`).
    fn scoped(&mut self, watch: u32, hosted: bool, left: bool) -> bool {
        self.watches
            .scoped(watch, hosted, left)
            .unwrap_or_else(|| hosted && self.routing() && self.watches.replicating())
    }

    /// docs/spec/runtime/tabs.yaml, Leave
    fn depart(&mut self, provider: u32) {
        for left in self.outbox.fan.depart(provider) {
            match left {
                Left::Closed(watch) if self.routing() => {
                    self.unrouted.push(CoreInput::Unwatch { watch });
                }
                Left::Closed(watch) if self.hosted.unwatch(watch) => {
                    if let ClientState::Active(client) = &mut self.client {
                        client.unsubscribe(watch);
                    }
                }
                Left::Closed(watch) => self.watches.leave(watch, &mut self.outbox),
                Left::Stays {
                    watch,
                    scoped: Some(hosted),
                } => {
                    self.scoped(watch, hosted, true);
                }
                Left::Stays { scoped: None, .. } | Left::Unknown => {}
            }
        }
    }

    /// A watch opens or closes: one of the deployment's query joins the session's query set, any
    /// other the watches the core runs.
    fn open_watch(&mut self, input: CoreInput) {
        if self.routing() {
            return self.unrouted.push(input.owned());
        }
        match input {
            CoreInput::Watch { watch, request, .. }
                if self
                    .handlers
                    .as_ref()
                    .is_some_and(|handlers| handlers.absent(&request.name)) =>
            {
                let at = self.watches.at();
                let refused = failed(&crate::handlers::missing(&request.name));
                self.outbox.answer(watch, Some((at, Some(refused))));
            }
            CoreInput::Watch { watch, request, .. }
                if self
                    .handlers
                    .as_ref()
                    .is_some_and(|handlers| handlers.hosted(&request.name)) =>
            {
                self.hosted_watch(watch, request);
            }
            CoreInput::Unwatch { watch } if self.hosted.unwatch(watch) => {
                if let ClientState::Active(client) = &mut self.client {
                    client.unsubscribe(watch);
                }
            }
            input => self.watches.take(input, &mut self.outbox),
        }
    }

    /// Whether a watch waits for the install underway to be routed.
    fn routing(&self) -> bool {
        let placing = cfg_select! {
            unix => self.served.is_some(),
            _ => false,
        };
        let installing = self.setup.as_ref().is_some_and(|setup| !setup.answered());
        self.handlers.is_none() && (placing || installing)
    }

    /// Routes the watches taken while an install was underway, once it is not.
    pub(crate) fn route(&mut self) {
        if self.unrouted.is_empty() || self.routing() {
            return;
        }
        for mut input in std::mem::take(&mut self.unrouted) {
            if let CoreInput::Watch { watch, hosted, .. } = &mut input {
                *hosted = self.outbox.fan.hosted(*watch).unwrap_or(*hosted);
            }
            self.open_watch(input);
        }
    }

    /// A token the host read: the core's own read of a provider, or the session's.
    fn token(&mut self, input: CoreInput) {
        let CoreInput::Token { op, token, failure } = input else {
            return;
        };
        if failure.is_none() {
            self.session_token = token.clone().filter(|token| !token.is_empty());
        }
        let Some(provider) = operations(&mut self.client).admitted(op) else {
            return self.give(CoreInput::Token { op, token, failure });
        };
        let mut stage = stage(
            &self.store,
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        self.identity.token(
            provider,
            op,
            failure.map_or(Ok(token), |failure| Err(failure.message)),
            &mut stage,
        );
    }

    /// Hands the client an input that answers one of its own effects, or keeps what a client that
    /// ended left behind: a POST's answer is kept for its receipt, the rest is stale.
    fn give(&mut self, input: CoreInput<'_>) {
        if let CoreInput::Network { online } = input {
            self.network(online);
        }
        match input {
            input @ CoreInput::Uploaded { .. } if matches!(self.client, ClientState::Idle(_)) => {
                self.posted.push_back(input.owned());
            }
            CoreInput::Network { online } if matches!(self.client, ClientState::Idle(_)) => {
                operations(&mut self.client).network(online);
            }
            CoreInput::Connected { .. }
            | CoreInput::Closed { .. }
            | CoreInput::Token { .. }
            | CoreInput::Downloaded { .. }
                if matches!(self.client, ClientState::Idle(_)) =>
            {
                if let ClientState::Idle(operations) = &mut self.client {
                    operations.discard();
                }
            }
            input => {
                if let ClientState::Active(client) = &mut self.client {
                    client.give(input);
                }
            }
        }
    }

    /// A frame of the host's socket: a client takes it on its credit in this turn or keeps it, and
    /// none releases the reader at once.
    fn frame<'a>(&mut self, socket: u32, text: Cow<'a, str>, frames: &mut Vec<Arrived<'a>>) {
        match &mut self.client {
            ClientState::Active(client) => frames.push(client.arrive(socket, text)),
            ClientState::Idle(operations) => {
                self.outbox.effect(&binding::CoreEffect::Taken { socket });
                operations.discard();
            }
        }
    }

    /// The frames of a turn the client did not run: it keeps them for its next.
    fn keep(&mut self, frames: Vec<Arrived<'_>>) {
        if let ClientState::Active(client) = &mut self.client {
            client.hold(frames);
        } else {
            for (_, socket, _) in frames {
                self.outbox.effect(&binding::CoreEffect::Taken { socket });
            }
        }
    }

    /// The identities the deployment accepted for the session of `session`.
    fn negotiated(&mut self, session: Option<(u32, u32)>, accepted: &[remote::AcceptedIdentity]) {
        for accepted in accepted {
            let mut stage = stage(
                &self.store,
                &mut self.client,
                &mut self.calls,
                &mut self.outbox,
                &mut self.watches,
                &self.tally,
            );
            if let Err(error) = self.identity.negotiated(session, accepted, &mut stage) {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    fn signed_out(&mut self, session: Option<(u32, u32)>) {
        let mut stage = stage(
            &self.store,
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        self.identity.refused(session, &mut stage);
    }

    /// Takes one of the application's calls.
    fn order(&mut self, input: CoreInput) {
        if let CoreInput::Abandon { call } = &input {
            self.hosted.abandon(*call);
            if let Some(watch) = self.outbox.abandon(*call) {
                self.watch(CoreInput::Unwatch { watch });
            }
        }
        if self.phase != Phase::Open && self.carrying() {
            return match input.owned() {
                CoreInput::Call { call, request } => self.carry_call(call, request),
                input => self.carried.push(input),
            };
        }
        let before = self.calls.moves();
        let refused = (self.phase != Phase::Open).then(|| failed(&self.refused().into()));
        self.calls.take(input, refused.as_ref(), &mut self.outbox);
        self.entered(before);
    }

    /// Whether the instance ends for a reset of the deployment's state under the store, which the
    /// reopened instance replicates on: the calls in flight carry over to it rather than end with
    /// this one (docs/spec/sync/reset.md, Epoch). A host's close ends them as any close does.
    pub(crate) const fn carrying(&self) -> bool {
        self.emptying && !self.closed
    }

    /// A move to another partition spends the upload URLs minted in the one left, and the stages
    /// lent are dropped when a call ends or the store moves.
    fn entered(&mut self, before: u32) {
        let entered = self.calls.moves() != before;
        if entered {
            self.urls.keep(Some(self.calls.partition()));
        }
        if entered {
            self.drop_stages();
            if let Some(handlers) = &mut self.handlers {
                handlers.moved();
            }
            self.carry();
        }
    }

    /// Queues again the calls the outbox carried for the partition the store is in: those a
    /// store that was reset left, or a commit that did not reach the store
    /// (docs/spec/storage/outbox.md, Reconcile).
    fn carry(&mut self) {
        let Some(handlers) = &mut self.handlers else {
            return;
        };
        match handlers.carry(&self.store) {
            Ok((owed, restored)) => {
                if owed {
                    self.replication.owe();
                }
                if restored.damaged > 0 {
                    self.outbox.effect(&binding::CoreEffect::Trace {
                        span: "store.restore".to_owned(),
                        error: restored.report(),
                    });
                }
            }
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
        self.place();
    }

    /// Notices a move of the store and writes the identity a provider that names no one moves it
    /// to, once an install has set the store up: the setup's is the first write a store takes.
    fn admit(&mut self) -> Result<(), StorageError> {
        let installed = self.handlers.is_some();
        let before = self.calls.moves();
        let mut stage = stage(
            &self.store,
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        let admitted = self.identity.sync(false, &mut stage).and_then(|()| {
            if installed {
                self.identity.progress(&mut stage)
            } else {
                Ok(())
            }
        });
        self.entered(before);
        admitted
    }

    /// Answers the store's own calls the unit holds: the leader fences and resets in order, then
    /// every flush behind one sync, since a sync covers each commit before it.
    fn serve(&mut self) {
        let ended = matches!(self.phase, Phase::Closing | Phase::Closed);
        while let Some(ask) = self.asked.stored.pop_front() {
            let (call, answer) = match ask {
                Stored::Fence {
                    call,
                    floor,
                    leader,
                } => (
                    call,
                    if ended {
                        Err(self.refused())
                    } else {
                        self.stored(&mut |store| {
                            let fence = store.fence().write(floor.as_deref())?;
                            Ok((fence, store.mutation().receipt().owners()?))
                        })
                    }
                    .map(|(fence, owners)| {
                        for client in self.scope.begin(fence.clone(), leader.clone(), owners) {
                            self.outbox.effect(&binding::CoreEffect::Attend { client });
                        }
                        CoreAnswer::Fenced { fence }
                    }),
                ),
                Stored::Reset { call } => (
                    call,
                    if ended {
                        Err(self.refused())
                    } else {
                        self.stored(&mut |store| store.identity().clear())
                    }
                    .map(|()| {
                        self.schedule.cleared();
                        let rereads = self.watches.cleared(&mut self.outbox);
                        self.tally.reread(rereads);
                        self.restart();
                        self.carry();
                        CoreAnswer::Done
                    }),
                ),
            };
            self.outbox
                .settle(call, answer.unwrap_or_else(|error| failed(&error.into())));
        }
        if !self.asked.flushes.is_empty() {
            let answer = match self.phase {
                Phase::Closing => Ok(()),
                Phase::Closed => Err(self.refused()),
                Phase::Open | Phase::Stopping => self.fence(),
            }
            .map_err(Failure::from);
            for call in std::mem::take(&mut self.asked.flushes) {
                self.outbox.settle(call, done(answer.clone()));
            }
        }
    }

    /// Makes every write the store took durable: its receipts drained and its log's tail synced
    /// (docs/spec/storage/durability.md, Edges).
    fn fence(&self) -> Result<(), StorageError> {
        self.stored(&mut |store| {
            store.mutation().receipt().flush()?;
            store.wal().fence_write()
        })
    }

    /// Runs `work` as one store job on the owning thread.
    fn stored<T>(
        &self,
        work: &mut dyn FnMut(&EmbeddedStore) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut answer = Err(StorageError::Ended);
        self.store.job(&mut |store| answer = work(store))?;
        answer
    }

    /// One bounded unit: a step of the store's close while it closes, else of its maintenance,
    /// the step its commits owe or the step an idle wake asks for. `Busy` while more is owed, so
    /// the host comes back for the next.
    fn advance(&mut self, now: Time) -> Result<Step, StorageError> {
        match self.phase {
            Phase::Stopping if self.reopening => Ok(IDLE),
            Phase::Open | Phase::Stopping if self.setup.is_some() => self.migrate(now),
            Phase::Open | Phase::Stopping => self.maintain(),
            Phase::Closing => {
                // A reopen that carries the calls closes in one unit, so no call of the host's
                // between units meets the closing instance (docs/spec/sync/reset.md, Epoch).
                let closed = if self.reopening && self.carrying() {
                    self.anchor();
                    self.store.close().map(|()| true)
                } else {
                    self.store.close_step()
                };
                if closed.as_ref().is_ok_and(|closed| !closed) {
                    return Ok(Step::Busy);
                }
                self.phase = Phase::Closed;
                self.urls.sweep();
                if self.reopening && self.asked.closes.is_empty() {
                    self.reopen(now);
                    return Ok(Step::Busy);
                }
                self.refuse_carried();
                if self.reopening {
                    self.outbox.pay_all(&failed(&indeterminate().into()));
                }
                self.outbox.end();
                let answer = closed.map(|_| ()).map_err(Failure::from);
                for call in std::mem::take(&mut self.asked.closes) {
                    self.outbox.settle(call, done(answer.clone()));
                }
                Ok(IDLE)
            }
            Phase::Closed => Ok(IDLE),
        }
    }

    /// Settles the POST answers taken while no client runs, each through the claim its operation
    /// carries (`remote::Operations::uploaded`).
    fn settle(
        store: &EmbeddedStore,
        now: Time,
        operations: &mut Operations,
        posted: &mut VecDeque<CoreInput<'static>>,
    ) -> Result<(), remote::RemoteError> {
        while let Some(input) = posted.pop_front() {
            if let CoreInput::Uploaded { op, reply, failure } = &input {
                let answer = client::uploaded(reply.clone(), failure.clone());
                if let Err(error) = operations.uploaded(store, now, *op, answer) {
                    if error.is_transient() {
                        posted.push_front(input);
                    }
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Takes the host's install, refused while another is owed its answer, so the journal holds
    /// the one the core is setting up.
    fn install_input(&mut self, now: Time, input: CoreInput) {
        if let CoreInput::Install { call, .. } = input
            && self.owed_install().is_some()
        {
            return self.outbox.settle(call, failed(&installing()));
        }
        self.journal.installed(&input);
        if let CoreInput::Install {
            call,
            root,
            files,
            icu,
            key,
            cache,
        } = input
        {
            self.installs(
                now,
                call,
                Root::new(root, icu, key.as_deref(), cache),
                files,
            );
        }
    }

    /// Installs the pack `root` names once the `files` a development server serves are placed
    /// beside it; a browser's worker places every file before it installs.
    #[cfg_attr(
        not(unix),
        expect(
            clippy::needless_pass_by_value,
            reason = "only a unix host places the files it is handed"
        )
    )]
    fn installs(
        &mut self,
        now: Time,
        call: u32,
        root: Result<Root, Failure>,
        files: Vec<binding::PackFile>,
    ) {
        let root = match root {
            Ok(root) => root,
            Err(failure) => return self.install_refused(now, call, &failure),
        };
        self.urls.cache(root.cache.as_deref());
        if files.is_empty() {
            return self.install(now, call, root);
        }
        cfg_select! {
            unix => {
                self.pack(now, call, root, files);
            }
            _ => {
                let worker = Failure::coded(
                    "EMBEDDED_INVARIANT",
                    "a browser's worker places its pack before it installs it",
                );
                self.install_refused(now, call, &worker);
            }
        }
    }

    /// Sets the store up for the schema the pack at `root` holds, which the install `call` is
    /// answered after; a pack that holds none installs at once.
    pub(crate) fn install(&mut self, now: Time, call: u32, root: Root) {
        match handlers::schema(&root) {
            Ok(Some(schema)) => match Setup::new(call, root, schema) {
                Ok(setup) => self.setup = Some(setup),
                Err(error) => self.install_refused(now, call, &error.into()),
            },
            Ok(None) => self.installed(now, call, &root),
            Err(failure) => self.install_refused(now, call, &failure),
        }
    }

    /// The host's install the core still owes its answer: the pack it places, or the setup for
    /// its schema.
    fn owed_install(&self) -> Option<u32> {
        let placing = cfg_select! {
            unix => self.served.as_ref().map(served::Served::call),
            _ => None,
        };
        placing.or_else(|| {
            self.setup
                .as_ref()
                .filter(|setup| !setup.answered())
                .map(|setup| setup.call)
        })
    }

    /// Installs the application's functions from the pack whose manifest is `root`.
    fn installed(&mut self, now: Time, call: u32, root: &Root) {
        let options = self.options().cloned();
        match Handlers::open(root, &mut self.entropy, now, options.as_ref()) {
            Ok(handlers) => {
                self.handlers = Some(handlers);
                self.outbox.sealer =
                    sealer::Sealer::new(handlers::pack_schema(root).ok().flatten().as_ref());
                self.watches.seal(self.outbox.sealer.filed());
                let mut active = Ok(None);
                let read = self
                    .store
                    .job(&mut |store| active = store.migration().active());
                self.journal.serves(call, read.and(active).ok().flatten());
                self.carry();
                self.outbox.settle(call, CoreAnswer::Done);
            }
            Err(failure) => {
                self.carry();
                self.install_refused(now, call, &failure);
            }
        }
    }

    /// Refuses the install `call`. While the store stands on the generation the pack that serves
    /// was answered on, that pack serves on, installed again when an instance's end left nothing
    /// serving; once a cutover moved the store, the refusal stands and no pack serves, for none
    /// may migrate it back (docs/spec/storage/end.md, Reopen).
    fn install_refused(&mut self, now: Time, call: u32, failure: &Failure) {
        self.outbox.settle(call, failed(failure));
        let mut active = Ok(None);
        let read = self
            .store
            .job(&mut |store| active = store.migration().active());
        match self.journal.refused(call, read.and(active)) {
            Refused::Unserved => {}
            Refused::Serves => {
                if self.handlers.is_none()
                    && let Some(input) = self.journal.again()
                {
                    self.install_input(now, input);
                }
            }
            Refused::Moved => self.handlers = None,
        }
    }

    /// One unit of the setup, behind any maintenance the store's commits owe, so the migration's
    /// writes are folded as they land rather than held until it ends.
    fn migrate(&mut self, now: Time) -> Result<Step, StorageError> {
        let mut due = 0;
        self.store
            .job(&mut |store| due = store.maintenance().due())?;
        if due > 0 {
            return self.maintain();
        }
        let Some(setup) = &mut self.setup else {
            return Ok(IDLE);
        };
        let mut unit = Err(StorageError::Ended);
        let ran = self.store.job(&mut |store| unit = setup.step(store));
        match ran.and(unit) {
            Ok(Unit::Ran { phase, records }) => {
                self.outbox.effect(&binding::CoreEffect::Migrated {
                    phase: phase.to_owned(),
                    records: u32::try_from(records).unwrap_or(u32::MAX),
                });
            }
            Ok(Unit::Ready) => {
                setup.delete();
                let (call, root) = (setup.call, setup.root.clone());
                self.installed(now, call, &root);
            }
            Ok(Unit::Done) => self.setup = None,
            // The reopened instance answers the install the end interrupted
            // (docs/spec/storage/end.md, Reopen).
            Err(_) if self.store.ended() => {}
            Err(error) => {
                let Some(setup) = self.setup.take() else {
                    return Ok(IDLE);
                };
                if setup.answered() {
                    // The replaced generations are deleted again by the next install's setup.
                    self.outbox.effect(&binding::CoreEffect::Trace {
                        span: "store.migration".to_owned(),
                        error: error.message(),
                    });
                } else {
                    self.install_refused(now, setup.call, &error.into());
                }
            }
        }
        Ok(Step::Busy)
    }

    /// The store closes: a setup not yet answered is refused as the store's other calls are,
    /// its candidate released, and the deletions after one are left for the next install.
    fn setup_close(&mut self) {
        let Some(mut setup) = self.setup.take() else {
            return;
        };
        if setup.answered() {
            return;
        }
        let mut released = Ok(());
        let error = self
            .store
            .job(&mut |store| released = setup.release(store))
            .and(released)
            .err()
            .unwrap_or(StorageError::Closed);
        self.outbox.settle(setup.call, failed(&error.into()));
    }

    /// Whether the store instance ended under the core just now: from then on the core stops it
    /// and reopens the path, emptied when the engine found its bytes corrupt, its calls carried
    /// as a reset's are (docs/spec/storage/end.md, Corrupt).
    pub(crate) fn notice(&mut self) -> bool {
        let ended = self.phase == Phase::Open && self.store.ended();
        if ended {
            if self.store.corrupt() {
                self.outbox.lose(&failed(&indeterminate().into()));
                self.empty();
            } else {
                self.end_instance();
            }
        }
        ended
    }

    /// The store instance ended under the core, by a failed durable sync or a panic in a store job:
    /// it stops as a close does, every call taken from now on refused `EMBEDDED_STORE_ENDED`, and
    /// once it has stopped the core reopens the same path (docs/spec/storage/end.md, Reopen).
    fn end_instance(&mut self) {
        self.reopening = true;
        self.phase = Phase::Stopping;
        self.end_firsts();
        self.hosted.stir();
        self.close_client();
    }

    /// Stops the client behind the scope write the watches still owe it, so a page the app dropped
    /// is closed by the next session (docs/spec/sync/pages.yaml, Held).
    fn close_client(&mut self) {
        if let ClientState::Active(client) = &mut self.client {
            let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, None);
            self.watches.write(&lens, client);
            client.close();
        }
    }

    /// Stops the client for `call` behind the scope write the watches still owe it
    /// (docs/spec/sync/pages.yaml, Held).
    pub(crate) fn stop_client(&mut self, call: u64) {
        if let ClientState::Active(client) = &mut self.client {
            let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, None);
            self.watches.write(&lens, client);
            client.stop(call);
        }
    }

    /// docs/spec/sync/reset.md, Epoch, Pending; docs/spec/storage/outbox.md, Kept
    pub(crate) fn reset_under(&mut self) -> Result<(), Failure> {
        if self.phase != Phase::Open {
            return Ok(());
        }
        self.stored(&mut |store| store.outbox().keep())?;
        self.empty();
        Ok(())
    }

    fn empty(&mut self) {
        self.emptying = true;
        self.end_instance();
    }

    /// Takes the calls not yet run out of the ending instance, for the reopened one to run.
    pub(crate) fn carry_calls(&mut self) {
        if !self.carrying() {
            return;
        }
        let carried = self.calls.carry();
        for (call, request) in carried.calls {
            self.carry_call(call, request);
        }
        self.deferred.extend(carried.deferred);
    }

    /// Carries `call` to the reopened instance, but for a scheduled job's run: the emptying takes
    /// the job's row, and a job whose row is gone does not run (docs/spec/sync/reset.md, Carried).
    fn carry_call(&mut self, call: u32, request: binding::CallRequest) {
        if request.job.is_some() {
            return self.outbox.settle(call, failed(&self.refused().into()));
        }
        self.carried.push(CoreInput::Call { call, request });
    }

    /// The host closed the store while a reopen was to carry its calls, or the reopen failed: each
    /// ends as the close or the instance's end ends every other.
    fn refuse_carried(&mut self) {
        let refused = failed(&self.refused().into());
        for input in std::mem::take(&mut self.carried) {
            if let CoreInput::Call { call, .. } = input {
                self.outbox.settle(call, refused.clone());
            }
        }
        for (call, _) in std::mem::take(&mut self.deferred) {
            self.outbox.settle(call, refused.clone());
        }
    }

    /// Opens the path the ended instance held and asks it what the host asked that one: the
    /// reopened store resolves what the ended one could not report against what it made durable.
    /// The replication client's operations and its Convex session carry over, so no id the host
    /// still holds is numbered again, a mutation the ended driver left goes again under its request
    /// id, and the reconnect clock does not start afresh. A reopen that fails leaves the store
    /// ended.
    fn reopen(&mut self, now: Time) {
        self.reopening = false;
        let emptied = self.emptying;
        let entropy = self.entropy.read();
        let opened = Self::opened(
            &self.opened.path,
            &self.opened.selector_key,
            &self.opened.default_identity_key,
            entropy,
            self.opened.key,
            now,
            self.emptying,
        );
        let mut fresh = match opened {
            Ok(fresh) => fresh,
            Err(error) => {
                self.emptying = false;
                self.setup_close();
                #[cfg(unix)]
                self.pack_close();
                self.refuse_carried();
                self.outbox.pay_all(&failed(&indeterminate().into()));
                self.outbox.end();
                self.hosted.stir();
                self.outbox.effect(&binding::CoreEffect::Ended {
                    failure: error.into(),
                });
                return;
            }
        };
        // The outbox carries the settlements the ended instance's watches held: each is released
        // once the watch the reopened core restores publishes (docs/spec/storage/end.md, Watches).
        std::mem::swap(&mut fresh.outbox, &mut self.outbox);
        fresh.watches.follow(&self.watches);
        std::mem::swap(&mut fresh.client, &mut self.client);
        fresh
            .store
            .remote()
            .session()
            .follow(self.store.remote().session().open());
        fresh.next_wait = self.next_wait;
        fresh.next_first = self.next_first;
        fresh.identity.follow(&self.identity);
        std::mem::swap(&mut fresh.slot, &mut self.slot);
        std::mem::swap(&mut fresh.sealing, &mut self.sealing);
        fresh.scope = std::mem::take(&mut self.scope);
        fresh.hosted.carry(&mut self.hosted);
        let owed = self.owed_install();
        #[cfg(unix)]
        if let Some(op) = self.served.take().and_then(|served| served.op()) {
            operations(&mut fresh.client).release(op);
        }
        let carried = std::mem::take(&mut self.carried);
        let deferred = std::mem::take(&mut self.deferred);
        let mut journal = std::mem::take(&mut self.journal);
        let mut active = Ok(None);
        let read = fresh
            .store
            .job(&mut |store| active = store.migration().active());
        let (providers, sets, inputs) = journal.replay(owed, emptied, read.and(active));
        fresh.journal = journal;
        *self = fresh;
        for (provider, hosted) in providers {
            let mut stage = stage(
                &self.store,
                &mut self.client,
                &mut self.calls,
                &mut self.outbox,
                &mut self.watches,
                &self.tally,
            );
            self.identity.enter(provider, hosted, &mut stage);
            self.journal.arrived(provider, hosted);
        }
        for (provider, source, fresh, generation) in sets {
            self.set_source(provider, source, fresh, Some(generation));
        }
        for input in inputs {
            self.take(now, input);
        }
        // The watches the host's subscribers share keep their ids and the answers they hold.
        for input in self.outbox.fan.reopened() {
            self.open_watch(input);
        }
        for (call, request) in deferred {
            self.calls.carried(call, request);
        }
        for input in carried {
            self.order(input);
        }
    }

    fn maintain(&self) -> Result<Step, StorageError> {
        let mut stepped = Ok(false);
        self.store.job(&mut |store| {
            let maintenance = store.maintenance();
            let due = maintenance.due();
            stepped = if due > 0 {
                maintenance.step(due).map(|_| true)
            } else {
                maintenance.idle()
            };
        })?;
        Ok(if stepped? { Step::Busy } else { IDLE })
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
